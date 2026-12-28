"""The Test2 planner: which cells a word runs, and why (contract 1.6-1.8; rulings R4-R6,
R14, R15, R17, R21, R27).

    make(word, ctx) -> Plan     pure given ctx: it reads the checkout, BKO_GIT and affected.sh
                                (and runs the checkout's ram-size.sh, to size holt cells
                                against the hosts' ceilings), and writes nothing anywhere

Each cell of the word's universe gets a status: due, current, canary-verified,
awaiting-canaries, soft-stale, carried, class-pending, to-class or not-runnable, with the selecting
rule (1.6.1's vocabulary) and its reasons.  Family scope is decided here and nowhere else;
the runners only execute plans.
"""

import importlib
import importlib.util
import json
import os
import re
import subprocess
import time

from . import (AUDIT_LEDGER, DEFAULT_HOSTS, HARD, HOLT_SPEC, MONDO_READ, RESCUE_SCAN, canonical, gate_hosts, parse_utc,
               sha256_hex, utc_now)
from . import bko_git as default_bko_git
from . import carry, copies, estimates, evidence, keys, rustcode, words
from . import hosts as hosts_table
from . import facts as factsmod
from .evidence import DECISIVE_KINDS, DECISIVE_VERDICTS

STATUSES = ("due", "current", "canary-verified", "awaiting-canaries", "soft-stale", "carried",
            "class-pending", "to-class", "not-runnable")
# own_fail: the rules of rows no plan asked for (rows_holt.py, rows_stic.py), and SticTest2's and HoltTest2's known flakes
BY_HAND = ("test1", "unplanned")
# The rules that carry a cell, the strongest first: a row carried by several has the weakest's name
CARRIES = ("carry:fingerprint", "carry:version-only", "carry:same-code", "carry:dfly-image", "carry:affected-v1", "carry:plan-diff",
           "carry:rustic-panel")
FLAKES = "testvm/test2/stic/flakes.json"
WATCH_ROOTS = ("testvm", "stick", "holt")
RAM_SIZE = "testvm/holttest1d/ram-size.sh"
# ram-size.sh's GUEST[+VARIANT] (a name it refuses would fail the whole call)
RAM_SIZE_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*([+](bigger|oneshot|degraded|smaller|fitbigger|nearfull|refuse|img|rescue|json|reformat-[a-z0-9]+))?\Z")
# The gate layers when the gate spec is missing: the per-host loops on gate_hosts() (the default hosts).
GATE_FALLBACK = (("holt", "rescue", "holt-root", "fork:restic", "fork:rustic_core", "fork:rustic",
                  "fork-root:restic", "fork-root:rustic_core", "fork-race:restic", "bin:abi", "bin:static",
                  "bin:version")
                 + tuple(f"loop:{n}@{h}" for n in ("linux", "sparse") for h in gate_hosts()) + ("selftest",))
_HEX40 = re.compile(r"\b[0-9a-f]{40}\b")
# The guests Test2 leaves out for now (testvm/test2/README.md, Holds): {"v": 1, "guests":
# {GUEST: REASON}}.  Every cell that boots a held guest is not runnable (Planner.held_why).
HOLDS = "testvm/test2/holds.json"
_HOLD_NAME = re.compile(r"[a-z0-9][a-z0-9_.-]*\Z")
# The day an image was built, in its file's name (make-img.sh's and make-img-bsd.sh's dev.YYYYMMDD.COMMIT)
IMAGE_DAY = re.compile(r"-dev\.(\d{8})\.")
RESCUE_GAP = "untested at its digest"   # what the plan, an image's row and the report say of such a bko-rescue
# The HoltTest2 variants with bko-holt files of their own that make them due (classes.json holt.VARIANT.protocol),
# and what those are.
PROTOCOL = {"json": "bko-holt's --json code"}


class PlanError(Exception):
    """The plan can't be made (a bad round, no spec): the CLI exits 2."""


def load_json(path):
    with open(path) as f:
        return json.load(f)


def load_holds(path):
    """{guest: reason} from PATH (testvm/test2/holds.json); {} when it isn't there.  A file
    that isn't {"v": 1, "guests": {GUEST: REASON}} with a guest name and a reason for each is
    a PlanError: a hold that silently held nothing would let the guest back in."""
    try:
        d = load_json(path)
    except FileNotFoundError:
        return {}
    except (OSError, ValueError) as e:
        raise PlanError(f"{HOLDS}: {e}")
    gs = d.get("guests") if isinstance(d, dict) and d.get("v") == 1 else None
    if not isinstance(gs, dict):
        raise PlanError(f'{HOLDS}: not {{"v": 1, "guests": {{GUEST: REASON}}}}')
    bad = [g for g, w in gs.items() if not _HOLD_NAME.match(str(g)) or not isinstance(w, str) or not w.strip()]
    if bad:
        raise PlanError(f"{HOLDS}: a guest name and a reason for each hold: {', '.join(map(str, bad))}")
    return dict(gs)


def median(xs):
    """The median of the numbers XS, or None when there are none."""
    xs = sorted(xs)
    n = len(xs)
    if not n:
        return None
    return xs[n // 2] if n % 2 else (xs[n // 2 - 1] + xs[n // 2]) / 2


def run_arches(hosts):
    """The architectures of HOSTS (hosts.json's arch; amd64 for a host in no row)."""
    return {hosts_table.host_arch(h) for h in hosts}


def arch_classes(classes, hosts):
    """CLASSES with its "arm64" block (docs/design/arm64.md A6: the arm64 guests' families,
    uefi and needs_host_zfs lists) merged into its stic and holt parts when HOSTS has an arm64
    host; else CLASSES itself, so that a run of amd64 hosts has every cell, count and plan it
    had before the block.  Lists add up, dicts merge (a family list of the block's own name)."""
    a = (classes or {}).get("arm64")
    if not isinstance(a, dict) or "arm64" not in run_arches(hosts):
        return classes
    out = json.loads(json.dumps(classes))
    for fam in ("stic", "holt"):
        add = a.get(fam)
        if not isinstance(add, dict):
            continue
        dst = out.setdefault(fam, {})
        for k, v in add.items():
            if isinstance(v, dict) and isinstance(dst.get(k, {}), dict):
                dst[k] = dict(dst.get(k) or {}, **v)
            elif isinstance(v, list) and isinstance(dst.get(k, []), list):
                have = list(dst.get(k) or [])
                dst[k] = have + [x for x in v if x not in have]
    return out


def arch_block_names(classes):
    """The guests the "arm64" block registers (its holt families' and stic lists)."""
    a = (classes or {}).get("arm64") or {}
    out = set(((a.get("stic") or {}).get("guests") or ()))
    for gs in ((a.get("holt") or {}).get("families") or {}).values():
        out |= set(gs)
    return out


_img_round = []


def img_round():
    """stick/img_round.py, beside this t2, as a module: its rescue_check says which bko-holt and
    bko-rescue an image round puts on an image together."""
    if not _img_round:
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "stick", "img_round.py")
        spec = importlib.util.spec_from_file_location("t2_img_round", os.path.realpath(path))
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        _img_round.append(mod)
    return _img_round[0]


def rescue_refresh(commit, plats=""):
    """How rescue-bin gets COMMIT's bko-rescue: the build too, which img-refresh-rescue.sh only copies."""
    return (f"build bko-rescue from {commit}, build-holt.sh with HOLT_CRATE=rescue, then stick/img-refresh-rescue.sh {commit}{plats}:"
            ' docs/design/rescue-tui.md, "The first image round after this", steps 4 and 5')


def image_day(im):
    """The day (YYYYMMDD) in the file name of image IM (facts.images's), or None."""
    m = IMAGE_DAY.search((im.get("test") or {}).get("name") or (im.get("release") or {}).get("name") or "")
    return m.group(1) if m else None


def ran_build(r, plat, hexd):
    """Whether holt row R's PLAT/bko-holt was the build HEXD, by the sha256 it records; True when it
    records none, or was carried (it speaks for a code it never ran)."""
    used = (((r.get("meta") or {}).get("holt") or {}).get("sha256") or {}).get(plat)
    return r.get("kind") != "run" or not used or used == hexd


def load_drive(checkout):
    """testvm/stictest1/drive.py of the checkout, as a module (P4 keeps all_guests,
    load_specs, simulate and readme_estimates)."""
    path = os.path.join(checkout, "testvm", "stictest1", "drive.py")
    spec = importlib.util.spec_from_file_location("t2_drive", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def optional_module(name):
    try:
        return importlib.import_module("t2lib." + name)
    except ImportError:
        return None


def short(v, n=4):
    """A value as the plan prints it: sha256:4be1... -> 4be1.., gen:..., ver:6.12.115 -> 6.12.115."""
    if v is None:
        return "-"
    if not isinstance(v, str):
        return str(v)
    for p in ("sha256:", "gen:", "img:", "dir:", "entry:", "code:", "git:", "fp:"):
        if v.startswith(p):
            return v[len(p):len(p) + n] + ".."
    if v.startswith("ver:"):
        t = v[4:]
        return t[:n] + ".." if re.fullmatch(r"[0-9a-f]{40,64}", t) else t
    if v.startswith("pending:"):
        return "pending"
    return v


def hhmm(t):
    if isinstance(t, (int, float)):
        return time.strftime("%H:%MZ", time.gmtime(t))
    e = parse_utc(t) if isinstance(t, str) else None
    return time.strftime("%H:%MZ", time.gmtime(e)) if e else "?"


# --- context ----------------------------------------------------------------------------

class Ctx:
    """What a plan is made from (contract 1.7).

    checkout       the Mac checkout (the future copy's tree)
    head           its HEAD commit (40 hex)
    hosts          the hosts in use (--hosts)
    facts          {host: facts_host.py output}; a host missing is unreachable
    ledger         the merged rows, ordered by (t, id)
    copy_preview   {"id", "dirty", "commit"} of the copy a run would make
    options        universe [cells] (test only), classes (dict), bko_git, now (epoch), pulled
                   {host: {t, rows, stale}}, running {cell: run} ("+img": every +img and +rescue cell's), running_skip
                   (those cells not-runnable: a holt run's own plan), inputs_fn(cell, host, opts) for
                   tests, heads {repo: commit}, drive (module), plandiff (module), last_sweep (sweep.json's),
                   extra_due (cells or {cell: why}, rule canary:carried), identity_bad {guest: why}
    """

    def __init__(self, checkout, head=None, hosts=DEFAULT_HOSTS, facts=None, ledger=None, copy_preview=None, options=None):
        self.checkout = os.path.abspath(checkout)
        self.options = dict(options or {})
        self.git = carry.Git(self.checkout)
        self.head = head or self.git.rev("HEAD")
        self.hosts = list(hosts)
        self.facts = dict(facts or {})
        self.ledger = list(ledger or [])
        self.copy_preview = copy_preview or {"id": None, "dirty": {}, "commit": self.head}
        self._classes = self.options.get("classes")
        self._src = self._specs = self._drive = self._head_src = None

    @property
    def classes(self):
        if self._classes is None:
            self._classes = load_json(os.path.join(self.checkout, "testvm", "test2", "classes.json"))
        if not getattr(self, "_classes_arch", False):
            # (once: the arm64 block merged for a run with an arm64 host, docs/design/arm64.md A6)
            self._classes, self._classes_arch = arch_classes(self._classes, self.hosts), True
        return self._classes

    def arch_ok(self, name):
        """Whether a cell or guest NAME is in a word's universe here: an amd64 one always (a
        run of arm64 hosts alone keeps it off them, as before: plan.fit_arch), one of another
        architecture (hosts.guest_arch: an -arm64 guest's) only when a host of the run has it
        (docs/design/arm64.md A6), so an amd64 run's cells are what they were."""
        a = hosts_table.guest_arch(str(name).split(":", 1)[-1])
        return a == hosts_table.DEFAULT_ARCH or a in run_arches(self.hosts)

    @property
    def src(self):
        if self._src is None:
            # (rescue/ is the copies' commit's: CheckoutSource)
            self._src = self.options.get("src") or keys.CheckoutSource(
                self.checkout, self.copy_preview.get("commit") or self.head or "HEAD")
        return self._src

    @property
    def specs(self):
        if self._specs is None:
            self._specs = self.options.get("specs") or keys.Specs(self.src)
        return self._specs

    @property
    def drive(self):
        if self._drive is None:
            self._drive = self.options.get("drive") or load_drive(self.checkout)
        return self._drive

    @property
    def holds(self):
        """{guest: reason}: testvm/test2/holds.json's held guests (options "holds" instead, for
        tests), less those T2_UNHOLD names (options "unhold"): GUEST[,GUEST...], or "all".  No
        file holds nothing; a file that doesn't check is a PlanError."""
        if getattr(self, "_holds", None) is None:
            held = self.options.get("holds")
            if held is None:
                held = load_holds(os.path.join(self.checkout, HOLDS))
            un = self.options.get("unhold")
            if un is None:
                un = os.environ.get("T2_UNHOLD", "")
            un = set(re.split(r"[\s,]+", un.strip())) - {""} if isinstance(un, str) else set(un)
            self._holds = {} if "all" in un else {g: w for g, w in held.items() if g not in un}
        return self._holds

    @property
    def bko_git(self):
        return self.options.get("bko_git") or default_bko_git()

    @property
    def now(self):
        return self.options.get("now") or time.time()

    def head_sha256(self, path):
        """sha256 of PATH at HEAD, or None when it isn't there (the committed rule)."""
        if self._head_src is None:
            self._head_src = self.options.get("head_src") or keys.GitSource(self.checkout, self.head)
        return self._head_src.sha256(path)


# --- the plan ------------------------------------------------------------------------------

class PlanCell:
    def __init__(self, cell, family):
        self.cell, self.family = cell, family
        self.status, self.rule, self.reasons = None, None, []
        self.host = "any"
        self.keys = {}                 # {host: K}
        self.last_pass = None          # {id, t, key, host}
        self.est = {}
        self.rep = None                # class-pending: the representative cell
        self.klass = None
        self.running = None
        self.via = None                # carried: the PASS row carried from
        self.differ = []               # inputs that differ between hosts
        self.res = {}                  # {host: keys.Resolved} (not serialized)
        self.inp = {}                  # {host: inputs}: res's, or predicted for binaries not built (not serialized)
        self.change = None             # changed cells: {(group, name, new)} on the judged host (not serialized)
        self.part = None               # gate: fast or slow
        self.placed = None             # the host the estimate placed it on
        self.refused = False           # not-runnable and the word's exit says so: an image a binary keeps from
                                       # running, a named image that can't run, a bare update's stale --try
        self.binaries = None           # img: {NAME: {state, digest, why, canary}} (real, carried, carried-other, none;
                                       # bko-rescue's untested, its gap, and hosts, {host: its image's}, where the
                                       # hosts' images differ: Planner.judge_rescue)
        self.fp_carry = False          # its guest change is only the fingerprint's transition (not serialized)
        self.vouchers = []             # carried or class-pending: what stands for its changes, evidence.Voucher (not serialized)
        self.shown = None              # to-class: FAIL, where report.shown calls its row that and not TO-CLASS

    @property
    def key(self):
        vals = set(self.keys.values())
        return vals.pop() if len(vals) == 1 else None

    @property
    def own_host(self):
        """The host it must run on though others may have it too (Planner.run_at: a SticTest guest's), or None."""
        return self.host if self.host != "any" and len(self.keys) > 1 else None

    def to_json(self):
        out = dict(cell=self.cell, status=self.status, rule=self.rule, reasons=list(self.reasons), host=self.host,
                   key=self.key, keys=dict(self.keys), last_pass=self.last_pass, est=dict(self.est), rep=self.rep,
                   klass=self.klass, running=self.running, via=self.via, differ=list(self.differ), part=self.part,
                   placed=self.placed)
        if self.refused:
            out["refused"] = True
        if self.binaries:
            out["binaries"] = self.binaries
        if self.shown:
            out["shown"] = self.shown
        return out


class Plan:
    def __init__(self, word, family):
        self.word, self.family = word, family
        self.cells = []
        self.totals = {"due": 0, "gm": 0.0, "wall_s": 0, "gb": {}}
        self.notes = []
        self.header = {}
        self.classes = []       # [{class, rep, members}]
        self.first = {}         # holt: {cell: why its FAIL stops the rest, or None}: Planner.first_wave
        self.unmapped = []
        self.set = None         # the binaries' set: {name, dir, pending, round}
        self.options = {}       # what resume needs back: extra_due, identity_bad, gate_fresh
        self.now = {}           # {cell: Planner.now's} of what the derived rows ask about (not serialized)
        self.made = utc_now()

    def by_status(self, status):
        return [c for c in self.cells if c.status == status]

    def cell(self, name):
        for c in self.cells:
            if c.cell == name:
                return c
        return None

    def due(self):
        return self.by_status("due")

    def to_json(self):
        out = dict(v=1, word=self.word.to_json(), family=self.family, made=self.made, header=self.header,
                   set=self.set, totals=self.totals, notes=list(self.notes), classes=self.classes,
                   unmapped=self.unmapped, cells=[c.to_json() for c in self.cells])
        if self.options:
            out["options"] = self.options
        if self.first:      # (a resume may still have the queue to write)
            out["first"] = self.first
        return out

    def render(self):
        from . import report
        return report.render_plan(self)


# --- helpers over rows ---------------------------------------------------------------------

def pass_like(r):
    return r.get("verdict") == "PASS"


def row_t(r):
    return r.get("t") or ""


def own_fail(r, name, flakes):
    """Whether R, a valid and committed row of guest NAME, is a FAIL of its own run that counts at any key: not one that
    only waits to be classed, a known flake, or a run by hand (HoltTest1, SticTest1), which may have had any settings.
    A known flake is one that SticTest2 marked, or that its own rule (rows_stic.known_flake) finds in FLAKES, the
    flakes file as it is now: with no other fault beside it."""
    from . import rows_stic
    x = r.get("extra") or {}
    return r.get("kind") == "run" and r.get("verdict") in ("FAIL", "FLAKY-FAIL") and r.get("rule") not in BY_HAND \
        and not x.get("to_class_only") and not x.get("flake") \
        and not rows_stic.known_flake(flakes if isinstance(flakes, list) else [], name, r.get("fails") or [])


def moved_of(diffs, binary=None):
    """{(group, name): (old, new)} of DIFFS [(group, name, old, new)]; with BINARY that one's alone (its #digest too)."""
    return {(g, n): (a, b) for g, n, a, b in diffs if binary is None or g == "bin" and n.split("#")[0] == binary}


def needs_set(r):
    return frozenset((r.get("needs") or {}).keys())


def bin_commits(binmeta, name):
    """{repo: 40-hex} for binary NAME (OS/restic-bko, OS/rustic-bko) from a row's meta.bin or a
    facts set: {"commits": {"OS/restic-bko": HEX, "OS/rustic-bko": {"commit", "rustic_core"}}}."""
    if not isinstance(binmeta, dict):
        return {}
    c = (binmeta.get("commits") or {}).get(name)
    if c is None and isinstance(binmeta.get(name), dict):
        c = binmeta[name].get("commit") if "rustic_core" not in binmeta[name] else binmeta[name]
    out = {}
    if name.endswith("restic-bko"):
        h = _HEX40.search(c if isinstance(c, str) else json.dumps(c or ""))
        if h:
            out["restic"] = h.group(0)
    else:
        if isinstance(c, dict):
            h, k = _HEX40.search(str(c.get("commit") or "")), _HEX40.search(str(c.get("rustic_core") or ""))
        else:
            hs = _HEX40.findall(c or "") if isinstance(c, str) else []
            h = k = None
            if hs:
                out["rustic"] = hs[0]
            if len(hs) > 1:
                out["rustic_core"] = hs[1]
            return out
        if h:
            out["rustic"] = h.group(0)
        if k:
            out["rustic_core"] = k.group(0)
    return out


def digest_text(binmeta, name):
    """The .digest text (less built/reused lines) of NAME, from meta.bin or a facts set, or None."""
    if not isinstance(binmeta, dict):
        return None
    for k in ("digest_text", "digest_texts", "digests"):
        d = binmeta.get(k)
        if isinstance(d, dict) and isinstance(d.get(name), str) and "\n" in d[name]:
            return d[name]
    return None


def round_commits(entry):
    """A facts `rounds` entry -> {repo: 40-hex} of its linux commit files."""
    out = {}
    if isinstance(entry, str):
        hs = _HEX40.findall(entry)
        return dict(zip(("restic", "rustic", "rustic_core"), hs))
    if not isinstance(entry, dict):
        return out
    for k, v in entry.items():
        kl = k.lower()
        if isinstance(v, dict):
            sub = round_commits(v)
            if "rustic" in kl and "core" not in kl:
                c = _HEX40.search(str(v.get("commit") or ""))
                if c:
                    out["rustic"] = c.group(0)
                c = _HEX40.search(str(v.get("rustic_core") or ""))
                if c:
                    out["rustic_core"] = c.group(0)
            else:
                for r, h in sub.items():
                    out.setdefault(r, h)
            continue
        hs = _HEX40.findall(str(v))
        if not hs:
            continue
        if "core" in kl:
            out["rustic_core"] = hs[0]
        elif "rustic" in kl:
            out["rustic"] = hs[0]
            if len(hs) > 1:
                out.setdefault("rustic_core", hs[1])
        elif "restic" in kl:
            out["restic"] = hs[0]
    return out


def globmatch(path, patterns):
    return any(keys.glob_re(p).match(path) for p in patterns)


# --- the planner ---------------------------------------------------------------------------

class Silent(dict):
    """The facts of a host that tells nothing of itself: every part of its probe is there and failed."""

    def __contains__(self, part):
        return True

    def __missing__(self, part):
        return None


class View:
    """One cell while it is being planned."""

    def __init__(self, cell, family):
        self.pc = PlanCell(cell, family)
        self.cell, self.family = cell, family
        c = keys.Cell(cell)
        self.name, self.variant, self.chost = c.name, c.variant, c.host
        self.hosts = []            # hosts that may run it
        self.why_not = None        # no host can: why
        self.res = {}              # {host: Resolved}
        self.inp = {}              # {host: inputs} (res's, or predicted for binaries not built)
        self.grp = {}              # {host: groups}
        self.rows = []             # valid rows, newest first
        self.unc = []              # PASS rows valid but for the committed rule, newest first
        self.allrows = []          # every row of the cell, newest first
        self.P = None
        self.G, self.D = set(), []
        self.free = False          # placed as if nothing held its guest (Planner.now)
        self.rescuer_names = []
        self.plan_stages = None
        self.fp = {}               # its guest change that is only the fingerprint's: {(group, name): (old, new)}
        self.uncut = None          # its keys on every host that may run it, once run_at has cut them
        self.unfit = False         # +rescue: no image round ships the two binaries it would test (why_not says why)
        self.behind = None         # +rescue: (what rescue/ has that rescue-bin hasn't, why the cell doesn't run or None)


# The gate's layers run amd64 binaries and guests (cmp-bin, run-all.sh's guests, the forks'
# x86 builds): their cells stay off an arm64 host until its own layers are (docs/design/arm64.md A6).
GATE_ARCH = "amd64"


class Planner:
    def __init__(self, word, ctx):
        self.w, self.ctx = word, ctx
        self.fam = word.family
        self.cls = ctx.classes
        self.policy = self.cls.get("policy", {})
        self.plan = Plan(word, self.fam)
        self.plan.options = {k: ctx.options[k] for k in ("extra_due", "identity_bad", "gate_fresh", "cell_hosts")
                             if ctx.options.get(k)}
        self.notes = self.plan.notes
        self.carry = ctx.options.get("carry") or carry.ArchiverCarry(ctx.checkout, ctx.bko_git)
        self.plandiff = ctx.options.get("plandiff", optional_module("plandiff"))
        by = {}
        for r in ctx.ledger:
            if isinstance(r, dict) and r.get("cell"):
                by.setdefault(r["cell"], []).append(r)
        self.rows_by_cell = by
        self.rows_by_id = {r.get("id"): r for rs in by.values() for r in rs}
        self.valid = evidence.counting(ctx)
        self.ev = evidence.Evidence(by, self.valid, lambda c, r: own_fail(r, keys.Cell(c).name, ctx.specs.json(FLAKES)[0]),
                                    lambda c: c.split(":", 1)[0] in evidence.OWN_FAILS or bool(self.class_rows(self.view(c))),
                                    self.now)
        self._views = {}
        self._rest = {}
        self._named = None
        self._unmapped = {}
        self._golden = {}
        self._unshipped = {}
        self._crate = None
        self._changed = {}
        self._wt = {}
        self._gate_holt = None
        self._gate_holt_keys = {}
        self._binrows = None
        self._holt_codes = {}
        self._tree_holt_code = None
        self._holt_from = None
        self._unfit = {}
        self._behind = {}
        self._estimator = None
        self.heads = ctx.options.get("heads")
        self.opts = {}
        self.set_name = None
        self.pending = None

    # --- git, cached per plan ---

    def changed_paths(self, old_commit, old_dirty, roots):
        """carry.changed_since, once per (commit, dirty map, roots) in a plan."""
        k = (old_commit, canonical(old_dirty or {}), tuple(roots))
        if k not in self._changed:
            self._changed[k] = carry.changed_since(self.ctx.git, self.ctx.head, old_commit, old_dirty or {}, roots,
                                                   wt=self.wt_names(roots))
        return self._changed[k]

    def wt_names(self, roots):
        """HEAD against the working tree (untracked files too) under ROOTS, once per plan."""
        k = tuple(roots)
        if k not in self._wt:
            self._wt[k] = self.ctx.git.names(self.ctx.head, None, roots)
        return self._wt[k]

    # --- the binaries' set ---

    def gitrepos(self):
        """keys.resolve's gitrepos: the forks' backotter HEADs in ctx's BKO_GIT (fork_heads), so
        that gate's git: inputs and carry read the same repositories (never the env's BKO_GIT)."""
        heads = self.fork_heads()
        return {r: heads.get(r) for r in carry.FORKS}

    def fork_heads(self):
        if self.heads is None:
            self.heads = {}
            for repo in carry.FORKS:
                h = carry.Git(os.path.join(self.ctx.bko_git, repo)).rev("backotter") \
                    if os.path.isdir(os.path.join(self.ctx.bko_git, repo)) else None
                if h:
                    self.heads[repo] = h
        return self.heads

    def setup_set(self):
        """The set a stic or gate word tests: ROUND's, the round at the fork heads, else (stic)
        one to build (pending) or (gate) bko-bin.  Guest and img cells name no set."""
        if self.fam in ("guest", "img"):
            self.opts = {}
            return
        if self.fam == "holt":
            self.opts = {"rustic_set": "bko-bin"}
            code = keys.holt_code(self.ctx.src)
            hb = [h for h in self.ctx.hosts if code in ((self.ctx.facts.get(h) or {}).get("holt_bins") or {})]
            self.plan.set = {"name": "bko-bin", "holt_code": code, "holt_built": hb}
            ready = self.ctx.options.get("holt_bin")
            if ready:   # --holt-bin DIR: that set's binaries as they are (R14: rows count only where equal)
                sets = {h: (((self.ctx.facts.get(h) or {}).get("holt_bins") or {}).get(ready) or {}).get("sums")
                        for h in self.ctx.hosts if h in self.ctx.facts}
                missing = sorted(h for h, v in sets.items() if not v)
                if missing:
                    raise PlanError(f"--holt-bin {ready}: no SHA256SUMS there on {', '.join(missing)}")
                sums = next(iter(sets.values()))
                differ = sorted(h for h, v in sets.items() if v != sums)
                if differ:
                    raise PlanError(f"--holt-bin {ready} differs between hosts ({', '.join(sorted(sets))})")
                self.opts["holt_sha256"] = dict(sums)
                self.plan.set.update(holt_bin=ready, holt_built=sorted(sets))
                self.notes.append(f"--holt-bin {ready}: bko-holt from that set (sha256 keys; rows count only where equal)")
            else:   # img-speed.md I12 (§8.3, D17): the platforms that ship their cross build
                from . import holtbuild
                kinds, notes = holtbuild.kinds(self.ctx.src)
                if kinds:   # (in the plan's set too, for the runner; none: the set as before)
                    self.opts["holt_build"] = dict(kinds)
                    self.plan.set["holt_build"] = dict(kinds)
                self.notes += notes
            return
        reach = [h for h in self.ctx.hosts if h in self.ctx.facts]
        if self.w.round:
            name = "round" + self.w.round
            # (facts_host.py names every set asked for: a set it couldn't find is null there)
            missing = [h for h in reach if not ((self.ctx.facts[h].get("sets") or {}).get(name))]
            self.set_name = name
            self.plan.set = {"name": name, "round": self.w.round, "dir": f"~/backotter-work/{name}/bin",
                             "pending": None, "missing_on": missing}
            if missing:
                self.notes.append(f"no {name} on {', '.join(missing)} (~/backotter-work/{name}/bin)")
        else:
            heads = self.fork_heads()
            found = None
            if reach and len(heads) == 3:
                per, building, short = [], {}, {}
                for h in reach:
                    rs = (self.ctx.facts[h].get("rounds") or {})
                    items = rs.items() if isinstance(rs, dict) else ((x.get("name"), x) for x in rs if isinstance(x, dict))
                    at = {n: e for n, e in items if n and round_commits(e) == heads}
                    # a round still being built (facts' `complete` false) isn't taken: its other
                    # platforms' binaries and SHA256SUMS land later (facts without the field: complete)
                    for n, e in at.items():
                        if isinstance(e, dict) and e.get("complete") is False:
                            building.setdefault(n, []).append(h)
                            # the platforms its bin is short of, when the facts name them
                            short.setdefault(n, set()).update(e.get("missing") or [])
                    per.append({n for n, e in at.items() if not (isinstance(e, dict) and e.get("complete") is False)})
                both = set.intersection(*per) if per else set()
                if both:
                    found = sorted(both)[-1]
                elif building:
                    n = sorted(building)[-1]
                    why = ("its build may still run: a builder of its build-hosts without a "
                           "build-HOST.tsv, or a SHA256SUMS short of their files")
                    if short.get(n):
                        why = "it is short of " + "; ".join(sorted(short[n]))
                    raise PlanError(f"round{n} at the fork heads isn't complete on {', '.join(building[n])} "
                                    f"({why}): wait for it, or give ROUND")
            if found:
                nm = found if found.startswith("round") else "round" + found
                self.set_name = nm
                self.plan.set = {"name": nm, "round": nm[5:], "dir": f"~/backotter-work/{nm}/bin", "pending": None,
                                 "at_heads": True}
            elif self.fam == "gate":
                self.set_name = "bko-bin"
                self.plan.set = {"name": "bko-bin", "dir": "~/backotter-work/bko-bin", "pending": None,
                                 "why": "no round at the fork heads on every host"}
            else:
                if len(heads) < 3:
                    raise PlanError(f"no backotter HEADs in {self.ctx.bko_git} (restic, rustic_core, rustic) "
                                    "to name the default round: give ROUND")
                rid = f"t2r-{heads['restic'][:7]}-{heads['rustic_core'][:7]}-{heads['rustic'][:7]}"
                self.pending = f"restic={heads['restic']},rustic_core={heads['rustic_core']},rustic={heads['rustic']}"
                self.set_name = "round" + rid
                self.plan.set = {"name": self.set_name, "round": rid, "dir": f"~/backotter-work/round{rid}/bin",
                                 "pending": self.pending, "heads": heads}
                self.notes.append(f"the fork heads' round isn't built: round{rid} would be built "
                                  f"(stick/build-round.sh, release profiles)")
        if self.plan.set.get("round"):
            self.one_build(reach)
        self.opts = {"set": self.set_name}
        if self.pending:
            self.opts["pending"] = self.pending

    def one_build(self, hosts):
        """PlanError unless the round is one build on HOSTS.  A name built again reaches some hosts
        and not others: 26 of the 65 cells of a SticTest2 rel17 (t2s-20261209T0527-113a) ran the
        older build and passed.  What counts is a binary that two hosts hold with two sums, on each
        host its own architecture's: arm64 added on some hosts only is no other build."""
        got = {}
        for h in hosts:
            arm = hosts_table.host_arch(h) == "arm64"
            for n, x in (((self.ctx.facts[h].get("sets") or {}).get(self.set_name) or {}).get("sums") or {}).items():
                if n.endswith(("/restic-bko", "/rustic-bko")) and n.partition("/")[0].endswith("-arm64") == arm:
                    got.setdefault(n, {})[h] = x
        odd = sorted(n for n, by in got.items() if len(set(by.values())) > 1)
        if not odd:
            return
        builds = {}         # {its sums of the ones that differ: [hosts]}
        for h in hosts:
            if any(h in got[n] for n in odd):
                builds.setdefault(tuple(got[n].get(h) for n in odd), []).append(h)

        def commits(h):
            c = {}
            for n in odd:
                for r, x in bin_commits(self.ctx.facts[h]["sets"][self.set_name], n).items():
                    c.setdefault(r, set()).add(x[:7])
            return ", ".join(f"{r} {'/'.join(sorted(c[r]))}" for r in ("restic", "rustic", "rustic_core") if r in c) or "no commits named"
        rnd = self.plan.set["round"]
        raise PlanError(f"round {rnd} isn't one build on the hosts in use: "
                        + "; ".join(f"{', '.join(hs)}: {commits(hs[0])}" for hs in builds.values())
                        + f" (binaries that differ: {len(odd)}, {odd[0]} first).  Name the hosts of one of them (--hosts), or copy "
                        f"it over the other (stick/build-round.sh --dist-only --replace --hosts FROM --dist-hosts TO {rnd})")

    # --- the universe ---

    def gate_entries(self):
        sf = self.ctx.specs.get("gate")
        out = []
        if sf is None:
            return [(n, {}) for n in GATE_FALLBACK], False
        for n in sf.names():
            try:
                e = sf.entry(n)
            except KeyError:
                e = {}
            out.append((n, e))
        return out, True

    @staticmethod
    def gate_per_host(name, e):
        return bool(e.get("per_host") or e.get("hosts") == "each" or e.get("where") in ("each", "each host")
                    or (not e and name.startswith("loop:")) or (name.startswith("loop:") and "pin" not in e))

    def universe(self):
        u = self.ctx.options.get("universe")
        if self.fam == "stic":
            cells = [f"stic:{g}" for g in self.ctx.drive.all_guests() if self.ctx.arch_ok(g)]
        elif self.fam == "holt":
            h = self.cls["holt"]
            src = [g for f in h["families"].values() for g in f] + list(h.get("no_family", []))
            cells = [f"holt:{g}" for g in sorted(set(src)) if self.ctx.arch_ok(g)]
            for v, gs in h["variants"].items():
                if v in ("rescue", "json") and self.w.sweep and not (h.get(v) or {}).get("in_sweep"):
                    continue
                cells += [f"holt:{g}+{v}" for g in gs]
            if self.img_asked(u):
                cells += self.img_cells()
        elif self.fam == "guest":
            cells = self.guest_universe()
        elif self.fam == "img":
            cells = [f"img:{p}" for p in words.PLATS]
        else:
            cells = []
            ents, have = self.gate_entries()
            if not have:
                self.notes.append("testvm/test2/gate/layers.json isn't there: GateTest2's layers can't be keyed")
            for n, e in ents:
                if "@" in n:
                    cells.append(f"gate:{n}")
                elif self.gate_per_host(n, e):
                    cells += [f"gate:{n}@{h}" for h in gate_hosts(self.ctx.hosts)]
                else:
                    cells.append(f"gate:{n}")
        self.whole = cells      # (before a cut)
        if u:
            want = set(u)
            unknown = sorted(want - set(cells))
            if unknown:
                raise PlanError(f"--universe names no cell of {words.FAMILY_WORD[self.fam]}: {', '.join(unknown)}")
            cells = [c for c in cells if c in want]
        return cells

    def img_panel(self):
        return self.cls.get("holt", {}).get("img_panel") or {}

    def img_cells(self):
        """Every holt:GUEST+img cell of holt.img_panel."""
        return [f"holt:{g}+img" for p in self.img_panel().values() for g in p.get("guests", ())]

    def img_asked(self, universe):
        """+img cells are in a word's universe only when it names them, or ImgTest2 asks."""
        return "img" in self.w.variants or any(n.endswith("+img") for n in self.w.names) \
            or any(c.endswith("+img") for c in universe or ())

    def panel_of(self, guest):
        """(PLAT, its img_panel entry) of GUEST, or (None, {})."""
        for p, e in self.img_panel().items():
            if guest in e.get("guests", ()):
                return p, e
        return None, {}

    def guest_spec(self):
        sf = self.ctx.specs.get("guest")
        if sf is None:
            raise PlanError(f"{keys.SPEC_PATHS['guest']} isn't there: GuestTest2 isn't built")
        return sf

    def guest_entry(self, name):
        sf = self.ctx.specs.get("guest")
        try:
            return sf.entry(name) if sf is not None else {}
        except KeyError:
            return {}

    def guest_universe(self):
        sf = self.guest_spec()
        excl = sf.data.get("excluded") or {}
        names = [n for n in sf.names() if n not in excl]
        have = {g for f in self.ctx.facts.values() for g in (f.get("guests") or {})}
        missing = sorted(g for g in have - set(names) - set(excl) if self.ctx.arch_ok(g))
        if missing:
            self.notes.append("not in any spec: " + ", ".join(missing))
        if self.w.update and self.w.form == "bare":
            left = [n for n in names if self.guest_entry(n).get("update", True) is not True]
            if left:
                self.notes.append("not in a bare update round: " + ", ".join(left))
            names = [n for n in names if n not in left]
        return [f"guest:{n}" for n in names if self.ctx.arch_ok(n)]

    # --- per cell ---

    def view(self, cell, free=False):
        """CELL's View; FREE: as it would be if its guest weren't held and hadn't failed its identity check."""
        if (cell, free) in self._views:
            return self._views[cell, free]
        v = View(cell, self.fam if cell.startswith(self.fam + ":") else cell.split(":", 1)[0])
        self._views[cell, free], v.free = v, free
        allrows = sorted(self.rows_by_cell.get(cell, ()), key=lambda r: (row_t(r), r.get("id", "")), reverse=True)
        v.allrows = allrows
        v.rows, v.unc = self.ev.rows(cell)      # (what counts: the committed rule, contract 1.5.6)
        v.P = next((r for r in v.rows if pass_like(r)), None)
        self.place(v)
        only = (self.ctx.options.get("cell_hosts") or {}).get(cell)
        if only is not None and v.hosts:        # (an image's panel, on the hosts with the image that was booted: img.py)
            v.hosts = [h for h in v.hosts if h in only]
            if not v.hosts:
                v.why_not = f"it runs on {', '.join(only)} only, where it can't"
            elif len(v.hosts) == 1:
                v.pc.host = v.hosts[0]
        v.pc.inp = v.inp
        for h in v.hosts:
            res = self.resolve(v, h)
            if res is not None:
                v.res[h] = res
                v.inp[h], v.grp[h] = res.inputs, res.groups
                v.pc.keys[h] = res.key
                v.pc.res[h] = res
        if v.hosts and not v.res and not v.why_not:
            v.why_not = "its inputs can't be read (no spec entry?)"
        if len(set(v.pc.keys.values())) > 1:
            hs = list(v.res)
            a, b = v.res[hs[0]].inputs, v.res[hs[1]].inputs
            v.pc.differ = sorted({f"{g}:{n}" for g, n, x, y in keys.diff_inputs(a, b) if g in HARD})[:20]
        return v

    def now(self, cell):
        """What evidence.Evidence asks of CELL's keys: ({host: K} on the hosts of the run that can run it, its guest held or
        not; {host: its inputs} on those that can't, and at None on one that tells nothing of itself, where all that has a
        value comes from the checkout).  Which rescuer a host lacks isn't told."""
        v = self.view(cell)
        if not v.res:
            v = self.view(cell, free=True)
        if cell not in self._rest:
            rest = {h: self.resolve(View(cell, v.family), h) for h in (None, *(h for h in self.ctx.facts if h not in v.res))}
            self._rest[cell] = {h: dict(r.inputs, rescuer={"": "missing"}) if h else r.inputs for h, r in rest.items() if r is not None}
        return self.all_keys(v), self._rest[cell]

    def facts(self, h):
        if h is None:
            return Silent()
        if h == "mac":
            return {}
        f = self.ctx.facts.get(h)
        if f is not None and self.pending and self.set_name not in (f.get("sets") or {}):
            # a round not built yet: its binaries' names, as bko-bin's are, so that keys.resolve
            # expands an OS to the same OS/NAME it will have (their values are pending:ID)
            proto = ((f.get("sets") or {}).get("bko-bin") or {}).get("sums") or {}
            f = dict(f, sets=dict(f.get("sets") or {}, **{self.set_name: {"sums": {n: None for n in proto},
                                                                         "commits": {}, "digests": {},
                                                                         "pending": self.pending}}))
        return f

    def resolve(self, v, h, opts=None):
        f = self.facts(h)
        if f is None:
            return None
        fn = self.ctx.options.get("inputs_fn")
        o = dict(self.opts if v.family == self.fam else {}, **(opts or {}))
        o.setdefault("gitrepos", self.gitrepos())
        try:
            if fn:
                return fn(v.cell, h, o)
            return keys.resolve(v.cell, self.ctx.src, f, self.ctx.specs, o)
        except (KeyError, ValueError) as e:
            v.why_not = v.why_not or f"no inputs: {e}"
            return None

    def place(self, v):
        """The hosts that may run the cell (pins, R17's UEFI rescuer) and, if none, why."""
        reach = [h for h in self.ctx.hosts if h in self.ctx.facts]
        held = None if v.free else self.held_why(v)
        if held:
            v.why_not = held
            return
        bad = None if v.free else (self.ctx.options.get("identity_bad") or {}).get(v.name)
        if bad is not None and v.family in ("stic", "holt"):
            v.why_not = f"its guest's identity failed: {bad}"
            return
        if v.family == "guest":
            self.place_guest(v, reach)
            return
        if v.family == "img":
            self.place_img(v, reach)
            return
        if v.family == "gate":
            if v.name == "selftest" or (v.chost == "mac"):
                v.hosts, v.pc.host = ["mac"], "mac"
                return
            pin = v.chost
            if pin is None:
                sf = self.ctx.specs.get("gate")
                try:
                    pin = (sf.entry(v.name) if sf else {}).get("pin")
                except KeyError:
                    pin = None
            if pin:
                v.pc.host = pin
                if pin not in self.ctx.hosts:
                    v.why_not = f"{pin} is not in --hosts"
                elif pin not in self.ctx.facts:
                    v.why_not = f"{pin} is unreachable"
                else:
                    v.hosts = [pin]
                    self.fit_arch(v, GATE_ARCH)
                    if v.hosts:
                        self.fit_ceilings(v, self.gate_need(v))
                return
            v.hosts = reach
            self.fit_arch(v, GATE_ARCH)
            self.fit_ceilings(v, self.gate_need(v))
            self.fit_gate_inputs(v)
        elif v.family == "holt":
            pin = self.cls["holt"].get("pins", {}).get(v.name)
            if pin:
                v.pc.host = pin
                if pin not in self.ctx.hosts:
                    v.why_not = f"{v.name} runs on {pin} only, which is not in --hosts"
                    return
                if pin not in self.ctx.facts:
                    v.why_not = f"{v.name} runs on {pin} only, which is unreachable"
                    return
                v.hosts = [pin]
            else:
                v.hosts = list(reach)
            self.fit_capabilities(v)
            if v.variant in ("img", "rescue"):
                if not v.why_not:
                    (self.place_img_panel if v.variant == "img" else self.place_rescue)(v)
            elif self.holt_uefi(v.name) and v.hosts and hosts_table.guest_arch(v.name) == "amd64":
                with_u = [h for h in v.hosts if self.has_uefi_rescuer(h)]
                if with_u:
                    if len(with_u) < len(v.hosts):
                        v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [
                            f"UEFI source: only {', '.join(with_u)} have rescuer-uefi.qcow2"]
                    v.hosts = with_u
                    if len(with_u) == 1:
                        v.pc.host = with_u[0]
                else:
                    note = "BIOS rescuer for a UEFI source: no host has rescuer-uefi.qcow2"
                    if note not in self.notes:
                        self.notes.append(note)
            elif v.hosts and self.holt_prep(v.name):
                # (F11, docs/design/img-speed.md: in place of classes.json's one-host pins)
                need = self.holt_prep(v.name)
                with_p = [h for h in v.hosts if all(self.has_rescuer_file(h, n) for n in need)]
                if with_p:
                    if len(with_p) < len(v.hosts):
                        v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [
                            f"one-time rescuer: only {', '.join(with_p)} have {', '.join(need)}"]
                    v.hosts = with_p
                    if len(with_p) == 1:
                        v.pc.host = with_p[0]
                else:
                    note = f"{', '.join(need)}: no host has it; the first {v.name} run makes it (ht1-bsd.sh)"
                    if note not in self.notes:
                        self.notes.append(note)
            if v.hosts and not v.why_not:
                self.fit_ceilings(v, lambda h: self.holt_need_here(v, h))
            if v.hosts and not v.why_not:
                self.fit_wall(v)
        else:
            v.hosts = list(reach)
            self.fit_capabilities(v)
            if v.hosts and self.set_name and not self.pending:
                spec = self.stic_spec(v.name)
                ok = [h for h in v.hosts if self.has_bins(h, spec)]
                if not ok and v.hosts:
                    s = self.ctx.drive.RESTIC_FROM.get(spec.os, spec.os) if spec else "?"
                    v.why_not = (f"no {spec.os}/rustic-bko and {s}/restic-bko in {self.set_name}"
                                 if spec else f"no binaries in {self.set_name}")
                v.hosts = ok
            if v.hosts and self.any_ceiling():
                spec = self.stic_spec(v.name)
                if spec is not None:   # each VM's --reserve, as cmp-run.sh and drive.py's pick() see it
                    self.fit_ceilings(v, lambda h: self.stic_need_here(spec, h))
        if not v.hosts and not v.why_not:
            v.why_not = "no host in --hosts is reachable"

    def held_why(self, v):
        """Why cell V is held out of every run (ctx.holds: testvm/test2/holds.json, less
        T2_UNHOLD's), or None.  A stic, holt (any variant) or guest cell is held when a guest it
        boots is (cell_guests: its own, its spec's guests, a holt rescuer's); a named word holds
        it too, so a loop that reruns its FAILs by name doesn't bring it back."""
        holds = self.ctx.holds
        if not holds or v.family not in ("stic", "holt", "guest"):
            return None
        gs = [v.name] if v.family == "guest" else self.cell_guests(v)
        g = next((g for g in gs if g in holds), None)
        if g is None:
            return None
        note = f"held ({HOLDS}; T2_UNHOLD=GUEST runs one anyway): " + ", ".join(sorted(holds))
        if note not in self.notes:
            self.notes.append(note)
        return f"held: {g}: {holds[g]}"

    def place_guest(self, v, reach):
        e = self.guest_entry(v.name)
        have = [h for h in reach if v.name in ((self.ctx.facts[h].get("guests")) or {})]
        # A guest of one architecture is never updated on a host of another (hosts.json's arch).
        have = [h for h in have if not self.arch_why(h, hosts_table.guest_arch(v.name))]
        pin = e.get("pin")
        if self.w.update and e.get("update", True) is False:
            v.why_not = "vm-update can't update it (guest/spec.json: update false)"
            return
        if pin:
            v.pc.host = pin
            if pin not in self.ctx.hosts:
                v.why_not = f"{v.name} runs on {pin} only, which is not in --hosts"
            elif pin not in have:
                v.why_not = f"{v.name} runs on {pin} only, which is unreachable or doesn't have it"
            else:
                v.hosts = [pin]
            return
        v.hosts = have
        if not have:
            v.why_not = f"{v.name} is on no reachable host"
        elif self.any_ceiling():
            from . import guest as guestmod
            self.fit_ceilings(v, guestmod.reserve_for(self.ctx.ledger, v.cell, e, guestmod.run_policy(self.cls),
                                                      bool(self.w.update)))
        if v.hosts and not v.why_not:
            self.fit_wall(v)

    # --- what a host can do: its guests, OpenZFS, HoltTest's rescuer and debs ---

    def cell_guests(self, v):
        """The guests a stic or holt cell boots or reads on its host: its own, its spec entry's
        guests, and (holt) the guests its rescuer items name (freebsd15-ufs, netbsd11...)."""
        sf = self.ctx.specs.get(v.family)
        try:
            e = sf.entry(v.name, v.variant) if sf is not None else {}
        except KeyError:
            e = {}
        out = [e.get("guest") or v.name]
        out += [g for g in keys._list(e.get("guests")) if isinstance(g, str)]
        if v.family == "holt":
            for item in keys._list(e.get("rescuer")):
                if (not isinstance(item, str) or "{" in item or item.startswith(("@", "bin/"))
                        or item.endswith((".qcow2", ".img", ".raw"))):
                    continue
                out.append(item[len("guest:"):] if item.startswith("guest:") else item)
        return list(dict.fromkeys(out))

    def needs_host_zfs(self, v):
        """classes.json's FAMILY.needs_host_zfs: a source the host mounts with vm-mount, on ZFS."""
        return v.name in ((self.cls.get(v.family) or {}).get("needs_host_zfs") or ())

    def holt_inputs(self, v, h):
        """What of HoltTest's host inputs (facts' caps) holt cell V needs on H: the BIOS
        rescuer (a Linux source, a UEFI one too: ht1.sh refuses a rebuild without it before it
        picks rescuer-uefi.qcow2, as ht1-queue.sh's cant_why; an offline one) and bin/'s debs
        (a Linux source).  None for +img and +rescue (the image is both) and the BSDs."""
        if v.family != "holt" or v.variant in ("img", "rescue"):
            return []
        sf = self.ctx.specs.get("holt")
        try:
            kind = (sf.entry(v.name) if sf is not None else {}).get("kind")
        except KeyError:
            kind = None
        out = []
        if hosts_table.guest_arch(v.name) == "arm64":
            # (an arm64 source: make-rescuer.sh --arch arm64's rescuer, and no debs: docs/design/arm64.md A6)
            return [("holt_rescuer_arm64", "no /bkoscratch/holttest1d/rescuer/rescuer-arm64.qcow2")] if kind == "linux" else []
        if kind in ("linux", "offline"):
            out.append(("holt_rescuer", "no /bkoscratch/holttest1d/rescuer/rescuer.qcow2"))
        if kind == "linux":
            out.append(("holt_debs", "no debs in /bkoscratch/holttest1d/bin"))
        return out

    def holt_files(self, v):
        """The rescuer images holt cell V's own spec entry names beside its kind's, which ht1.sh
        refuses to start without (exit 2) and no run makes: an amd64 Linux source's
        (pclinuxos-bios: rescuer-uefi.qcow2).  None for +img and +rescue, whose rescuer the image
        replaces, the BSDs, whose copies ht1-bsd.sh makes (holt_prep), or an offline or arm64
        source (holt_inputs)."""
        if v.family != "holt" or hosts_table.guest_arch(v.name) != "amd64":
            return []
        sf = self.ctx.specs.get("holt")
        try:
            e = sf.entry(v.name, v.variant) if sf is not None else {}
        except KeyError:
            return []
        if e.get("kind") != "linux":
            return []
        return [str(n) for n in keys._list(e.get("rescuer")) if str(n).endswith(".qcow2")]

    def arch_why(self, h, want):
        """Why host H can't run work of architecture WANT (amd64, arm64), or None: it can.  H's
        arch is its row's in hosts.json (amd64 when none); facts that say another machine
        (facts_host's machine: uname -m) keep it off too, as a table that is wrong about it."""
        have = hosts_table.host_arch(h)
        if have != want:
            return f"an {have} host, not {want} (hosts.json's arch)"
        m = (self.ctx.facts.get(h) or {}).get("machine")
        if m and hosts_table.machine_arch(m) != want:
            return f"its facts say machine {m}, not {want} (hosts.json's arch is wrong?)"
        return None

    def fit_arch(self, v, want):
        """Keep cell V off each host whose architecture isn't WANT (arch_why); with no host
        left, V is not runnable and says why, else its reasons name the hosts it is kept off."""
        if not v.hosts:
            return
        off = {h: w for h in v.hosts for w in [self.arch_why(h, want)] if w}
        if not off:
            return
        v.hosts = [h for h in v.hosts if h not in off]
        each = "; ".join(f"{h}: {w}" for h, w in off.items())
        if v.hosts:
            v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [f"kept off {each}"]
            if len(v.hosts) == 1 and v.pc.host == "any":
                v.pc.host = v.hosts[0]
        else:
            v.why_not = f"no host of the run can run it: {each}"

    def fit_capabilities(self, v):
        """Keep stic or holt cell V off each host that can't run it, by the host's facts: a host
        whose architecture isn't its guests' (arch_why: hosts.json's arch, a guest's by its name,
        hosts.guest_arch; facts or none); a host that isn't a fleet host (hosts.json: an image cache) whose vms/ lacks a guest the cell
        boots; a host whose caps say it has no OpenZFS, for a needs_host_zfs source; a host
        whose caps lack HoltTest's rescuer or debs, for a holt cell that needs them; a host
        without a rescuer image the source's own spec entry names (holt_files).  With no
        host left, V is not runnable and says why ("copland: no ubuntu26-zfs in its vms/", with
        "(gone since facts)" when the identity step found it gone, guest._gone_since_facts);
        else its reasons name the hosts it is kept off.  Facts with no guests part, no rescuers part or no caps
        (old facts) check nothing of it; a fleet host holds every guest, so one that lacks it
        keeps the cell, whose key says the guest is missing, as before."""
        if not v.hosts:
            return
        from . import guest as guestmod
        gs, zfs, files = self.cell_guests(v), self.needs_host_zfs(v), self.holt_files(v)
        arches = sorted({hosts_table.guest_arch(g) for g in gs})
        lack = self.__dict__.setdefault("_may_lack", {})
        off = {}
        for h in v.hosts:
            f = self.ctx.facts.get(h) or {}
            why = [w for a in arches for w in [self.arch_why(h, a)] if w]
            have = f.get("guests")
            if h not in lack:
                lack[h] = guestmod.may_lack_guests(h)
            if isinstance(have, dict) and lack[h]:
                gone = f.get("guests_gone") if isinstance(f.get("guests_gone"), dict) else {}
                why += [f"no {g} in its vms/" + (f" ({gone[g]})" if gone.get(g) else "") for g in gs if g not in have]
            caps = f.get("caps")
            if isinstance(caps, dict):
                if zfs and caps.get("zfs") is False:
                    why.append("no host OpenZFS (vm-mount reads the ZFS source on the host)")
                why += [w for k, w in self.holt_inputs(v, h) if caps.get(k) is False]
            if isinstance((f.get("rescuers") or {}).get("images"), dict):
                why += [f"no /bkoscratch/holttest1d/rescuer/{n}" for n in files if not self.has_rescuer_file(h, n)]
            if why:
                off[h] = why
        if not off:
            return
        v.hosts = [h for h in v.hosts if h not in off]
        each = "; ".join(f"{h}: {', '.join(w)}" for h, w in off.items())
        if v.hosts:
            v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [f"kept off {each}"]
            if len(v.hosts) == 1 and v.pc.host == "any":
                v.pc.host = v.hosts[0]
        else:
            v.why_not = f"no host of the run can run it: {each}"

    # --- room: a cell's reservation against each host's ceiling ---

    def any_ceiling(self):
        """True when some host's facts have a ceiling (old facts have none: nothing is checked)."""
        if not hasattr(self, "_any_ceiling"):
            self._any_ceiling = any(factsmod.ceiling(f) for f in self.ctx.facts.values())
        return self._any_ceiling

    def fit_ceilings(self, v, need):
        """Keep V off each host whose ceiling (facts.ceiling: the most one cmp-run.sh --reserve can
        ever get there) its reservation NEED exceeds: (DISK, MEM), or a function of the host
        giving it (None: not known, not checked).  With no host left, V is not runnable and says
        why ("over copland's ceiling 9.0 9.2: needs 13 6"); else its reasons name the hosts it
        is kept off.  A host whose facts have no ceiling isn't checked."""
        if not v.hosts or not self.any_ceiling():
            return
        over, needs = {}, {}
        for h in v.hosts:
            c = factsmod.ceiling(self.ctx.facts.get(h))
            if c is None:
                continue
            n = need(h) if callable(need) else need
            if factsmod.over_ceiling(n, c):
                over[h], needs[h] = c, n
        if not over:
            return
        v.hosts = [h for h in v.hosts if h not in over]
        w = factsmod.too_big_words(needs, over, not v.hosts)
        if v.hosts:
            v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [w]
            if len(v.hosts) == 1 and v.pc.host == "any":
                v.pc.host = v.hosts[0]
        else:
            v.why_not = w

    # --- wall: a long or slow cell kept off a slow host (hosts.json's max_wall_x) ---

    WALL_ROWS = 5                                      # the last N measured walls elsewhere
    OWN_ROWS, OWN_DAYS = 3, 14                         # ... and on the host itself, the last 14 days'
    WALL_VERDICTS = ("PASS", "FAIL", "FLAKY-FAIL")     # (a HARNESS or LOST row ended early: no wall)

    def measured_wall(self, cell, h, here=False):
        """CELL's measured wall in seconds, or None (none measured): the median of the last
        WALL_ROWS walls (run rows of WALL_VERDICTS, less their waits) on the hosts other than H,
        so H's own slowness never counts; with HERE, of the last OWN_ROWS on H itself, of the
        last OWN_DAYS only (an old slowness is tried again)."""
        memo = self.__dict__.setdefault("_walls", {})
        if (cell, h, here) not in memo:
            ws, n = [], self.OWN_ROWS if here else self.WALL_ROWS
            for r in sorted(self.rows_by_cell.get(cell, ()), key=lambda r: (row_t(r), r.get("id", "")), reverse=True):
                w = r.get("wall_s")
                if (r.get("kind") != "run" or r.get("verdict") not in self.WALL_VERDICTS or (r.get("host") == h) != here
                        or not isinstance(w, (int, float)) or isinstance(w, bool) or w <= 0):
                    continue
                if here:
                    t = parse_utc(row_t(r))
                    if t is None or self.ctx.now - t > self.OWN_DAYS * 86400:
                        break
                ws.append(max(w - (r.get("waits_s") or 0), 0))
                if len(ws) == n:
                    break
            memo[(cell, h, here)] = median(ws)
        return memo[(cell, h, here)]

    def family_wall(self, fam, h):
        """The median of measured_wall(C, H) over FAMILY's cells measured elsewhere, or None."""
        memo = self.__dict__.setdefault("_family_walls", {})
        if (fam, h) not in memo:
            ws = [self.measured_wall(c, h) for c in self.rows_by_cell if c.startswith(fam + ":")]
            memo[(fam, h)] = median([w for w in ws if w is not None])
        return memo[(fam, h)]

    def wall_why(self, v, h, x):
        """Why holt or guest cell V is too long or too slow for host H of max_wall_x X, or None:
        its wall elsewhere (measured_wall, else its plan estimate) over X times its family's
        median wall elsewhere (family_wall); or its own recent walls on H over X times its wall
        elsewhere and over that family median (the cells H is slow at, a short cell's minute
        or two aside)."""
        w = self.measured_wall(v.cell, h)
        fw = self.family_wall(v.family, h)
        if fw:
            e = self.estimator().cell(v.cell)["wall_s"] if w is None else w
            if e > x * fw:
                return f"~{e:.0f} s elsewhere, over its max_wall_x {x:g} x the {v.family} median {fw:.0f} s"
        own = self.measured_wall(v.cell, h, here=True)
        if w and own and own > x * w and own > (fw or 0):
            return f"~{own:.0f} s there lately, over its max_wall_x {x:g} x its ~{w:.0f} s elsewhere"
        return None

    def fit_wall(self, v):
        """Keep holt or guest cell V off each host whose max_wall_x (the host table's limit:
        choubox's, the slowest host, 2026-11-18 to 2026-12-13; no host's now) wall_why says V is too long or too slow
        for, as long as another host of V's is left: the cap moves a cell, never strands it (a
        run whose only host is capped runs it there).  Its reasons name the
        hosts it is kept off."""
        if len(v.hosts) < 2:
            return
        over = {}
        for h in v.hosts:
            x = hosts_table.limit(h, "max_wall_x")
            why = self.wall_why(v, h, x) if x else None
            if why:
                over[h] = why
        if not over or len(over) == len(v.hosts):
            return
        v.hosts = [h for h in v.hosts if h not in over]
        v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [
            "kept off " + "; ".join(f"{h}: {w}" for h, w in over.items())]
        if len(v.hosts) == 1 and v.pc.host == "any":
            v.pc.host = v.hosts[0]

    def gate_entry(self, name):
        sf = self.ctx.specs.get("gate")
        try:
            return sf.entry(name) if sf else {}
        except KeyError:
            return None

    def gate_need(self, v):
        """A gate cell's cmp-run.sh --reserve on a host (gate.reserve_for: the layer's
        host_reserve for it or reserve, its own rows' peaks), or None for one that runs on the
        Mac."""
        if v.chost == "mac" or v.name == "selftest" or not self.any_ceiling():
            return None
        from . import gate as gatemod
        e = self.gate_entry(v.name)
        if e is None:
            return None
        return lambda h: gatemod.reserve_for(e, self.ctx.ledger, v.cell, h)

    def newest_host(self, cell):
        """The host of CELL's newest run row in the ledger, or None."""
        best = None
        for r in self.ctx.ledger:
            if r.get("cell") == cell and r.get("kind") == "run" and r.get("host") and \
                    (best is None or (r.get("t") or "") > (best.get("t") or "")):
                best = r
        return best.get("host") if best else None

    def fit_gate_inputs(self, v):
        """Keep unpinned gate cell V off each host whose facts say a host input its layer needs
        is absent (gate.needed_inputs: a fork's stock baseline, made by
        testvm/audit/stock-baseline.sh; F7).  With no host left, V is not runnable and says
        which input no host has."""
        if not v.hosts:
            return
        from . import gate as gatemod
        e = self.gate_entry(v.name) or {}
        off = {h: gatemod.lacking(e, self.ctx.facts.get(h)) for h in v.hosts}
        off = {h: x for h, x in off.items() if x}
        if not off:
            return
        v.hosts = [h for h in v.hosts if h not in off]
        miss = sorted({p for x in off.values() for p in x})
        if v.hosts:
            v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [
                f"kept off {', '.join(sorted(off))}: no {', '.join(miss)} there"]
            if len(v.hosts) == 1 and v.pc.host == "any":
                v.pc.host = v.hosts[0]
        else:
            v.why_not = (f"no host in --hosts has {', '.join(miss)}"
                         + (" (testvm/audit/stock-baseline.sh makes it)" if any("/stock/" in p for p in miss) else ""))

    def holt_need(self, v, h):
        """A holt cell's --reserve D M on host H, as ht1-queue.sh takes it: ram-size.sh with the
        table's row for H (else the largest), without H's peaks.tsv, which stays on H (a host with
        no runs logged sizes so too).  None: ram-size.sh can't say."""
        name = v.name + (f"+{v.variant}" if v.variant else "")
        cache = self.__dict__.setdefault("_holt_sizes", {})
        if name not in cache.setdefault(h, {}):
            names = {name}
            if self.fam == "holt":
                try:
                    names |= {c[5:] for c in self.universe() if c.startswith("holt:")}
                except PlanError:
                    pass
            cache[h].update(self.ram_sizes(h, sorted(n for n in names if n not in cache[h])))
            cache[h].setdefault(name, None)
        return cache[h][name]

    def holt_need_here(self, v, h):
        """holt_need on H as H's runner reserves it: on a host whose holt_disk_mode is on (the
        host table), a cell over H's RAM-disk ceiling (its D) runs on /bkoscratch there
        (ht1-queue.sh's DISK_OVER: --reserve 0 M), so only its memory is held to the ceiling.
        Not a +img or +rescue cell: ht1.sh runs them only in the RAM disk, so its D stays held to the ceiling.
        A host whose scratch_mode is overflow or ssd (RAM first, the SSD for overflow, 2026-11-23)
        does the same, under cmp-run.sh --reserve-ssd D M, and so only with room for the cell's D
        on its SSD (the facts' free space of /bkoscratch above the host's ssd_floor_gib; unknown:
        not checked): a host short of free SSD keeps the cell's D held to its RAM-disk ceiling.
        With mode ssd every cell is the SSD's.  With overflow a cell that fits the RAM-disk
        ceiling is the RAM disk's, whatever its size (RAM first: ht1-queue.sh's place puts it
        in an SSD slot only when no RAM slot is free or the RAM disk has no room for it as it
        starts; no size cutoff).  The mode is the runner's own (hosts.holt_scratch): overflow
        with no SSD slot is ram, with no RAM slot ssd.  How many jobs run at once is holt_jobs,
        whatever the slots (the estimate's packing, estimates.pack)."""
        n = self.holt_need(v, h)
        if n is None or v.variant in ("img", "rescue"):
            return n
        lim = hosts_table.limits(h)
        mode = hosts_table.holt_scratch(h)
        if mode == "ram" and not lim["holt_disk_mode"]:
            return n
        f = self.ctx.facts.get(h)
        if mode != "ram":
            free = ((f or {}).get("preflight") or {}).get("scratch_free_gb")
            if isinstance(free, (int, float)) and n[0] > free * 1e9 / 2 ** 30 - lim["ssd_floor_gib"] + 1e-9:
                return n
            if mode == "ssd":
                return (0.0, n[1])
        c = factsmod.ceiling(f)
        if c is not None and n[0] > c[0] + 1e-9:
            return (0.0, n[1])
        return n

    def ram_sizes(self, h, names):
        """{GUEST[+VARIANT]: (D, M)} from the checkout's ram-size.sh --host H --peaks /dev/null."""
        script = os.path.join(self.ctx.checkout, RAM_SIZE)
        names = [n for n in names if RAM_SIZE_NAME.match(n)]
        if not names or not os.path.isfile(script):
            return {}
        try:
            p = subprocess.run(["bash", script, "--host", h, "--peaks", "/dev/null"] + names, capture_output=True,
                               text=True, timeout=60, stdin=subprocess.DEVNULL)
        except (OSError, subprocess.TimeoutExpired):
            return {}
        out = {}
        for line in p.stdout.splitlines() if p.returncode == 0 else ():
            f = line.split()
            try:
                out[f[0]] = (float(f[1]), float(f[2]))
            except (IndexError, ValueError):
                continue
        return out

    def image_round_why(self, hosts):
        """Why the proof cells wait (img-speed.md §10, C10), or None: an img-round.sh round holds
        images/.round.lock on one of HOSTS (its facts' image_round), so its images are being built
        or fanned out, and ImgTest2 and the +img panel start only once its fan-out has ended."""
        held = [(h, r) for h in hosts for r in [(self.ctx.facts.get(h) or {}).get("image_round") or {}] if r.get("held")]
        if not held:
            return None
        names = sorted({r.get("round") or "?" for _, r in held})
        return (f"image round {', '.join(names)} holds images/.round.lock on {', '.join(h for h, _ in held)}: its build"
                f" or fan-out has not ended, and the proof cells start only once it has (img-speed.md §10); run again then")

    def place_img(self, v, reach):
        why = self.image_round_why(reach)
        if why:
            v.hosts, v.why_not = [], why
            return
        ims = {h: ((self.ctx.facts[h].get("images") or {}).get(v.name)) for h in reach}
        v.hosts = [h for h, im in ims.items() if im and im.get("done_exit") is not None]
        if not v.hosts:
            building = any(im and im.get("done_exit") is None for im in ims.values())
            v.why_not = (f"images/{v.name}/done.exit is missing: a build is under way, or stopped before its end"
                         if building else f"no current image of {v.name} on a reachable host")
            return
        # The boot job's reservation at width 1: the runner widens it only as far as the ceiling holds.
        from . import img as imgmod
        modes = imgmod.modes_of(self.ctx.specs.get("img"), v.name)
        self.fit_ceilings(v, lambda h: imgmod.boot_reserve(imgmod.image_size(self.ctx.facts, h, v.name), 1, modes))

    def place_img_panel(self, v):
        plat, e = self.panel_of(v.name)
        if e.get("blocked"):
            v.hosts, v.why_not = [], f"blocked: {e['blocked']}"
            return
        self.place_pinned(v, plat)

    def place_rescue(self, v):
        """A +rescue cell goes to the hosts with its platform's image whose rescue-bin has the
        platform's bko-rescue, the one the run puts on it, and one an image round would ship with
        this run's bko-holt (rescue_unfit).  Where rescue/ has changed since that bko-rescue, the
        cell and a note say so, and it doesn't run where that could tell nothing new (rescue_spent)."""
        plat = self.spec_plat(v.name)
        self.place_pinned(v, plat)
        have = [h for h in v.hosts if self.rescue_bin_of(h, plat)]
        fit = [h for h in have if not self.rescue_unfit(h, plat)]
        if v.hosts and not have:
            v.why_not = (f"no rescue-bin/{plat}/bko-rescue on {', '.join(v.hosts)}: the next image's comes from there"
                         f" ({rescue_refresh('COMMIT', ' ' + plat)})")
        elif have and not fit:
            v.unfit, v.why_not = True, self.rescue_unfit(have[0], plat)
        elif len(fit) < len(v.hosts):
            v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [
                f"only {', '.join(fit)} have rescue-bin/{plat}/bko-rescue" +
                (", one that goes with this bko-holt" if len(fit) < len(have) else "")]
        old = {h: x for h, x in ((h, self.rescue_behind(h, plat)) for h in fit) if x}
        spent = {h: x for h, x in ((h, self.rescue_spent(v.cell, h, plat)) for h in old) if x}
        v.hosts = [h for h in fit if h not in spent]
        if old and not v.hosts:
            v.behind = old[fit[0]], spent[fit[0]]
            v.why_not = f"refresh rescue-bin first ({rescue_refresh(self.ctx.head)}): {v.behind[0]}; {v.behind[1]}"
        elif v.hosts and all(h in old for h in v.hosts):
            v.behind = old[v.hosts[0]], None
            v.pc.reasons_extra = list(getattr(v.pc, "reasons_extra", None) or []) + [f"{v.behind[0]}: refresh rescue-bin to test that"]

    def rescue_bin_of(self, h, plat):
        """The sha256 of PLAT's bko-rescue in host H's rescue-bin (the next image's), or None."""
        return (((self.ctx.facts.get(h) or {}).get("rescue_bin") or {}).get("sums") or {}).get(plat)

    def holt_from(self):
        """The commit this checkout's holt code is from, the oldest a round's holt-bin could name for
        it; None when it's no commit's (holt/ is uncommitted, or a --holt-bin set is tested)."""
        if self._holt_from is None:
            self._holt_from = ""    # (by CODE, which a run's re-plan has as its first plan had it: ctx.src)
            if not self.opts.get("holt_sha256") and self.holt_code_at(self.ctx.head) == self.tree_holt_code():
                # (carry.holt_code_paths' paths)
                self._holt_from = self.ctx.git.run("log", "-1", "--format=%H", self.ctx.head, "--", "holt", ":(exclude)holt/target",
                                                   ":(exclude)holt/tests", ":(exclude,glob)holt/**/*.md").stdout.decode().strip()
        return self._holt_from or None

    def rescue_unfit(self, h, plat):
        """Why no image round would ship host H's rescue-bin's bko-rescue with this run's bko-holt, as
        img_round.py's rescue_check has it (bko-holt's commit is bko-rescue's or an ancestor of it),
        or None.  Of two that never ship together a PASS says nothing, and a FAIL (an older bko-rescue
        doesn't know what a newer bko-holt says) would refuse the images that carry this bko-rescue
        with the bko-holt it was made for."""
        rc = (((self.ctx.facts.get(h) or {}).get("rescue_bin") or {}).get("commits") or {}).get(plat)
        if rc not in self._unfit:
            self._unfit[rc] = self._rescue_unfit(rc)
        return self._unfit[rc]

    def _rescue_unfit(self, rc):
        git, head, hc, rnd = self.ctx.git, self.ctx.head, self.holt_from(), img_round()
        if hc and rc and git.rev(rc) and not carry.holt_code_paths(git.names(rc, head, ("holt",))):
            return None         # (the code both were made from, whatever changed and was taken back between)

        def ancestor(a, b):
            return rnd.is_ancestor(a, b, self.ctx.checkout)
        why = rnd.rescue_check({"P": {"holt": hc, "holt_bin": True, "rescue": rc, "rescue_bin": True}}, ["P"], ancestor)[0].get("P")
        if not why:
            return None
        do = f"refresh rescue-bin first ({rescue_refresh(head if hc else 'COMMIT')})"
        if hc and rc and ancestor(rc, hc) is True:
            return f"{do}: its bko-rescue is {rc[:9]}'s, this bko-holt {hc[:9]}'s, and no image round ships an older bko-rescue"
        if not hc and not self.opts.get("holt_sha256"):
            return f"commit holt/ and {do}: this bko-holt is no commit's, so no image round ships it"
        return f"no image round ships rescue-bin's bko-rescue with this bko-holt: {why}"

    def rescue_behind(self, h, plat):
        """What HEAD has of bko-rescue's program and host H's rescue-bin's bko-rescue hasn't, in words, or
        None: nothing but comments, test code and version lines, or a bko-rescue newer than HEAD.  (A round
        may ship it all the same: rescue_check asks only what bko-holt it goes with.)"""
        return self._rescue_behind((((self.ctx.facts.get(h) or {}).get("rescue_bin") or {}).get("commits") or {}).get(plat))

    def _rescue_behind(self, rc):
        git, head = self.ctx.git, self.ctx.head
        if rc not in self._behind:
            self._behind[rc] = None
            if rc and git.rev(rc):
                def crate(rev):
                    src = keys.GitSource(self.ctx.checkout, rev, scope=keys.RESCUE_SCOPE)
                    return rustcode.Crate(src.files(), src.read, "rescue/", keys.RESCUE_SCOPE[1:])
                paths = keys.rescue_code_paths(git.names(rc, head, keys.RESCUE_SCOPE))
                same = rustcode.unshipped(crate(rc), crate(head), paths) if paths else {}
                paths = [p for p in paths if p not in same]
                if not carry.version_only_files(paths, lambda p: git.show(rc, p), lambda p: git.show(head, p))[0]:
                    n = int(git.run("rev-list", "--count", f"{rc}..{head}", "--", *paths).stdout)
                    if n:
                        self._behind[rc] = (f"rescue-bin's bko-rescue is {rc[:9]}'s, and rescue/ has changed since "
                                            f"({n} commit{'s' if n > 1 else ''}: {', '.join(paths[:3])}{' ...' if len(paths) > 3 else ''})")
        return self._behind[rc]

    def rescue_spent(self, cell, h, plat):
        """Why +rescue CELL can tell nothing new of host H's rescue-bin's bko-rescue, which rescue/ has moved on
        from (rescue_behind), or None: its newest run of just what it would run now failed (a FAIL that the
        harness, the judge, the guest or the image may have caused, changed since, another run can answer), or
        what drives it has changed since too (rescue_moved)."""
        v, hexd = View(cell, "holt"), self.rescue_bin_of(h, plat)
        res, made = self.resolve(v, h), {f"rescuer/{n}" for n in self.holt_prep(v.name)}

        def differ(r, now):
            return {n for g, n, a, b in self.name_diffs(r["inputs"], now.inputs, [g for g in HARD if g != "bin"])} if now else set()

        def as_now(r):      # (each host makes its own of the one-time rescuers: one is held to the disk of the host that ran)
            return res is not None and r["inputs"]["bin"].get(f"{plat}/bko-holt") == "code:" + self.tree_holt_code() \
                and not differ(r, res) - made and not differ(r, self.resolve(v, r.get("host"))) & made
        last = next((r for r in self.rescue_runs(cell, plat, hexd) if pass_like(r) or as_now(r)), None)
        if last and last.get("verdict") == "FAIL" and self.own_fail(v, last):
            return f"its newest run of these two binaries, with all else as it is now, is a FAIL ({last.get('id')})"
        return self.rescue_moved(cell, plat, hexd, self.ctx.facts[h]["rescue_bin"]["commits"][plat])

    def rescue_runs(self, cell, plat, hexd):
        """+rescue CELL's runs of the bko-rescue whose sha256 is HEXD, newest first."""
        return [r for r in (self.bin_rows().get(("holt", f"{plat}/bko-rescue", f"sha256:{hexd}")) or {}).get(cell) or ()
                if r.get("kind") == "run"]

    def rescue_moved(self, cell, plat, hexd, rc):
        """Why +rescue CELL's run of the bko-rescue HEXD, which is commit RC's, would pair it with what it wasn't
        made for, or None: what drives bko-rescue in the run (the files its entry has and the +img cell's hasn't:
        the launcher, the driver) has changed since RC, and its newest run was no PASS with them as they are."""
        sf, name, rows = self.ctx.specs.get("holt"), keys.Cell(cell).name, self.rescue_runs(cell, plat, hexd)
        own, img = (keys._list(sf.entry(name, x).get("harness")) for x in ("rescue", "img"))
        moved = sorted(self.changed_paths(rc, {}, [p for p in own if p not in img]))
        now = {p: f"sha256:{self.ctx.src.sha256(p)}" for p in moved}
        was = rows[0] if rows else None
        if not moved or was and pass_like(was) and now.items() <= ((was.get("inputs") or {}).get("harness") or {}).items():
            return None
        return f"{', '.join(moved)} changed since too, and a run would pair {'them' if len(moved) > 1 else 'it'} with the old bko-rescue"

    def rescue_notes(self, views):
        """The plan's and the report's notes of what the +rescue cells leave untested, however long rescue-bin
        stays behind: those rescue_unfit keeps from running, and what rescue/ has that rescue-bin hasn't."""
        by, behind = {}, {}
        for v in views:
            if v.unfit:
                by.setdefault(v.why_not, []).append(v.cell)
            elif v.behind:
                behind.setdefault(v.behind[0], {}).setdefault(v.behind[1], []).append(v.cell)
        for why, cells in by.items():
            self.notes.append(f"bko-rescue not tested with this bko-holt: {', '.join(cells)} not run ({why})")
        for what, whys in behind.items():
            self.notes.append(f"bko-rescue not tested as rescue/ has it now ({what}): " + "; ".join(
                f"{', '.join(cells)} " + (f"not run ({why})" if why else "on the older one") for why, cells in whys.items()) +
                f"; to test it, {rescue_refresh(self.ctx.head)}")

    def spec_plat(self, guest):
        """The platform of holt source GUEST (holt/spec.json's plat; linux without one)."""
        sf = self.ctx.specs.get("holt")
        try:
            return (sf.entry(guest).get("plat") if sf is not None else None) or "linux"
        except KeyError:
            return "linux"

    def place_pinned(self, v, plat):
        """Cell V boots PLAT's pinned rescue image: the hosts with a current one, their pin's binaries the image's."""
        why = self.image_round_why(v.hosts)
        if why:
            v.hosts, v.why_not = [], why
            return
        ims = {h: ((self.ctx.facts.get(h) or {}).get("images") or {}).get(plat) for h in v.hosts}
        ok = [h for h, im in ims.items() if im and not (im.get("pin") or {}).get("bins_stale")]
        if not ok and v.hosts:
            stale = [h for h, im in ims.items() if im]
            v.why_not = (f"the {plat} image's binaries no longer match bko-bin.sha256 (bins-stale on {', '.join(stale)}:"
                         f" its img-pin/{plat}/bins-stale says what was looked for and what brings it in line;"
                         f" stick/img-xcopy.sh brings holt-bin along with the image)"
                         if stale else f"no current image of {plat} on a reachable host")
        v.hosts = ok

    def holt_uefi(self, guest):
        """R17: a Linux-kind source with --uefi (classes.json holt.uefi, or holt/spec.json's
        firmware for a linux or offline entry)."""
        if guest in self.cls["holt"].get("uefi", ()):
            return True
        sf = self.ctx.specs.get("holt")
        try:
            e = sf.entry(guest) if sf is not None else {}
        except KeyError:
            return False
        return e.get("firmware") == "uefi" and e.get("kind") in ("linux", "offline")

    def has_uefi_rescuer(self, h):
        imgs = (((self.ctx.facts.get(h) or {}).get("rescuers") or {}).get("images") or {})
        return any(str(n).endswith("rescuer-uefi.qcow2") for n in imgs)

    def holt_prep(self, guest):
        """The one-time rescuer preps a BSD-kind source needs (holt/spec.json's rescuer names
        that are files, NAME.qcow2: openbsd8-newduid, dragonfly6-newfsid, omnios60-reguid),
        which ht1-bsd.sh makes on a host without them (an hour for DragonFly's) and whose
        imgsum is in the cell's key.  Its cells go to the hosts holding them (F11), as a UEFI
        source's go to the hosts with rescuer-uefi.qcow2; with none, anywhere."""
        sf = self.ctx.specs.get("holt")
        try:
            e = sf.entry(guest) if sf is not None else {}
        except KeyError:
            return []
        if e.get("kind") != "bsd":
            return []
        return [str(n) for n in e.get("rescuer") or () if str(n).endswith(".qcow2")]

    def has_rescuer_file(self, h, name):
        imgs = (((self.ctx.facts.get(h) or {}).get("rescuers") or {}).get("images") or {})
        return name in imgs

    def stic_spec(self, guest):
        if not hasattr(self, "_stic_specs"):
            try:
                self._stic_specs = self.ctx.drive.load_specs(self.ctx.drive.all_guests())
            except SystemExit as e:
                raise PlanError(str(e))
        return self._stic_specs.get(guest)

    def stic_need_here(self, spec, h):
        """A stic check's (DISK, MEM) as host H's ceiling holds it: (spec.d, spec.m), but for a
        check whose scratch can overflow to the SSD (spec.overflow: scratch.sh's stic_scratch,
        img-speed F9) on a host whose scratch_mode is overflow or ssd, a DISK over H's RAM-disk
        ceiling goes to /bkoscratch under cmp-run.sh --reserve-ssd, so only its memory is held
        to the ceiling, (0.0, M): as holt_need_here, only with room for its D on the SSD (the
        facts' free space of /bkoscratch above H's ssd_floor_gib; unknown: not checked)."""
        n = (spec.d, spec.m)
        if not getattr(spec, "overflow", False) or hosts_table.scratch_mode(h) not in ("overflow", "ssd"):
            return n
        f = self.ctx.facts.get(h)
        c = factsmod.ceiling(f)
        if c is None or n[0] <= c[0] + 1e-9:
            return n
        free = ((f or {}).get("preflight") or {}).get("scratch_free_gb")
        if isinstance(free, (int, float)) and n[0] > free * 1e9 / 2 ** 30 - hosts_table.limits(h)["ssd_floor_gib"] + 1e-9:
            return n
        return (0.0, n[1])

    def stic_ceiling(self, h):
        """Host H's ceiling as drive.py's placement takes it (facts.ceiling, None: not known),
        with a third figure, the SSD's room for a check that can overflow there (drive.py's
        ssd_most): the facts' free space of /bkoscratch above H's ssd_floor_gib where H's
        scratch_mode is overflow or ssd (free space not known: not checked), else none."""
        c = factsmod.ceiling(self.ctx.facts.get(h))
        if c is None or hosts_table.scratch_mode(h) not in ("overflow", "ssd"):
            return c
        free = ((self.ctx.facts.get(h) or {}).get("preflight") or {}).get("scratch_free_gb")
        if not isinstance(free, (int, float)):
            return c + (1e6,)
        return c + (max(0.0, free * 1e9 / 2 ** 30 - hosts_table.limits(h)["ssd_floor_gib"]),)

    def have(self, h):
        sf = (((self.ctx.facts.get(h) or {}).get("sets") or {}).get(self.set_name) or {})
        return set((sf.get("sums") or {}).keys())

    def has_bins(self, h, spec):
        if spec is None:
            return False
        return self.ctx.drive.has_bins(spec, self.have(h))

    # --- the rules ---

    def match_host(self, v, r):
        """The host whose K a row matches (else its own host, else the first)."""
        if r.get("host") in v.res and v.pc.keys.get(r["host"]) == r.get("key"):
            return r["host"]
        for h, k in v.pc.keys.items():
            if k == r.get("key"):
                return h
        if r.get("host") in v.res:
            return r["host"]
        return next(iter(v.res), None)

    def groups_on(self, v, h):
        if h in v.grp:
            return v.grp[h]
        res = self.resolve(v, h)
        return res.groups if res is not None else None

    def inputs_on(self, v, h):
        if h in v.inp:
            return v.inp[h]
        res = self.resolve(v, h)
        return res.inputs if res is not None else {}

    def canaries(self, fam):
        c = self.cls.get(fam, {}).get("canaries")
        if isinstance(c, dict):
            return [f"{fam}:{g}" for g in c]
        return [f"{fam}:{g}" for g in (c or ())]

    def canary_rows_ok(self, fam, digest):
        """(True, []) when every runnable canary of FAM has a PASS-like valid row with this
        plumbing digest; else (False, the canaries still to pass).  Canaries no host can run
        are left out (and noted); with none runnable it isn't verified."""
        runnable, waiting, left_out = [], [], []
        for c in self.canaries(fam):
            cv = self.view(c)
            if not cv.hosts:
                left_out.append(c)
                continue
            runnable.append(c)
            newest = next((r for r in cv.rows if (r.get("groups") or {}).get("plumbing") == digest
                           and r.get("kind") in DECISIVE_KINDS and r.get("verdict") in DECISIVE_VERDICTS), None)
            if newest is None or not pass_like(newest):
                waiting.append(c)
        if left_out:
            n = f"canaries no host can run, left out of canary-verified: {', '.join(left_out)}"
            if n not in self.notes:
                self.notes.append(n)
        if not runnable:
            return False, ["no runnable canary"]
        return (not waiting), waiting

    def name_diffs(self, old, new, groups):
        out = []
        for g, n, a, b in keys.diff_inputs(old or {}, new or {}):
            if g in groups:
                out.append((g, n, a, b))
        return out

    def fmt_diffs(self, diffs, limit=4, v=None):
        """Per-name differences as the plan prints them (a binary's #digest left out beside the
        binary itself), with the binaries' source commits when V's last PASS names them."""
        names = {n for g, n, a, b in diffs}
        diffs = [d for d in diffs if not (d[1].endswith("#digest") and d[1][:-len("#digest")] in names)]
        parts = []
        for g, n, a, b in diffs[:limit]:
            parts.append(f"{g}:{n} {short(a)}->{short(b)}" + (self.commit_move(v, n) if g == "bin" else ""))
        if len(diffs) > limit:
            parts.append(f"(+{len(diffs) - limit} more)")
        return parts

    def commit_move(self, v, name):
        """ (rustic b518f42->6ccec58) for an archiver binary whose source commits moved."""
        if v is None or v.P is None or not name.endswith(("restic-bko", "rustic-bko")):
            return ""
        old = bin_commits((v.P.get("meta") or {}).get("bin"), name)
        if self.pending:
            new = self.fork_heads()
        else:
            h = self.match_host(v, v.P)
            new = bin_commits((((self.ctx.facts.get(h) or {}).get("sets") or {}).get(self.set_name)), name)
        mv = [f"{r} {old[r][:7]}->{new[r][:7]}" for r in carry.binary_repos(name)
              if old.get(r) and new.get(r) and old[r] != new[r]]
        return f" ({', '.join(mv)})" if mv else ""

    def classify(self, v):
        from . import report
        pc = v.pc
        pc.reasons = list(getattr(pc, "reasons_extra", []))
        fresh = self.fresh.get(v.cell)
        if v.P is not None:
            pc.last_pass = {"id": v.P.get("id"), "t": v.P.get("t"), "key": v.P.get("key"), "host": v.P.get("host")}
        if not v.res:
            pc.status, pc.rule = "not-runnable", fresh[0] if fresh else None
            pc.reasons.append(v.why_not or "no host can run it")
            return
        if self.pending and v.family == self.fam:
            self.predict_unbuilt(v)
        if fresh:
            pc.status, pc.rule = "due", fresh[0]
            pc.reasons += fresh[1]
            self.explain_current(v)
            return
        ks = set(pc.keys.values())
        at_k, failing = self.ev.standing(v.cell, pc.keys)
        if at_k:
            top = at_k[0]
            if failing:             # to-class only when every failing key is: a real FAIL at one key still reruns
                top = min(failing, key=lambda r: (bool((r.get("extra") or {}).get("to_class_only")),
                                                  report.shown(r) == report.TO_CLASS))
            # (a boot that failed on one host is boot-tested again before another one's panel runs)
            if v.family == "img" and all(self.panel_failed(r) for r in failing) and self.panel_owed(v, at_k, ks):
                return
            if top.get("verdict") in ("FAIL", "FLAKY-FAIL"):
                if (top.get("extra") or {}).get("to_class_only"):
                    pc.status, pc.rule = "to-class", None
                    if report.shown(top) != report.TO_CLASS:    # a standing fault, or a real FAIL's rerun
                        pc.shown = report.shown(top)
                    pc.reasons.append(f"{pc.shown + ', ' if pc.shown else ''}to be classed: {top.get('id')} "
                                      f"(t2 guest-lines {top.get('run')}, or a guest/limits.json entry)")
                    return
                pc.status, pc.rule = "due", "failed"
                pc.reasons.append(f"{top.get('verdict')} at this key: {top.get('id')} ({(top.get('t') or '')[:10]})")
                if any(pass_like(r) and r.get("key") == top.get("key") for r in at_k):
                    pc.reasons.append("verdict changed at an unchanged key")
                    self.verdict_changed.append(v.cell)
                self.run_at(v, {r.get("key") for r in failing})
                return
            if v.family in ("guest", "img"):
                lacking = [h for h, k in pc.keys.items()
                           if not any(r.get("key") == k and pass_like(r) for r in at_k)]
                if lacking:     # a QEMU moved, or an image rebuilt, on one host: every reachable host's key needs a PASS
                    v.hosts = lacking
                    pc.host = lacking[0]
                    self.changed(v, lacking[0])
                    return
            if self.unmapped_for(v, top):       # (its class may have had a newer PASS, run with those files)
                top = self.class_pass(v) or top
            self.at_pass(v, top)
            return
        if failing:
            later = failing[0]
            word = report.shown(later)      # (new log lines alone are no failure: rule to-class)
            pc.status, pc.rule = "due", "to-class" if word == report.TO_CLASS else "failed"
            pc.reasons.append(f"{word} after its last PASS"
                              f"{' at that key' if later.get('key') == v.P.get('key') else ', at another key'}: "
                              f"{later.get('id')}; inputs changed since")
            return
        if v.P is None:
            pc.status = "due"
            pc.rule = {"holt": "img:panel" if v.variant == "img" else "holt:new", "img": "img:new"}.get(v.family, "new")
            unc = [r for r in v.unc if r.get("key") in ks]
            if unc:
                pc.rule = "pass-uncommitted"
                pc.reasons.append(f"PASS from an uncommitted copy ({unc[0].get('id')}): counts once committed")
            else:
                pc.reasons.append("no PASS yet")
            return
        R = self.class_pass(v)
        if R is not None:
            self.at_pass(v, R)
            return
        v.P = self.class_base(v)
        pc.last_pass = {"id": v.P.get("id"), "t": v.P.get("t"), "key": v.P.get("key"), "host": v.P.get("host")}
        self.changed(v)

    def run_at(self, v, ks):
        """V, due, runs on the hosts alone whose key is one of KS, where what is asked of it is open: a PASS at another's
        key would answer nothing.  Its other keys go (every runner takes a cell's hosts from them), but for a SticTest
        guest's, as drive.py takes no host per guest: that one gets one host, and a drive.py round of its own there (stic.py)."""
        pc = v.pc
        on = [h for h, k in pc.keys.items() if k in ks]
        if not on or len(on) == len(pc.keys):
            return
        if v.family == "stic":
            on = hosts_table.tie_order(on)[:1]
        else:
            v.uncut = dict(pc.keys)
            pc.keys = {h: pc.keys[h] for h in on}
            v.hosts = [h for h in v.hosts if h in on]
        if len(on) == 1:
            pc.host = on[0]
        pc.reasons.append(f"on {', '.join(on)}: the inputs differ between hosts")

    @staticmethod
    def all_keys(v):
        """V's keys now, {host: K}, on every host that may run it."""
        return dict(v.uncut or v.pc.keys)

    def own_fail(self, v, r):
        """Whether R is a FAIL of V's own that counts at any key (own_fail says which don't)."""
        return self.valid(r)[1] and own_fail(r, v.name, self.ctx.specs.json(FLAKES)[0])

    @staticmethod
    def panel_failed(r):
        """Whether R, an image's FAIL, is its panel's: its boot had passed."""
        return ((r.get("extra") or {}).get("panel") or {}).get("result") == "fail"

    def panel_owed(self, v, at_k, ks):
        """img:P whose newest decisive row at its key leaves the panel owed, failed, or blocked
        by something that's gone: due, and the runner re-runs only the panel.  `release` requires
        the panel: a boot PASS whose panel didn't pass is owed too (never run, or still blocked:
        the runner's release check then ends the word nonzero)."""
        panel = self.img_panel().get(v.name) or {}
        blocked = panel.get("blocked")
        for k in sorted(ks):
            r = next((x for x in at_k if x.get("key") == k), None)
            if r is not None and r.get("origin"):
                # (a boot row's own .panel row supersedes it, whatever their times and ids say)
                r = next((x for x in at_k if x.get("key") == k and x.get("origin") == r["origin"] + ".panel"), r)
            res = ((r or {}).get("extra") or {}).get("panel") or {}
            result = res.get("result")
            if result in ("owed", "fail") or (result == "blocked" and not blocked):
                v.pc.status, v.pc.rule = "due", "img:panel-owed"
                v.pc.reasons.append(f"its panel is {result}: {r.get('id')}")
                self.run_at(v, {k})
                return True
            if self.w.release and r is not None and pass_like(r) and result != "pass" and panel.get("guests"):
                v.pc.status, v.pc.rule = "due", "img:panel-owed"
                v.pc.reasons.append(f"release requires the panel, and its panel is {result or 'not recorded'}: {r.get('id')}")
                self.run_at(v, {k})
                return True
        return False

    def explain_current(self, v):
        """A fresh cell's reasons say how it stands in the ledger."""
        ks = set(v.pc.keys.values())
        if any(r.get("key") in ks and pass_like(r) for r in v.rows):
            v.pc.reasons.append("PASS at this key already")
        elif v.P is None:
            v.pc.reasons.append("no PASS yet")

    def at_pass(self, v, R):
        pc = v.pc
        unm = self.unmapped_for(v, R)
        if unm:
            # R5 (a): a file no spec names changes no key, so rule 4a looks past a PASS at K too
            pc.status, pc.rule = "due", "changed:unmapped"
            pc.reasons += unm[:20]
            return
        via = self.rows_by_id.get(R.get("via")) if R.get("kind") == "class" else None
        if via is not None:
            top = next((r for r in self.view(via["cell"]).rows if r.get("key") == via.get("key")
                        and r.get("kind") in DECISIVE_KINDS and r.get("verdict") in DECISIVE_VERDICTS), None)
            if top is not None and top.get("verdict") in ("FAIL", "FLAKY-FAIL"):
                pc.status, pc.rule = "due", "fanout:" + str(R.get("rule") or "class:?").split(":", 1)[-1]
                pc.reasons.append(f"its class row stands on {via['cell']}, which {top.get('verdict')}ed at that key since: "
                                  f"{top.get('id')}")
                return
        if self.fallen(v, R):
            return
        now, g_now = self.now_at(v, R)
        rg = R.get("groups") or {}
        pc.last_pass = {"id": R.get("id"), "t": R.get("t"), "key": R.get("key"), "host": R.get("host")}
        if self.canary_due(v, R):
            return
        if g_now.get("plumbing") != rg.get("plumbing"):
            diffs = self.name_diffs(R.get("inputs"), now, ("plumbing",))
            self.plumbing_changed = True
            if v.family == "img":   # no canaries: ImgTest2 tests the images built since their PASS
                pc.status = "soft-stale"
                pc.reasons.append("plumbing changed" + (": " + "; ".join(self.fmt_diffs(diffs, 2)) if diffs else ""))
                return
            ok, waiting = self.canary_rows_ok(v.family, g_now.get("plumbing"))
            if ok:
                pc.status, pc.rule = "canary-verified", None
                pc.reasons.append("plumbing changed; every canary passed with it")
            else:
                pc.status, pc.rule = "awaiting-canaries", None
                pc.reasons.append("plumbing changed: waiting for " + ", ".join(waiting))
            return
        if g_now.get("soft") != rg.get("soft"):
            diffs = self.name_diffs(R.get("inputs"), now, ("soft",))
            guest_only = bool(diffs) and all(":" in n for _, n, _, _ in diffs)   # a guest's generation or fine fingerprint
            pc.status = "soft-stale"
            if guest_only:
                who = sorted({n.split(":", 1)[0] for _, n, _, _ in diffs})
                pc.reasons.append(f"{', '.join(who)} soft inputs changed: " + "; ".join(self.fmt_diffs(diffs, 2)))
            else:
                pc.reasons.append("host versions changed" + (": " + "; ".join(self.fmt_diffs(diffs, 2)) if diffs else ""))
            return
        unk = sorted({f"{g}:{n}" for h in v.res for g, x in (v.inp.get(h) or {}).items() if g in ("guest", "xguest")
                      for n, val in (x or {}).items() if val == keys.UNKNOWN_IMG})
        if unk:
            # an identity not summed yet is treated as changed (keys.py): a PASS at it proves nothing
            groups = [g for g in HARD if any(u.startswith(g + ":") for u in unk)]
            pc.status, pc.rule = "due", "changed:" + "+".join(groups)
            pc.reasons.append("identity unknown, treated as changed: " + ", ".join(unk[:4]))
            return
        pc.status = "current"
        if R.get("cell") != v.cell:     # (class_pass)
            pc.reasons.append(f"{R.get('host')}'s PASS stands: {R.get('id')} ({(R.get('t') or '')[:10]})")

    def now_at(self, v, R):
        """(V's inputs, their groups) as they are now where V has the PASS R: a derived row's plumbing and host versions are
        those of the host that the run it stands on had (evidence.as_ran)."""
        h, on = self.match_host(v, R), (R.get("extra") or {}).get("ran_on")
        if on == h or on not in v.inp:
            return self.inputs_on(v, h), self.groups_on(v, h) or {}
        now = evidence.as_ran(self.inputs_on(v, h), {"inputs": v.inp[on]})
        return now, keys.groups(now)

    def canary_due(self, v, R):
        """Makes V due when it is a canary and the plumbing or the host versions have changed since the run of R, its last PASS
        or the class mate's by which it would have one: it runs itself then, and isn't carried or covered."""
        if v.family == "img" or v.cell not in self.canaries(v.family):
            return False
        now, g_now = self.now_at(v, R)
        for g, rule, what in (("plumbing", "canary:plumbing", "plumbing changed"), ("soft", "canary:host", "host versions changed")):
            if g_now.get(g) != (R.get("groups") or {}).get(g):
                diffs = self.name_diffs(R.get("inputs"), now, (g,))
                if g == "soft" and diffs and all(":" in n for _, n, _, _ in diffs):     # (a guest's, no host's)
                    return False
                diffs = [d for d in diffs if R.get("cell") == v.cell or ":" not in d[1].split("/")[0]]
                self.plumbing_changed = self.plumbing_changed or g == "plumbing"
                v.pc.status, v.pc.rule = "due", rule
                v.pc.reasons += self.fmt_diffs(diffs) or [what]
                return True
        return False

    def changed(self, v, host=None):
        pc, P = v.pc, v.P
        h = host or self.match_host(v, P)
        if h not in v.inp:
            h = next(iter(v.inp))
        now_g, now_i = v.grp[h], v.inp[h]
        pg = P.get("groups") or {}
        empty = sha256_hex(canonical({}))[:16]
        v.G = {g for g in HARD if now_g.get(g, empty) != pg.get(g, empty)}
        v.D = self.name_diffs(P.get("inputs"), now_i, HARD)
        pc.change = frozenset((g, n, b) for g, n, a, b in v.D)
        unm = self.unmapped_for(v, P)
        if unm:
            pc.status, pc.rule = "due", "changed:unmapped"
            pc.reasons += unm[:20]
            return
        ks = set(pc.keys.values())
        unc = [r for r in v.unc if r.get("key") in ks]
        if unc:
            pc.reasons.append(f"pass-uncommitted: {unc[0].get('id')} passed at this key from an uncommitted copy "
                              "(counts once committed)")
        if not v.G:
            # the hard inputs are the PASS's, under another key (a cell name or spec change)
            pc.status, pc.rule = "due", "changed:key"
            pc.reasons.append("its key changed with no hard input changed")
            return
        if v.family in ("stic", "holt") and "guest" in v.G and self.fingerprint_change(v, h):
            pc.fp_carry = True
            v.fp = moved_of(d for d in v.D if d[0] == "guest")
            v.G = v.G - {"guest"}
            v.D = [d for d in v.D if d[0] != "guest"]
            if not v.G:
                self.stand(v, [], ["the guest's identity moved to its fingerprint: the same image"])
                return
        fn = {"stic": self.stic_rule, "holt": self.holt_rule, "gate": self.gate_rule, "guest": self.guest_rule,
              "img": self.img_rule}[v.family]
        fn(v)

    def fingerprint_change(self, v, h):
        """True when the guest group's only change against P is one of carry:fingerprint's two
        (G:generation gone and G:fingerprint added, the sidecar at P's generation; or
        G:fingerprint changed, P's value in the sidecar's "was")."""
        by = {}
        for g, n, a, b in v.D:
            if g != "guest":
                continue
            gname, _, what = n.rpartition(":")
            if what not in ("generation", "fingerprint"):
                return False
            by.setdefault(gname, {})[what] = (a, b)
        if not by:
            return False
        guests = (self.ctx.facts.get(h) or {}).get("guests") or {}
        for gname, d in by.items():
            rec = keys.fingerprint_of(guests.get(gname))
            fp = d.get("fingerprint")
            if rec is None or fp is None:
                return False
            if "generation" in d:
                if d["generation"] != ("gen:" + rec["generation"], None) or fp[0] is not None:
                    return False
            elif not fp[0] or not fp[0].startswith("fp:") or fp[0][3:] not in (rec.get(f"{v.family}_was") or ()):
                return False
        return True

    def predict_unbuilt(self, v):
        """Binaries not built yet (contract 1.6), binary by binary: one whose own source repos
        (carry.binary_repos) are at the fork heads in the last PASS's meta.bin is predicted
        unchanged (the PASS's value and #digest stand in); the others stay pending:."""
        if v.P is None:
            return
        heads = self.fork_heads()
        meta = (v.P.get("meta") or {}).get("bin")
        pbin = (v.P.get("inputs") or {}).get("bin") or {}
        for h in list(v.inp):
            names = sorted({n.split("#")[0] for n in v.inp[h].get("bin", {})})
            same = {n for n in names if bin_commits(meta, n)
                    and all(bin_commits(meta, n).get(r) == heads.get(r) for r in carry.binary_repos(n))}
            if not same:
                continue
            inputs = {g: dict(x) for g, x in v.inp[h].items()}
            inputs["bin"] = {n: (pbin.get(n, val) if n.split("#")[0] in same else val)
                             for n, val in inputs["bin"].items()}
            v.inp[h], v.grp[h] = inputs, keys.groups(inputs)
            v.pc.keys[h] = keys.key(v.cell, inputs)
            note = ("not built: assumed reused (its last PASS ran the fork heads' commits)" if same == set(names) else
                    f"not built: {', '.join(sorted(same))} assumed reused (the fork heads' commits)")
            if note not in v.pc.reasons:
                v.pc.reasons.append(note)

    # --- unmapped paths (R5 (a)) ---

    def named_paths(self):
        """The repo files a cell's spec names: one that changes is that key's business.  All but
        gate:selftest's: it runs the unit tests alone and has nearly every script in its key for
        them (gate/layers.json), so a new one that no other cell lists would pass for named."""
        if self._named is None:
            named = set()
            for fam in ("stic", "holt", "gate", "guest", "img"):
                sf = self.ctx.specs.get(fam)
                if sf is None:
                    continue
                cells = [f"{fam}:{n}" for n in sf.names()]
                if fam == "holt":
                    for var, gs in self.cls["holt"]["variants"].items():
                        cells += [f"holt:{g}+{var}" for g in gs]
                    cells += self.img_cells()
                for c in cells:
                    if c == "gate:selftest":
                        continue
                    try:
                        r = keys.resolve(c, self.ctx.src, {}, self.ctx.specs,
                                         {"set": "x", "rustic_set": "x", "gitrepos": self.gitrepos()})
                    except (KeyError, ValueError):
                        continue
                    for g in ("harness", "judge", "plumbing", "xguest", "host"):
                        for n in r.inputs.get(g, {}):
                            p = n.split("#", 1)[0] if g in ("judge", "harness") else n
                            p = p[len("pycode:"):] if p.startswith("pycode:") else p
                            p = p[len("only:"):] if p.startswith("only:") else p
                            if p.startswith("tree:"):     # one input, every file it matches named
                                named.update(keys.expand_glob(p[len("tree:"):], self.ctx.src.files()))
                                continue
                            if p.startswith("shared:"):
                                p = p[len("shared:"):]
                                p = "testvm/compare/cmp-run.sh" if p == "cmp-run.sh" else p
                            if "/" in p and not p.startswith(("host:", "git:")):
                                named.add(p)
            self._named = named
        return self._named

    def unmapped_for(self, v, P):
        commit = P.get("commit")
        if not commit or not re.fullmatch(r"[0-9a-f]{7,40}", commit or ""):
            return []
        k = (commit, canonical(P.get("dirty") or {}), v.family)
        if k not in self._unmapped:
            full = self.ctx.git.rev(commit)
            if not full:
                self._unmapped[k] = []
            else:
                watch = (self.policy.get("watch") or {}).get(v.family, [])
                ign = self.policy.get("unmapped_ignore", [])
                named = self.named_paths()

                def keep(p):
                    # filtered before any blob is read: only watched paths no spec names are hashed
                    return p not in named and globmatch(p, watch) and not globmatch(p, ign)
                changed = carry.changed_since(self.ctx.git, self.ctx.head, full, P.get("dirty") or {}, WATCH_ROOTS,
                                              keep=keep, wt=self.wt_names(WATCH_ROOTS))
                self._unmapped[k] = sorted(changed)
                for p in self._unmapped[k]:
                    if p not in self.plan.unmapped:
                        self.plan.unmapped.append(p)
        return self._unmapped[k]

    # --- family rules ---

    def judge_policy(self):
        return self.policy.get("judge_change", "due")

    def stic_rule(self, v):
        pc, G = v.pc, v.G
        if G == {"bin"}:
            proofs, why = self.archiver_carry(v)
            if proofs and self.stand(v, proofs, why):
                return
            pc.reasons += why[:2]
        if G == {"judge"} and self.judge_policy() == "soft-stale":
            pc.status = "soft-stale"
            pc.reasons.append("judge changed; re-judging waits for G2 (policy.judge_change soft-stale)")
            return
        pc.status, pc.rule = "due", "changed:" + "+".join(g for g in HARD if g in G)
        pc.reasons[:0] = self.fmt_diffs(v.D, v=v)

    def stand(self, v, vouchers, why):
        """V is carried: VOUCHERS (with the fingerprint's, a proof) stand for its changes; or due, when a class row under
        this one has fallen, or as a canary.  False, and V as it was, when one of its changed inputs has none, or one that
        names no cell."""
        pc = v.pc
        if {(g, n) for g, n, a, b in v.D} != {k for vo in vouchers for k in vo.moved} or any(vo.cells == {} for vo in vouchers):
            return False
        if self.fallen(v, v.P, "carried") or self.canary_due(v, v.P):
            return True
        pc.vouchers = list(vouchers) + self.fp_proof(v)
        pc.status, pc.rule, pc.via = "carried", max((vo.rule for vo in pc.vouchers), key=CARRIES.index), v.P.get("id")
        pc.reasons += why
        return True

    @staticmethod
    def fp_proof(v):
        return [evidence.Voucher("carry:fingerprint", v.fp)] if v.fp else []

    def archiver_carry(self, v):
        """(a proof per binary, reasons) for a bin-only change of an archiver cell; no proof: ([], why)."""
        meta = (v.P.get("meta") or {}).get("bin") or {}
        h = self.match_host(v, v.P)
        sf = (((self.ctx.facts.get(h) or {}).get("sets") or {}).get(self.set_name)) or {}
        names = sorted({n.split("#")[0] for g, n, a, b in v.D if g == "bin"})
        allbins = sorted({n.split("#")[0] for n in (v.P.get("inputs") or {}).get("bin", {})} | set(names))
        old_all, new_all = {}, {}
        for n in allbins:
            old_all.update(bin_commits(meta, n))
            new_all.update(dict(self.fork_heads()) if self.pending else bin_commits(sf, n))
        proofs, why = [], []
        for n in names:
            if n.endswith("bko-holt"):
                return [], [f"{n} changed"]
            old = bin_commits(meta, n)
            new = dict(self.fork_heads()) if self.pending else bin_commits(sf, n)
            rule, w = self.carry.binary(n, old, new, digest_text(meta, n), None if self.pending else digest_text(sf, n),
                                        old_all, new_all)
            if rule is None:
                return [], [w]
            proofs.append(evidence.Voucher(rule, moved_of(v.D, n)))
            why.append(w)
        return proofs, sorted(set(why)) or ["no binary changed"]

    def gate_rule(self, v):
        pc, G = v.pc, v.G
        if G == {"judge"} and self.judge_policy() == "soft-stale":
            pc.status = "soft-stale"
            pc.reasons.append("judge changed; re-judging waits for G2 (policy.judge_change soft-stale)")
            return
        pc.status, pc.rule = "due", "changed:" + "+".join(g for g in HARD if g in G)
        pc.reasons[:0] = self.fmt_diffs(v.D, v=v)

    def guest_rule(self, v):
        self.gate_rule(v)

    def img_rule(self, v):
        pc, G = v.pc, v.G
        if "bin" in G:
            pc.status, pc.rule = "due", "img:new"
            pc.reasons[:0] = self.fmt_diffs(v.D, v=v)
            return
        pc.status = "soft-stale"
        pc.reasons.append(f"changed ({'+'.join(g for g in HARD if g in G)}): ImgTest2 tests the images built since "
                          "their PASS")
        result = (((v.P or {}).get("extra") or {}).get("panel") or {}).get("result")
        if self.w.release and result != "pass" and (self.img_panel().get(v.name) or {}).get("guests"):
            pc.status, pc.rule = "due", "stale"     # the owed-panel path reads rows at the key, and this key has none
            pc.reasons.insert(0, f"release requires the panel, and its last PASS's panel is {result or 'not recorded'}")

    # --- GuestTest2's 7 days, the update round's --try ---

    def try_days(self):
        return float(((self.policy.get("guest") or {}).get("run") or {}).get("try_days", 7))

    def try_when(self, r):
        """When R's --try ran.  A class row only accepted that --try's log lines, later: it is dated
        by the row it classes, or the 7 days would restart with no look at the upstream repositories."""
        if r.get("kind") == "class" and r.get("via"):
            via = self.rows_by_id.get(r["via"])
            return row_t(via) if via is not None else ""
        return row_t(r)

    def last_try(self, v, passed=False):
        """The time of the newest --try: rows with valid: true and extra.try_ran (any row, committed
        or not: upstream repositories are in no key); PASSED: only a PASS, or the class row that
        made one.  None when there is none."""
        best = ""
        for r in v.allrows:
            if r.get("valid") is not True:
                continue
            ran = (r.get("extra") or {}).get("try_ran")
            if r.get("kind") == "class" and r.get("via"):
                via = self.rows_by_id.get(r["via"]) or {}
                ran = ran or (via.get("extra") or {}).get("try_ran")
            if ran and (not passed or pass_like(r)):
                best = max(best, self.try_when(r))
        return best or None

    def older_than_days(self, when):
        t = parse_utc(when) if when else None
        return t is None or self.ctx.now - t > self.try_days() * 86400

    def guest_try_pass(self, views):
        """guest:7day: a --try cell not due, whose last --try is older than try_days."""
        for v in views:
            if v.pc.status not in ("current", "soft-stale", "canary-verified", "awaiting-canaries", "to-class"):
                continue
            if not self.guest_entry(v.name).get("try"):
                continue
            when = self.last_try(v)
            if self.older_than_days(when):
                v.pc.status, v.pc.rule = "due", "guest:7day"
                v.pc.reasons.insert(0, "its last --try is older than " + f"{self.try_days():g} days"
                                    + (f" ({when[:10]})" if when else " (none on record)"))

    def guest_update_pass(self, views):
        """A bare GuestTest2 update: every guest needs a --try PASS within try_days, but one that
        sculpt-update updates (it boots the update before it merges, and Sculpt has no --try)."""
        if not (self.w.update and self.w.form == "bare"):
            return
        from . import guest as guestmod
        for v in views:
            if guestmod.mode_of(self.guest_entry(v.name), True) != "update":
                continue
            if v.pc.status == "due" and self.older_than_days(self.last_try(v, passed=True)):
                v.pc.status, v.pc.rule, v.pc.refused = "not-runnable", None, True
                v.pc.reasons = [f"no --try PASS within {self.try_days():g} days: run t2 GuestTest2 {v.name} first"]

    # --- ImgTest2's refusal ---

    def estimator(self):
        if self._estimator is None:
            rows = {c: sorted(rs, key=lambda r: (row_t(r), r.get("id", ""))) for c, rs in self.rows_by_cell.items()}
            self._estimator = estimates.Estimator(rows, estimates.load_tsv(estimates.default_tsv_path(self.ctx.checkout)),
                                                  estimates.readme_estimates(self.ctx.drive) if self.fam == "stic" else {})
        return self._estimator

    def bin_rows(self):
        """{(family, name, value): {cell: [row, newest first]}}: every valid, committed, decisive
        stic and holt row, by the binaries it names.  Never a +img cell's: a panel tests the image
        itself, it is no evidence for letting that image be tested, and its FAIL is the
        img:panel-owed rule's to answer.  A +rescue cell's row speaks for its bko-rescue alone,
        and no other cell's does: its bko-holt and rustic-bko are the other cells' to vouch for."""
        if self._binrows is None:
            out = {}
            for cell, rs in self.rows_by_cell.items():
                fam = cell.split(":", 1)[0]
                if fam not in ("stic", "holt") or cell.endswith("+img"):
                    continue
                for r in sorted(rs, key=lambda x: (row_t(x), x.get("id", "")), reverse=True):
                    if r.get("kind") in DECISIVE_KINDS and r.get("verdict") in DECISIVE_VERDICTS and self.valid(r)[1]:
                        for n, val in ((r.get("inputs") or {}).get("bin") or {}).items():
                            if "#" not in n and n.endswith("/bko-rescue") == cell.endswith("+rescue"):
                                out.setdefault((fam, n, val), {}).setdefault(cell, []).append(r)
            self._binrows = out
        return self._binrows

    def carried_chain_ok(self, r, names):
        """Whether carried PASS R stands on a run's PASS that counts by carry:version-only as far as the binaries NAMES go:
        each row on the way there that changed one of them says so of that one (extra.evidence; a row without it, by its
        rule, when no other binary changed with it)."""
        def bins(x):
            return {n: y for n, y in ((x.get("inputs") or {}).get("bin") or {}).items() if "#" not in n}
        seen = set()
        while r is not None and r.get("kind") == "carried" and r.get("id") not in seen:
            seen.add(r.get("id"))
            P = self.rows_by_id.get(r.get("via"))
            if P is None:
                return False
            was, now = bins(P), bins(r)
            changed = {n for n in set(was) | set(now) if was.get(n) != now.get(n)}
            said = {n: e.get("rule") for e in (r.get("extra") or {}).get("evidence") or () for n in e.get("inputs") or ()}
            for n in changed & names:
                if (said.get("bin:" + n) if said else r.get("rule") if len(changed) == 1 else None) != "carry:version-only":
                    return False
            r = P
        return r is not None and r.get("kind") == "run" and pass_like(r) and self.valid(r)[1]

    def holt_code_at(self, commit):
        """CODE of the holt tree at COMMIT, or None when it isn't in this repository."""
        if commit not in self._holt_codes:
            try:
                self._holt_codes[commit] = keys.holt_code(keys.GitSource(self.ctx.checkout, commit, scope=("holt",)))
            except (ValueError, OSError):
                self._holt_codes[commit] = None
        return self._holt_codes[commit]

    def binary_state(self, pairs, row_ok=None, beside=()):
        """(state, why, failing cells) of a binary from PAIRS [(family, name, value)]: none when
        no row, or when any cell's newest decisive row at that digest failed (every such cell is
        named, sorted, so that one run can answer them all); else real, carried or carried-other.
        ROW_OK(row): the rows that may speak for it (None: all).  BESIDE: the other binaries that
        ROW_OK asks for and that are judged with it, so that a carried PASS must answer for them too."""
        per = {}
        for fam, n, val in pairs:
            for cell, rs in (self.bin_rows().get((fam, n, val)) or {}).items():
                rs = [r for r in rs if row_ok is None or row_ok(r)]
                if rs:
                    per.setdefault(cell, []).extend(rs)
        best, failing, judged = None, [], {n for _, n, _ in pairs} | set(beside)
        for cell, rs in sorted(per.items()):
            rs.sort(key=lambda x: (row_t(x), x.get("id", "")), reverse=True)
            if rs[0].get("verdict") in ("FAIL", "FLAKY-FAIL"):
                failing.append((cell, rs[0]))
                continue
            atk = {}
            for r in rs:
                atk.setdefault(r.get("key"), r)
            for r in atk.values():
                if not pass_like(r):
                    continue
                st = "real" if r.get("kind") == "run" else \
                    "carried" if r.get("kind") == "carried" and self.carried_chain_ok(r, judged) else "carried-other"
                rank = ("carried-other", "carried", "real").index(st)
                if best is None or rank > best[0]:
                    best = (rank, st, r)
        if len(failing) == 1:
            cell, r = failing[0]
            return "none", f"{cell}'s newest row at that digest is {r.get('verdict')} ({r.get('id')})", [cell]
        if failing:
            return "none", f"the newest row at that digest failed in {len(failing)} cells: " + \
                ", ".join(f"{c} {r.get('verdict')} ({r.get('id')})" for c, r in failing), [c for c, _ in failing]
        if best is None:
            return "none", "no PASS at its digest", []
        return best[1], best[2].get("id"), []

    @staticmethod
    def cell_command(cell):
        """The word that runs a stic or holt CELL by name."""
        return Planner.cells_command([cell])

    @staticmethod
    def cells_command(cells):
        """The words that run stic and holt CELLS by name: one per family, holt's first."""
        holt = [c.split(":", 1)[1] for c in cells if c.split(":", 1)[0] != "stic"]
        stic = [c.split(":", 1)[1] for c in cells if c.split(":", 1)[0] == "stic"]
        words = ([f"t2 HoltTest2 {' '.join(holt)}"] if holt else []) + ([f"t2 SticTest2 ROUND {' '.join(stic)}"] if stic else [])
        return " and ".join(words)

    def canary_cell(self, plat, name):
        """The platform's cheapest cell (by the Estimator) that uses binary NAME."""
        est = self.estimator()
        if name == "bko-holt":
            sf = self.ctx.specs.get("holt")
            cells = []
            for g in (sf.names() if sf is not None else ()):
                try:
                    if (sf.entry(g).get("plat") or "linux") == plat:
                        cells.append(f"holt:{g}")
                except KeyError:
                    continue
        elif name == "bko-rescue":
            cells = [f"holt:{g}+rescue" for g in self.cls["holt"]["variants"].get("rescue", ()) if self.spec_plat(g) == plat]
        else:
            osn = "omnios" if plat == "illumos" else plat
            try:
                cells = [f"stic:{g}" for g in self.ctx.drive.all_guests() if getattr(self.stic_spec(g), "os", None) == osn]
            except PlanError:
                cells = []
        if not cells:
            return None, None
        c = min(cells, key=lambda c: (est.cell(c)["gm"], c))
        return c, self.cell_command(c)

    def tree_holt_code(self):
        """CODE of this checkout's holt tree: the bko-holt a HoltTest2 run here builds and tests."""
        if self._tree_holt_code is None:
            self._tree_holt_code = keys.holt_code(self.ctx.src)
        return self._tree_holt_code

    def holt_commit_of(self, plat, code):
        """A commit of this repository whose holt code is CODE (HEAD's first, then those of the
        PLAT/bko-holt rows at it, newest first), as stick/img-refresh-holt.sh takes it; or None."""
        rs = sorted((r for rs in (self.bin_rows().get(("holt", f"{plat}/bko-holt", "code:" + code)) or {}).values() for r in rs),
                    key=lambda x: (row_t(x), x.get("id", "")), reverse=True)
        for c in dict.fromkeys(c for c in [self.ctx.head] + [r.get("commit") for r in rs] if isinstance(c, str) and c):
            full = c if c == self.ctx.head else self.ctx.git.rev(c)
            if full and self.holt_code_at(full) == code:
                return full
        return None

    def holt_other_pass(self, plat, tries=6):
        """(commit, code) of the newest other holt code whose PLAT/bko-holt has a real PASS and a
        commit here, or None: the rebuild that needs no HoltTest2 run, with another bko-holt."""
        here, name = self.tree_holt_code(), f"{plat}/bko-holt"
        newest = {}
        for (fam, n, val), cells in self.bin_rows().items():
            if fam == "holt" and n == name and val.startswith("code:") and val[5:] != here:
                newest[val[5:]] = max(row_t(r) for rs in cells.values() for r in rs)
        for code in sorted(newest, key=newest.get, reverse=True)[:tries]:
            if self.binary_state([("holt", name, "code:" + code)])[0] == "real":
                commit = self.holt_commit_of(plat, code)
                if commit:
                    return commit, code
        return None

    def holt_rebuild(self, plat, code, out):
        """OUT's why and command for an image whose bko-holt is holt CODE, with no HoltTest2 PASS,
        and not this checkout's code: no HoltTest2 run here can test it (HoltTest2 builds the
        checkout's), so only a rebuild can, with the checkout's bko-holt once that has a PASS."""
        here = self.tree_holt_code()
        refresh = "stick/img-refresh-holt.sh {} " + here + " " + plat + " and stick/img-lanes.sh " + plat + " to rebuild the image"
        why = f"the image's bko-holt is holt code {code[:12]}, not this checkout's {here[:12]}, and HoltTest2 tests only the checkout's"
        st, w, failing = self.binary_state([("holt", f"{plat}/bko-holt", "code:" + here)])
        commit = self.holt_commit_of(plat, here)
        if st == "real" and commit:
            out["why"] = f"{why}, which has a PASS"
            out["canary"], out["command"] = None, refresh.format(commit)
            return out
        if st == "real":    # (it passed, but no commit has it: holt/ is uncommitted here)
            out["why"] = f"{why}, which passed but is no commit's: commit holt/, then rebuild the image with it"
            out["canary"], out["command"] = None, None
            return out
        cell, cmd = (failing[0], self.cells_command(failing)) if failing else self.canary_cell(plat, "bko-holt")
        out["why"] = f"{why}; at the checkout's code {w}" if failing else \
            f"{why}, which has " + ("no PASS" if st == "none" else "only a carried PASS")
        other = self.holt_other_pass(plat)
        if other is not None:
            out["why"] += f"; or rebuild with the holt code {other[1][:12]} ({other[0][:12]}), which passed"
        out["canary"] = cell
        out["command"] = (f"{cmd}, then " if cmd else "") + refresh.format(commit or "COMMIT")
        return out

    def holt_kinds(self):
        """holtbuild.kinds' {PLAT: KIND}: the platforms that ship their cross build now."""
        if getattr(self, "_holt_kinds", None) is None:
            from . import holtbuild
            self._holt_kinds = holtbuild.kinds(self.ctx.src)[0]
        return self._holt_kinds

    def judge_rescue(self, plat, hexd, im, out):
        """judge_binary's OUT for an image's bko-rescue, by the rows of its platform's +rescue cell at
        its digest.  The image's own pair goes first, its bko-rescue with its own bko-holt: their newest
        run lets the image by or refuses it, whatever another bko-holt did since.  With no run of the
        two, a newest run that failed (the cell takes the checkout's bko-holt) refuses it, and so does
        having no PASS of the two, for an image built since one is asked for (classes.json
        holt.rescue.images_from; a file name with no day in it: since).  What is let by with less than
        its own PASS has out["gap"], which the plan, the image's row and the report say: an older image,
        or a platform's with no +rescue cell, with no row at its digest ("untested") or with another
        bko-holt's PASS alone; and one whose own two passed before another bko-holt's run failed."""
        pairs, holt, ok = [("holt", f"{plat}/bko-rescue", "sha256:" + hexd)], f"{plat}/bko-holt", ("real", "carried")
        hhex = (im.get("bins") or {}).get("bko-holt")
        code = self.holt_code_at(im["holt_commit"]) if im.get("holt_commit") else None
        own_st, own_why, own_bad = self.binary_state(
            pairs, lambda r: r["inputs"]["bin"].get(holt) in (f"code:{code}", f"sha256:{hhex}") and ran_build(r, plat, hhex), (holt,))
        st, why, bad = self.binary_state(pairs)
        if own_st in ok:
            out["state"], out["why"] = own_st, None if own_st == "real" else own_why
            if bad:
                out["gap"], out["why"] = "failed since with another bko-holt than its image's", why
            return out
        cell = (own_bad or bad or [self.canary_cell(plat, "bko-rescue")[0]])[0]
        since, day = str((self.cls["holt"].get("rescue") or {}).get("images_from") or ""), image_day(im)
        asked = bool(cell) and not (day and day < since)
        if own_bad:
            out["why"] = own_why + ", with the image's own bko-holt"
        elif own_st == "carried-other" and asked:       # (else as an older image without that row)
            out["state"], out["why"] = own_st, own_why
        elif bad or st == "carried-other":
            out["state"], out["why"] = st, why
        elif st in ok:
            out["why"] = f"its PASS, {why}, is with another"
            if asked:
                out["lacks"] = "no PASS with its image's own bko-holt"
            else:
                out["state"], out["gap"] = st, "not tested with its image's own bko-holt"
        else:
            out["why"] = f"no {cell} PASS at it" if cell else f"{plat} has no +rescue cell (classes.json holt.variants)"
            if not asked:
                out["state"], out["gap"] = "untested", RESCUE_GAP
                out["why"] += f", and the image was built {day}, before one was asked for ({since})" if cell else ""
        if cell is None:
            return out
        # How to test it: the cell drives rescue-bin's bko-rescue with the checkout's bko-holt, where a round would
        # ship the two; a run by hand, the pinned image's own two (with this checkout's launcher: rescue_moved),
        # which can't answer their own FAIL.  A rebuild takes what rescue-bin and holt-bin have: the same again, or
        # two that nothing has tested, until they are refreshed and the cell has passed with them.
        out["canary"], here = cell, self.tree_holt_code()
        up = [h for h in self.ctx.hosts if h in self.ctx.facts]
        runs = [h for h in up if self.rescue_bin_of(h, plat) and not self.rescue_unfit(h, plat)
                and not (self.rescue_behind(h, plat) and self.rescue_spent(cell, h, plat))]
        have = [h for h in runs if self.rescue_bin_of(h, plat) == hexd]
        if have and (code == here or not (asked or own_bad or st in ok)):
            out["command"] = self.cell_command(cell) + (f" --hosts {','.join(have)}" if len(have) < len(up) else "")
            return out
        lanes, at = f"stick/img-lanes.sh {plat}", self.ctx.head if self.holt_from() else "COMMIT"
        rc, ways = im.get("rescue_commit"), []
        if not own_bad and not (self._rescue_behind(rc) and self.rescue_moved(cell, plat, hexd, rc)):
            ways.append(f"HT_VARIANT=rescue ht1.sh {cell[5:].split('+')[0]} by hand, on the pinned image's own"
                        " (testvm/holttest1d/README.md)")
        passed = runs and all(self.binary_state([("holt", f"{plat}/bko-rescue", f"sha256:{self.rescue_bin_of(h, plat)}")],
                                                lambda r: r["inputs"]["bin"].get(holt) == f"code:{here}", (holt,))[0] in ok for h in runs)
        ways.append(("" if passed else self.cell_command(cell)
                     + ("" if runs else f" once rescue-bin is refreshed ({rescue_refresh(at, ' ' + plat)})") + ", then ")
                    + (f"stick/img-refresh-holt.sh {at} {here} {plat} and " if code != here else "")
                    + f"{lanes} to rebuild the image")
        out["command"] = ", or ".join(ways)
        return out

    def judge_binary(self, plat, name, hexd, im):
        """{state, digest, why, canary, command} of one of an image's binaries (contract 1.7's four
        steps).  canary is the first cell the command runs (the one bko.py's carried canaries take)."""
        out = {"state": "none", "digest": hexd, "why": None, "canary": None}
        if name == "bko-rescue":
            return self.judge_rescue(plat, hexd, im, out)
        val = "sha256:" + hexd
        pairs, failing, code = None, [], None
        if name == "bko-holt":
            commit = im.get("holt_commit")
            code = self.holt_code_at(commit) if commit else None
            if not commit:
                out["why"] = "no bko-holt.commit beside the image: rebuild it (stick/img-refresh-holt.sh, stick/img-lanes.sh)"
            elif code is None:
                out["why"] = f"bko-holt.commit {commit[:12]} isn't in this repository: rebuild the image from a commit that is"
            else:
                pairs = [("holt", f"{plat}/bko-holt", "code:" + code), ("holt", f"{plat}/bko-holt", val)]
        else:
            osn = "omnios" if plat == "illumos" else plat
            pairs = [("stic", f"{osn}/{name}", val), ("holt", f"{plat}/{name}", val)]
        row_ok = None
        if name == "bko-holt":
            # (img-speed.md I12: a code: row speaks for the binary it tested, by the sha256 it
            # records, so that a VM build's PASS never vouches for a cross build of the same
            # CODE, or the other way round; a row that records none speaks for the CODE, as before)
            # (and a row that tested a cross build speaks for none while the platform ships its
            # VM build, D11: its VM reference failed, so its cross build waits for one to pass)
            vm_only = plat not in self.holt_kinds()

            def row_ok(r, plat=plat, hexd=hexd, vm_only=vm_only):
                if vm_only and ((r.get("inputs") or {}).get("bin") or {}).get(f"{plat}/bko-holt-build"):
                    return False
                return ran_build(r, plat, hexd)
        if pairs is not None:
            out["state"], w, failing = self.binary_state(pairs, row_ok)
            if out["state"] != "real":
                out["why"] = w
        if pairs is None or out["state"] not in ("none", "carried-other"):
            return out      # (with no commit to go on no test can give it a PASS: only the rebuild can)
        if code is not None and out["state"] == "none" and code != self.tree_holt_code():
            return self.holt_rebuild(plat, code, out)
        out["canary"], out["command"] = (failing[0], self.cells_command(failing)) if failing else self.canary_cell(plat, name)
        return out

    def listed_bins(self, plat):
        """The binaries img/spec.json says PLAT's image holds (restic-bko isn't on Haiku), and
        bko-rescue, which every image does (its spec doesn't list it: the image's sha256 covers it)."""
        sf = self.ctx.specs.get("img")
        try:
            bins = sf.entry(plat).get("bins") or () if sf is not None else ()
        except KeyError:
            return ()
        return [b.split("/", 1)[1] for b in bins if b.endswith(("/restic-bko", "/rustic-bko", "/bko-holt"))] + ["bko-rescue"]

    def bin_changed(self, v):
        """True when img:P has no PASS, or its bin group differs from the PASS's on any host."""
        if v.P is None:
            return True
        then = (v.P.get("groups") or {}).get("bin")
        return any(g.get("bin") != then for g in v.grp.values())

    def rescue_gap_notes(self, v):
        """The plan's note of an image, due or current, that has a gap of judge_rescue's: never a silent pass."""
        gaps = {}
        for h in v.hosts:
            im = ((self.ctx.facts.get(h) or {}).get("images") or {}).get(v.name) or {}
            hexd = (im.get("bins") or {}).get("bko-rescue")
            res = self.judge_binary(v.name, "bko-rescue", hexd, im) if hexd else {}
            if res.get("gap"):
                gaps.setdefault((f"bko-rescue {res['gap']}: {v.cell}'s {hexd[:12]}", f" ({res['why']})" + (
                    f"; run {res['command']}" if res.get("command") else "")), []).append(h)
        for (what, why), hs in gaps.items():
            n = what + (f" on {', '.join(hs)}" if len(hs) < len(v.hosts) else "") + why
            if n not in self.notes:
                self.notes.append(n)

    def img_refuse_pass(self, views):
        """Per img:P that would run: every binary needs a PASS at its digest (contract 1.7)."""
        for v in views:
            self.rescue_gap_notes(v)
            if v.pc.status != "due":
                continue
            bins, bad, on = {}, [], {}
            for h in v.hosts:
                im = ((self.ctx.facts.get(h) or {}).get("images") or {}).get(v.name) or {}
                for name, hexd in sorted((im.get("bins") or {}).items()):
                    # (bko-rescue's verdict is by its image's bko-holt and day too, and the hosts' images can differ)
                    k = (name, hexd) + ((im["bins"].get("bko-holt") or "", im.get("holt_commit") or "", image_day(im) or "")
                                        if name == "bko-rescue" else ())
                    on.setdefault(k, []).append(h)
                    if k in bins:
                        continue
                    res = bins[k] = self.judge_binary(v.name, name, hexd, im)
                    if res["state"] in ("none", "carried-other"):
                        bad.append((k, res))
                for name in self.listed_bins(v.name):   # one bko-bin.sha256 doesn't list can't be vouched for
                    if name not in (im.get("bins") or {}) and (name, "") not in bins:
                        res = bins[(name, "")] = {"state": "none", "digest": "", "canary": None,
                                                  "why": f"not in images/{v.name}/bko-bin.sha256: rebuild the image"}
                        bad.append(((name, ""), res))
            v.pc.binaries = {k[0]: r for k, r in sorted(bins.items(), key=lambda x: x[0])}
            mine = [k for k in on if k[0] == "bko-rescue"]
            if len(mine) > 1:       # (the worst, and each host's: img.py's binaries_of)
                worst = min((bins[k] for k in mine), key=lambda r: 0 if r["state"] in ("none", "carried-other") else 1 if r.get("gap") else 2)
                v.pc.binaries["bko-rescue"] = dict(worst, hosts={h: bins[k] for k in mine for h in on[k]})
            if not bad:
                continue
            why = []
            for k, res in bad:
                what = "only a carried PASS, not by version bumps alone" if res["state"] == "carried-other" else \
                    res.get("lacks") or "no PASS at its digest"
                where = f" on {', '.join(on[k])}" if len(mine) > 1 and k in mine else ""
                t = f"{v.name}/{k[0]} {res['digest'][:12]}".rstrip() + f"{where}: {what}" + (f" ({res['why']})" if res.get("why") and res["why"] != what else "")
                if res.get("command"):
                    t += f"; run {res['command']}"
                why.append(t)
            # contract 1.7's exit: bin group changed since its PASS, or none; and what a word named. An
            # owed panel's image can't be let off either ("a failed or owed panel exits nonzero")
            v.pc.refused = v.cell in self.fresh or self.w.release or v.pc.rule == "img:panel-owed" or self.bin_changed(v)
            v.pc.status, v.pc.rule = "not-runnable", None
            v.pc.reasons = why

    # --- notes over the guests' sidecars ---

    def fingerprint_rules(self):
        """sha256 of the two files' sha256 hex, fingerprint.py's first (as fingerprint.py writes it)."""
        a, b = self.ctx.src.sha256("testvm/update/fingerprint.py"), self.ctx.src.sha256("testvm/holttest1d/judge.py")
        return sha256_hex((a or "") + (b or "")) if a and b else None

    def guest_notes(self, views):
        """disk differs from its merge record; fingerprint rules changed."""
        differ, rules_old = [], False
        now = self.fingerprint_rules()
        for name in sorted({v.name for v in views}):
            for h in self.ctx.hosts:
                g = ((self.ctx.facts.get(h) or {}).get("guests") or {}).get(name) or {}
                st = g.get("stat") or {}
                if st and g.get("generation") and st.get("generation") == g.get("generation") and name not in differ:
                    rec = st.get("disks") or {}
                    for d in g.get("disks") or ():
                        want = rec.get(os.path.basename(d.get("path") or ""))
                        if want is None:        # (a disk the record never saw differs, as guest.py has it)
                            differ.append(name)
                            break
                        if d.get("mtime_ns") is None:
                            continue
                        if (d.get("size"), d.get("mtime_ns"), d.get("inode")) != \
                                (want.get("size"), want.get("mtime_ns"), want.get("inode")):
                            differ.append(name)
                            break
                rec = keys.fingerprint_of(g)
                if now and rec and rec.get("rules") and rec["rules"] != now:
                    rules_old = True
        if differ:
            self.notes.append("disk differs from its merge record: " + ", ".join(differ))
        if rules_old:
            self.notes.append("fingerprint rules changed: run t2 guest-fingerprints --reproject")

    # --- holt ---

    def holt_plat(self, name):
        p = name.split("/", 1)[0] if "/" in name else "linux"
        return "illumos" if p == "omnios" else p

    def holt_rule(self, v):
        pc, G, D, P = v.pc, v.G, v.D, v.P
        if v.variant == "img":
            pc.status, pc.rule = "due", "img:panel"
            pc.reasons[:0] = self.fmt_diffs(D, v=v)
            return
        sel, carried, soft = [], [], []
        bins = sorted({n.split("#")[0] for g, n, a, b in D if g == "bin"})
        hb = [n for n in bins if n.endswith("bko-holt")]
        rb = [n for n in bins if n.endswith("rustic-bko")]
        ob = [n for n in bins if n not in hb and n not in rb]
        hpanel = self.cls["holt"].get("rustic_panel", {})
        if hb:
            st, rule, why = self.holt_code_rule(v)
            if st == "due":
                sel.append((rule, why))
            elif st == "carry":
                moved = {k: x for n in hb for k, x in moved_of(D, n).items()}
                # (that the golden plans of the cells it doesn't name are unchanged, only gate:holt's PASS at this tree says)
                carried.append((evidence.Voucher(rule, moved, {"gate:holt": self.gate_holt_keys()}, {}, at_key=True)
                                if rule == "carry:plan-diff" else evidence.Voucher(rule, moved), why))
            else:
                soft.append(why)
        for n in rb:
            p = self.holt_plat(n)
            if not hpanel.get(p):
                sel.append(("holt:rustic", f"rustic-bko changed ({n}), and {p} has no rustic panel (classes.json)"))
            elif v.variant is None and v.name in hpanel[p]:
                sel.append(("holt:rustic", f"rustic-bko changed ({n}): {v.name} is in the {p} rustic panel"))
            else:   # (beside a change of bko-holt too: what carries that one says nothing of this one)
                carried.append((evidence.Voucher("carry:rustic-panel", moved_of(D, n), {
                    f"holt:{g}": self.all_keys(self.view(f"holt:{g}")) for g in hpanel[p]}),
                    f"rustic-bko changed ({n}); the {p} rustic panel covers it"))
        if ob:
            sel.append(("changed:bin", "binaries changed: " + ", ".join(ob)))
        if "guest" in G:
            sel.append(("holt:guest-update", "; ".join(self.fmt_diffs([d for d in D if d[0] == "guest"], 3))))
        if "harness" in G:
            sel.append(("holt:harness", "; ".join(self.fmt_diffs([d for d in D if d[0] == "harness"], 3))))
        if "judge" in G:
            if self.judge_policy() == "soft-stale":
                soft.append("judge changed; re-judging waits for G2")
            else:
                sel.append(("holt:judge", "judge changed; re-judging waits for G2: " +
                            "; ".join(self.fmt_diffs([d for d in D if d[0] == "judge"], 2))))
        for g in ("xguest", "host"):
            if g in G:
                sel.append((f"changed:{g}", "; ".join(self.fmt_diffs([d for d in D if d[0] == g], 2))))
        if "rescuer" in G:
            v.rescuer_names = [n for g, n, a, b in D if g == "rescuer"]
        if sel:
            pc.status, pc.rule = "due", sel[0][0]
            pc.reasons += [w for _, w in sel if w]
            return
        if "rescuer" in G:
            pc.status = "rescuer?"          # decided by the rescuer panel, after the pass
            pc.reasons += [w for _, w in carried] + soft
            return
        if G == {"bin"} and carried and not soft and self.stand(v, [vo for vo, _ in carried], [w for _, w in carried]):
            return
        pc.status = "soft-stale"
        pc.reasons.append(f"changed ({'+'.join(g for g in HARD if g in G)}); no rule selects it")
        pc.reasons += soft[:2]

    def holt_code_rule(self, v):
        """bko-holt's code changed: nothing its program is made from or its version alone (carried),
        plan-visible (R15) or all 119 (holt:code)."""
        P = v.P
        # R14: rows of a build that isn't CODE's (HoltTest1 runs, --holt-bin sets) count only
        # where equal, whatever the tree's diff says; so does any row when the set is a --holt-bin one.
        if self.opts.get("holt_sha256"):
            return self.holt_all(v, "--holt-bin: a ready set counts only where its binaries are equal (R14)")
        pbin = (P.get("inputs") or {}).get("bin") or {}
        if any(n.endswith("bko-holt") and not str(x).startswith("code:") for n, x in pbin.items()):
            return self.holt_unknown(v, "its last PASS used a bko-holt that isn't a CODE build (R14)")
        old = (P.get("meta") or {}).get("holt", {}).get("commit") or P.get("commit")
        full = self.ctx.git.rev(old) if old else None
        if not full:
            return self.holt_unknown(v, f"holt code diff unknown (no commit {old or '?'} here)")
        dirty = P.get("dirty") if (P.get("meta") or {}).get("holt", {}).get("commit") in (None, P.get("commit")) else {}
        ch = self.changed_paths(full, dirty or {}, ("holt",))
        paths = carry.holt_code_paths(ch)
        if not paths:
            return self.holt_unknown(v, "holt's code digest changed, but no code path differs from its last PASS's tree")
        same, whole = self.unshipped(full, dirty or {}, ch)
        paths = [p for p in paths if p not in same]
        ok, bad = carry.version_only_files(
            paths, lambda p: carry.old_content(self.ctx.git, self.ctx.head, full, dirty or {}, p),
            self.ctx.git.worktree)
        if ok and same:
            return "carry", "carry:same-code", ("holt: comments and test code only" + (", and version lines" if paths else "") +
                                                f" ({', '.join(sorted(same)[:4])}{' ...' if len(same) > 4 else ''})")
        if ok:
            return "carry", "carry:version-only", f"holt version lines only ({', '.join(paths)})"
        if v.variant == "rescue":   # (place_rescue: a round may ship these two, and ImgTest2 wants their own PASS)
            return "due", "holt:pair", (f"holt code changed: {', '.join(paths[:4])}{' ...' if len(paths) > 4 else ''}; "
                                        "no PASS of these two together")
        visible = self.cls["holt"].get("plan_visible", [])
        # a release bump beside a fix (Cargo.toml's and Cargo.lock's version lines) is
        # version-only on its own: only the other paths decide plan-visible
        vis_paths = [b[:-len(" added")] if b.endswith(" added") else b[:-len(" deleted")] if b.endswith(" deleted")
                     else b for b in bad]
        proto = [p for p in vis_paths if p in self.protocol(v.variant)]     # (else as +bigger and +oneshot)
        if proto:
            return "due", "holt:protocol", f"{PROTOCOL[v.variant]} changed: {', '.join(proto)}"
        golden, known = self.golden_changes(full, dirty or {})
        mine = golden.get(v.name if v.variant is None else f"{v.name}+{v.variant}")
        base = golden.get(v.name)
        vst = set(self.cls["holt"].get("variant_stages", ()))
        # (a +reformat-TYPE cell is judged as its guest's plain one: load's reformat and the boot
        # stage's rewriting are code no plan shows, classes.json holt.variants_why)
        plain = v.variant is None or words.is_reformat(v.variant)
        if vis_paths and all(p in visible for p in vis_paths):
            if not known:
                return self.holt_all(v, "plan diff not known: the fast holt gate runs first")
            if v.variant is None:
                if mine is not None:
                    return "due", "holt:plan-diff", f"golden plan changed ({', '.join(mine) or 'stages unknown'})"
            else:
                if v.variant == "degraded":
                    return "due", "holt:variants", "plan-visible change; its degraded source dump isn't in the corpus"
                if mine is not None:
                    return "due", "holt:plan-diff", f"golden plan {v.name}+{v.variant} changed ({', '.join(mine)})"
                if base is not None and plain and not self.has_golden(v):   # (no plan+reformat-TYPE.txt of its own)
                    return "due", "holt:variants", f"{v.name}'s golden plan changed ({', '.join(base) or 'stages unknown'})"
                if base is not None and (not base or set(base) & vst):
                    return "due", "holt:variants", (f"{v.name}'s golden plan changed in "
                                                    f"{', '.join(sorted(set(base) & vst)) or 'stages unknown'}")
            return "carry", "carry:plan-diff", "plan-visible change; its golden plans are unchanged"
        why = "holt code changed: " + ", ".join(paths[:4]) + (" ..." if len(paths) > 4 else "") + \
            (f" (comments and tests count too: {whole})" if whole else "")
        if plain:
            r = self.holt_all(v, why)
            if mine is not None:
                r = (r[0], r[1], r[2] + f"; holt:plan-diff ({', '.join(mine) or 'stages unknown'})")
                v.plan_stages = mine
            return r
        if mine is not None:
            return "due", "holt:plan-diff", f"golden plan {v.name}+{v.variant} changed ({', '.join(mine)})"
        if base is not None and (not base or set(base) & vst):
            return "due", "holt:variants", f"{v.name}'s golden plan changed in {', '.join(sorted(set(base) & vst)) or 'stages unknown'}"
        return "none", None, why + "; the variant's plans are unchanged"

    def first_wave(self, views):
        """What a run starts first when many cells are due by holt:code (holt.first_wave's cells or
        more; else {}): {cell: why a FAIL of it stops the others, or None: it only goes first}, the
        due holt.canaries and the due cells that failed last (one that never passed, too).  Those stop
        nothing where one more FAIL says nothing of the change: at a key they failed at (so the same
        word again runs the rest), after a rerun that passed, once more than its fails runs have
        FAILed since their last PASS, or a +rescue cell's, which may be bko-rescue's own."""
        wave = self.cls["holt"].get("first_wave")
        due = [v for v in views if v.pc.status == "due"]
        code = {v.cell for v in due if v.pc.rule == "holt:code"}
        if not wave or len(code) < wave["cells"]:
            return {}
        first = {c: "a canary" for c in self.canaries("holt") if c in code}
        for v in due:
            fails = []      # (its own runs' since the last that passed, newest first)
            for r in v.rows:
                if r.get("kind") == "run" and pass_like(r):
                    break
                if self.own_fail(v, r):
                    fails.append(r)
            if fails:
                news = v.variant != "rescue" and fails[0].get("verdict") == "FAIL" \
                    and fails[0].get("key") not in v.pc.keys.values() and len({r.get("run") for r in fails}) <= wave["fails"]
                first[v.cell] = f"it failed last, too: {fails[0].get('id')}" if news else None
        stops, only = ([c[5:] for c in sorted(first) if bool(first[c]) == x] for x in (True, False))
        says = [f"{', '.join(stops)} start first, and a FAIL of one stops the rest"] if stops else []
        says += [f"{', '.join(only)} failed before: first too, but they stop nothing"] if only else []
        if says:
            self.notes.append(f"first wave ({len(code)} cells are due by holt:code): " + "; ".join(says))
        return first

    def unshipped(self, commit, dirty, ch):
        """({path: why} of CH, what differs under holt/ since a row's tree (COMMIT, DIRTY), that changes
        nothing of bko-holt's program, why nothing can be left out or None): rustcode.py.  None is
        named beside a change of the program outside plan_visible: every plain cell is due then (but
        a +json one's rule asks about its protocol files)."""
        k = (commit, canonical(dirty))
        if k not in self._unshipped:
            if self._crate is None:
                self._crate = rustcode.Crate(self.ctx.src.files(), self.ctx.src.read)
            new, paths = self._crate, carry.holt_code_paths(ch)
            old = rustcode.Crate((new.files - set(ch)) | {p for p, (was, _) in ch.items() if was}, lambda p: (
                carry.old_content(self.ctx.git, self.ctx.head, commit, dirty, p) if p in ch else new.bytes(p)))
            visible = self.cls["holt"].get("plan_visible", [])
            asked = set(paths) & {p for x in PROTOCOL for p in self.protocol(x)}
            enough = [] if asked else [p for p in paths if p not in visible]
            self._unshipped[k] = rustcode.unshipped(old, new, paths, enough), new.whole
        return self._unshipped[k]

    def protocol(self, variant):
        """The bko-holt files that make a VARIANT cell due by themselves: classes.json's
        holt.json.protocol, what no golden plan shows; else none."""
        return (self.cls["holt"].get(variant) or {}).get("protocol", ()) if variant in PROTOCOL else ()

    def has_golden(self, v):
        """Whether the corpus keeps v's own golden plan, GUEST/plan+VARIANT.txt (golden_plans.rs)."""
        return os.path.isfile(os.path.join(self.ctx.checkout, "holt", "tests", "corpus", v.name, f"plan+{v.variant}.txt"))

    def holt_all(self, v, why):
        if v.variant is None or words.is_reformat(v.variant):   # (+reformat-TYPE: as its guest's plain cell)
            return "due", "holt:code", why
        return "none", None, why + " (a variant runs on its plan diff)"

    def holt_unknown(self, v, why):
        """holt_all for a change that can't be read: a +rescue or +json cell runs then, too."""
        if v.variant == "rescue":
            return "due", "holt:pair", f"{why}; no PASS of these two together"
        if v.variant in PROTOCOL:
            return "due", "holt:protocol", f"{why}: whether {PROTOCOL[v.variant]} changed isn't known"
        return self.holt_all(v, why)

    def golden_changes(self, old_commit, old_dirty):
        """{GUEST or GUEST+bigger: [stage...]} whose golden plan changed, from (a) the corpus's
        plan.txt files since OLD_COMMIT and (b) the newest gate:holt row's plan_diff at the
        current holt tree key; and whether the diff is known at all."""
        k = (old_commit, canonical(old_dirty))
        if k in self._golden:
            return self._golden[k]
        out = {}
        ch = self.changed_paths(old_commit, old_dirty, ("holt/tests/corpus",))
        blessed = False
        for p in ch:
            m = re.match(r"holt/tests/corpus/([^/]+)/plan(\+bigger|\+reformat-[a-z0-9]+)?\.txt\Z", p)
            if not m:
                continue
            blessed = True
            name = m.group(1) + (m.group(2) or "")
            oldt = carry.old_content(self.ctx.git, self.ctx.head, old_commit, old_dirty, p)
            newt = self.ctx.git.worktree(p)
            out[name] = self.stages(oldt, newt)
        row = self.gate_holt_row()
        if row is not None:
            pdf = (row.get("extra") or {}).get("plan_diff") or {}
            differ = pdf.get("differ") if isinstance(pdf.get("differ"), dict) else \
                {g: x for g, x in pdf.items() if g not in ("v", "corpus", "invariants", "invariants_skipped")}
            for g, x in (differ or {}).items():
                st = list((x or {}).get("stages") or []) if isinstance(x, dict) else []
                out[g] = sorted(set(out.get(g, [])) | set(st))
        r = (out, blessed or row is not None)
        self._golden[k] = r
        return r

    def stages(self, old, new):
        if self.plandiff is None or old is None or new is None:
            return []
        try:
            return list(self.plandiff.stages(old.decode("utf-8", "replace"), new.decode("utf-8", "replace")))
        except Exception:   # noqa: BLE001 - unknown stages: every variant runs
            return []

    def gate_holt_row(self):
        if self._gate_holt is None:
            self._gate_holt = False
            gv = View("gate:holt", "gate")
            saved = (self.opts, self.fam)
            try:
                self.opts = {"set": "bko-bin"}
                self.place(gv)
                gk = {}
                for h in gv.hosts:
                    res = self.resolve(gv, h, {"set": "bko-bin"})
                    if res is not None:
                        gk[h] = res.key
                ks = set(gk.values())
            finally:
                self.opts, self.fam = saved
            rows = sorted((r for r in self.rows_by_cell.get("gate:holt", ()) if r.get("key") in ks and self.valid(r)[0]),
                          key=lambda r: (row_t(r), r.get("id", "")), reverse=True)
            self._gate_holt = next((r for r in rows if (r.get("extra") or {}).get("plan_diff") is not None), False)
            self._gate_holt_keys = gk
        return self._gate_holt or None

    def gate_holt_keys(self):
        self.gate_holt_row()
        return self._gate_holt_keys

    def holt_rescuer_pass(self, views):
        panels = self.cls["holt"].get("rescuer_panel", {})
        cand = {}
        for v in views:
            if v.pc.status != "rescuer?" and not (v.pc.status == "due" and v.rescuer_names):
                continue
            for n in v.rescuer_names:
                for pk, p in panels.items():
                    if any(m in n for m in p.get("match", ())):
                        cand.setdefault(pk, []).append(v)
        chosen = {}
        for pk, vs in cand.items():
            p = panels[pk]
            base = [v for v in vs if v.variant is None]
            if "guests" in p:
                for v in base:
                    if v.name in p["guests"]:
                        chosen.setdefault(v.cell, []).append(f"rescuer {pk} changed: in its panel")
            if "stalest_of" in p:
                pool = [v for v in base if v.name in p["stalest_of"]]
                if pool:
                    st = min(pool, key=lambda v: (self.last_run_t(v), v.cell))
                    chosen.setdefault(st.cell, []).append(f"rescuer {pk} changed: the stalest of its panel")
                for v in base:
                    if v.name in p.get("plus", ()):
                        chosen.setdefault(v.cell, []).append(f"rescuer {pk} changed: in its panel")
        for v in views:
            if v.pc.status == "due" and v.cell in chosen:
                v.pc.reasons += chosen[v.cell]
            elif v.pc.status == "rescuer?":
                if v.cell in chosen:
                    v.pc.status, v.pc.rule = "due", "holt:rescuer"
                    v.pc.reasons[:0] = chosen[v.cell]
                else:
                    v.pc.status = "soft-stale"
                    v.pc.reasons.insert(0, "rescuer changed (" + ", ".join(v.rescuer_names[:2]) + "); not in its panel")

    def holt_new_pass(self, views):
        new = {v.name for v in views if v.variant is None and v.pc.rule == "holt:new" and v.pc.status == "due"}
        for v in views:
            if v.variant and v.variant != "img" and v.name in new and v.pc.status not in ("due", "not-runnable"):
                v.pc.status, v.pc.rule = "due", "holt:new"
                v.pc.reasons.insert(0, f"its source {v.name} is new: every applicable variant runs")

    # --- stic classes (1.6.2, R6) ---

    def last_run(self, v):
        return next((r for r in v.rows if r.get("kind") == "run" and pass_like(r)), None)

    def last_run_t(self, v):
        r = next((r for r in v.allrows if r.get("kind") == "run"), None)
        return row_t(r) if r else ""

    def stic_mates(self, vs, want, cell):
        """{cell: its keys} of the class's guests VS, CELL among them, that had the same checks as CELL before the change
        WANT: by the need set of each one's last own PASS without it (one with none stands for nobody, nor anybody for it)."""
        def needs(c):
            r = self.ev.before(c, want)
            return needs_set(r) if r is not None else None
        ns = needs(cell)
        return {v.cell: self.all_keys(v) for v in vs if ns is not None and needs(v.cell) == ns}

    def fallen(self, v, R, rule=None):
        """Whether V, a SticTest guest, is due itself though it has the PASS R, or would have one by RULE on it: a class mate
        has an open FAIL that speaks against one of the class rows it then stands on, back to its last own PASS.  Asked is
        what they gave it that it has today: an input that changed again since, but by a proof, isn't what failed there."""
        links, r, same = [] if rule is None else [(rule, v.D)], R, {}
        while v.family == "stic" and r is not None and r.get("kind") != "run":
            base = next((x for x in v.rows if pass_like(x) and evidence.when(x) < evidence.when(r) and x.get("run") != r.get("run")), None)
            if base is not None:
                links.append((str(r.get("rule")), self.name_diffs(base.get("inputs"), r.get("inputs"), HARD)))
            r = base
        members = {m for ms in (self.cls["stic"].get("classes") or {}).values() if v.name in ms for m in ms}
        for i, (by, diffs) in enumerate(links):
            moved = {}
            for g, n, a, b in diffs:
                now = same.setdefault((g, n), [b])
                if by.startswith("class:"):
                    moved[(g, n)] = (a, *now)
                elif b in now:
                    now.append(a)
            mates = self.stic_mates([self.view(f"stic:{m}") for m in sorted(members)], {k: ab[1] for k, ab in moved.items()}, v.cell) \
                if moved else {}
            for c, ks in sorted(mates.items()):
                bad = self.ev.against(c, ks, moved) if c != v.cell else None
                if bad is not None:
                    v.pc.status, v.pc.rule = "due", "fanout:" + by[len("class:"):]
                    v.pc.reasons.append(f"{c} {bad['verdict']}ed with " + (
                        "this change" if rule and i == 0 else "the change its class row stands for") + f": {bad.get('id')}")
                    return True
        return False

    def stic_class_pass(self, views):
        """Of a class's guests with one and the same change the stalest runs, or a canary that must run itself anyway, and the
        others wait for its PASS (R6), or have one of a mate's that made that change already.  Not beside a mate's open
        FAIL that speaks against it: each runs itself then."""
        by = {v.name: v for v in views}
        for cname, members in self.cls["stic"].get("classes", {}).items():
            mv = [by[m] for m in members if m in by]
            lastrun = {v.name: self.last_run(v) for v in mv}
            need_sets = {}
            for v in mv:
                if lastrun[v.name] is not None:
                    need_sets.setdefault(needs_set(lastrun[v.name]), []).append(v.name)
            split = len(need_sets) > 1
            label = {}
            for i, (ns, names) in enumerate(sorted(need_sets.items(), key=lambda x: sorted(x[1])), 1):
                label[ns] = f"{cname}.{i}" if split else cname
            if split:
                self.notes.append(f"class {cname} splits by need set: " +
                                  "; ".join(f"{label[ns]} {', '.join(sorted(n))}" for ns, n in need_sets.items()))
            parts = {}
            for v in mv:
                if v.pc.status == "due" and (v.pc.rule or "").startswith("changed:") and v.pc.rule != "changed:unmapped" \
                        and "guest" not in v.G and v.D:
                    mates = self.stic_mates(mv, {(g, n): b for g, n, a, b in v.D}, v.cell)
                    if mates:       # (a gained input is another change than one that has a new value)
                        parts.setdefault((frozenset((g, n, b, a is None) for g, n, a, b in v.D), tuple(sorted(mates))),
                                         (mates, []))[1].append(v)
            for (cs, _), (mates, vs) in parts.items():
                lab = label.get(needs_set(self.last_run(vs[0])), cname)

                def vouch(v, rep):
                    return evidence.Voucher(f"class:{lab}", moved_of(v.D), {rep: mates[rep]}, at_key=True,
                                            mates={c: ks for c, ks in mates.items() if c != v.cell})
                # (a mate's run may have stopped before it could run the others: a new one would pass for them)
                left = [v for v in vs if not self.fallen(v, v.P, f"class:{lab}")]
                if not left:
                    continue
                done, by_run = None, None
                for c in sorted(mates):
                    got, no = self.ev.lacking([vouch(left[0], c)])
                    if not no:
                        done, by_run = c, got[c]
                        left = [v for v in left if not self.canary_due(v, by_run)]
                        break
                if done is None and len(left) < 2:
                    continue
                # (a canary runs itself after such a change, so it may as well run for the others: no run more)
                itself = [v for v in left if self.canary_due(v, v.P)]
                if done is None:
                    rep = min(itself or left, key=lambda v: (self.last_run_t(v), v.cell)).cell
                    pc = by[rep.split(":", 1)[1]].pc
                    pc.rule, pc.klass = f"class:{lab}", lab
                    pc.reasons.append(f"{'canary' if itself else 'stalest'} of {lab} ({', '.join(v.name for v in left)})")
                else:
                    rep = done
                others = [v for v in left if v.cell != rep and v not in itself]
                for v in others:
                    v.pc.status, v.pc.rule, v.pc.klass, v.pc.rep = "class-pending", f"class:{lab}", lab, rep
                    v.pc.vouchers = [vouch(v, rep)] + self.fp_proof(v)
                    v.pc.reasons = [f"{lab}, covered " + (f"by {rep}'s PASS" if done else f"if {rep} passes")] + v.pc.reasons[:2]
                self.plan.classes.append({"class": lab, "rep": rep, "members": [v.cell for v in others],
                                          "change": sorted(f"{g}:{n}" for g, n, _, _ in cs)[:20]})

    # --- what a carried cell waits for ---

    def evidence_pass(self, views):
        """The cells of this plan by which the carried ones' inputs must have passed (the rustic panels') and haven't are
        due, on a host that has the input: also one that is current, by another host's.  Where no host of the run both
        has it and can run such a cell, those that would wait for it are due themselves."""
        if not (self.w.form == "bare" or self.w.stale):     # (only those words write carried rows)
            return
        by, asks = {v.cell: v for v in views}, {}
        for v in [v for v in views if v.pc.status == "carried"]:
            wants = []
            got, no = self.ev.lacking(v.pc.vouchers)
            for cell, why, vo in no:
                w = by.get(cell)
                if w is None or w.pc.status == "not-runnable" or cell in got:
                    continue        # (gate:holt, one left out, one that says why it can't run, or one whose FAIL is on a host
                    #                 that isn't in the run: the rows wait, run.derived_rows)
                on = tuple(h for h in w.inp if evidence.has({"inputs": w.inp[h]}, vo.want))
                if not on:
                    v.pc.status, v.pc.rule, v.pc.via, v.pc.vouchers = "due", "holt:rustic", None, []
                    v.pc.reasons.insert(0, f"no host can run {cell} with {self.match_host(v, v.P)}'s rustic-bko")
                    break
                wants.append((cell, on, why))
            else:
                for cell, on, why in wants:
                    asks.setdefault(cell, {}).setdefault(on, []).append(why)
        for cell, hosts in asks.items():
            w = by[cell]
            on = max(hosts, key=lambda k: (len(hosts[k]), k))      # (with two of them, the other host's at the next run)
            if w.pc.status != "due":
                w.pc.status, w.pc.rule, w.pc.via, w.pc.vouchers = "due", "holt:rustic", None, []
                w.pc.reasons.insert(0, f"{len(hosts[on])} cells carried past a new rustic-bko wait for it: {hosts[on][0]}")
            if w.pc.rule != "failed":
                self.run_at(w, {w.pc.keys[h] for h in on if h in w.pc.keys})

    # --- a gate layer one host of a class runs (gate.class_hosts) ---

    def class_rows(self, v):
        """The rows of per-host gate cell V's layer on every host of its class, when one of them
        runs it for the others; else ()."""
        if v.family != "gate":
            return ()
        from . import gate as gatemod
        return [r for h in gatemod.class_hosts(self.gate_entry(v.name) or {}, v.chost)
                for r in self.rows_by_cell.get(f"gate:{v.name}@{h}", ())]

    def class_pass(self, v):
        """The PASS that stands for V at its key, its own host's or another's of its class
        (gate.class_pass), or None.  classify asks only for a host that has passed the layer
        before: its first run of it is its own."""
        rows = self.class_rows(v)
        if not rows:
            return None
        from . import gate as gatemod
        return gatemod.class_pass(v.cell, gatemod.class_key(v.cell, v.inp[v.chost]), rows, lambda r: self.valid(r)[1])

    def class_base(self, v):
        """The PASS that V, due, is told apart from: its last one, or a newer one of its class at
        another key (its own may be weeks old while the others' runs stood for it)."""
        rows = self.class_rows(v)
        if not rows:
            return v.P
        from . import gate as gatemod
        now = gatemod.class_key(v.cell, v.inp[v.chost])
        return max((r for r in rows if pass_like(r) and self.valid(r)[1]
                    and gatemod.class_key(v.cell, r.get("inputs")) != now),
                   key=lambda r: (row_t(r), r.get("id", "")), default=v.P)

    def failed_again(self, v):
        """Whether V, due for a failure of its own, has run again since that failure and not passed (a
        run is one whatever its attempts, at any key): the failure may be its host's own."""
        since = [r for r in v.allrows if r.get("kind") == "run" and not pass_like(r) and row_t(r) > row_t(v.P)]
        bad = [r for r in since if r.get("verdict") in ("FAIL", "FLAKY-FAIL")
               and (r.get("key") in v.pc.keys.values() or self.valid(r)[1])]
        return bool(bad) and len({r.get("run") for r in since if row_t(r) >= row_t(bad[-1])}) > 1

    def one_per_class_pass(self, views):
        """A gate layer due at one key on several hosts of a class that runs it once
        (gate.class_hosts): one of them runs it (gate.class_place), and the others are
        class-pending: its PASS stands for them once it is in the ledger (class_pass; no class
        row is written).  A host runs it itself after a failure of its own and for a fresh word,
        and the others wait for that run then, but once that run has failed too (failed_again), one
        of them runs beside it; and before its first PASS, but nobody waits for that one: it can
        fail for the new host's own sake.  A note says whose PASS stands for which hosts."""
        from . import gate as gatemod, report
        due, stands = {}, {}
        for v in views:
            if not v.res or not gatemod.class_hosts(self.gate_entry(v.name) or {}, v.chost):
                continue
            by = v.pc.last_pass or {}
            if v.pc.status == "due":
                due.setdefault((v.name, gatemod.class_key(v.cell, v.inp[v.chost])), []).append(v)
            elif v.pc.status == "current" and by.get("host") != v.chost:
                stands.setdefault((v.name, by.get("host"), by.get("id")), []).append(v.chost)
        if stands:
            self.notes.append(f"{report.STANDS}: " + "; ".join(f"gate:{n} {h}'s ({i}) for {', '.join(hs)}"
                                                               for (n, h, i), hs in stands.items()))

        def itself(v):
            return v.cell in self.fresh or v.pc.rule in ("failed", "new", "pass-uncommitted")
        need = {v.cell: gatemod.reserve_for(self.gate_entry(v.name), self.rows_by_cell.get(v.cell, ()), v.cell)
                for vs in due.values() for v in vs}
        busy = {v.chost for vs in due.values() for v in vs if itself(v)}
        # the largest reservation first: it has the first pick of the room
        for (name, key), vs in sorted(due.items(), key=lambda x: (-max(need[v.cell] for v in x[1])[0], x[0])):
            others = [v for v in vs if not itself(v)]
            again = [v.chost for v in vs if itself(v) and v.P is not None and self.failed_again(v)]
            own = [v for v in vs if itself(v) and v.P is not None and v.chost not in again]
            if own:
                rep = min(own, key=lambda v: (v.pc.rule != "failed", v.cell))
            elif others:
                newest = {v.chost: next((r for r in v.allrows if r.get("kind") == "run"
                                         and gatemod.class_key(v.cell, r.get("inputs")) == key), None) for v in others}
                h = gatemod.class_place([v.chost for v in others], {v.chost: need[v.cell] for v in others}, self.ctx.facts,
                                        {v.chost: self.last_run_t(v) for v in others},
                                        {h for h, r in newest.items() if r and r.get("verdict") not in DECISIVE_VERDICTS},
                                        busy)
                rep = next(v for v in others if v.chost == h)
                busy.add(h)
                others.remove(rep)
                if again:
                    rep.pc.reasons.append(f"beside {', '.join(again)}, whose rerun of it failed too")
            for v in others:
                v.pc.status, v.pc.rep = "class-pending", rep.cell
                v.pc.klass = f"one {hosts_table.host_class(v.chost)} host runs it"
                v.pc.reasons = [f"covered if {rep.cell} passes"
                                + (f" with no new failure on {', '.join(again)}" if again else "")] + v.pc.reasons[:2]
            if others:
                rep.pc.reasons.append("for " + ", ".join(v.chost for v in others) + " too")

    # --- the word ---

    def fresh_selection(self, cells):
        """{cell: (rule, reasons)} for names, family letters, variant words and All."""
        w, out = self.w, {}
        cs = set(cells)
        if w.all:
            rule = "fresh:Sweep" if w.sweep else "fresh:All"
            return {c: (rule, [f"{w.word}: everything, fresh"]) for c in cells}
        if w.update and w.form == "bare":
            return {c: ("fresh:update", ["GuestTest2 update"]) for c in cells}
        for c in w.names:
            if c in cs:
                out[c] = ("fresh:update", ["GuestTest2 update, named"]) if w.update else ("fresh:names", ["named"])
        ed = self.ctx.options.get("extra_due") or ()
        for c in ed:
            if c in cs:
                why = ed[c] if isinstance(ed, dict) else "a carried binary's canary"
                out.setdefault(c, ("canary:carried", [why]))
        if self.fam == "holt":
            h = self.cls["holt"]
            for x in w.letters:
                if x == "ARM" and "arm64" not in run_arches(self.ctx.hosts):
                    note = "HoltTest2ARM: the arm64 guests' cells are only in a run whose --hosts has an arm64 host (--hosts bigfoot)"
                    if note not in self.notes:
                        self.notes.append(note)
                for g in h["families"].get(x, ()):
                    c = f"holt:{g}"
                    if c in cs:
                        out.setdefault(c, (f"fresh:family:{x}", [f"HoltTest2{x}"]))
                for c in (f"holt:{n}" for n in h.get("family_variants", {}).get(x, ())):
                    if c in cs:
                        out.setdefault(c, (f"fresh:family:{x}", [f"HoltTest2{x}'s variant"]))
                if x == "D" and "holt:debian13+oneshot" in cs:
                    self.notes.append("debian13+oneshot runs once (HoltTest1D ran it on each host)")
            variants = dict(h["variants"], img=[c[5:].split("+")[0] for c in self.img_cells()])
            for var in w.variants:
                # (+reformat: every +reformat-TYPE cell)
                gvs = [(g, x) for x in ([y for y in variants if words.is_reformat(y)] if var == "reformat" else [var])
                       for g in variants.get(x, ())]
                if w.names or w.letters:
                    base = {}   # a guest is selected by any of its cells, variant cells too
                    for c, (r, _) in out.items():
                        base.setdefault(c[5:].split("+")[0], r)
                    for g, x in gvs:
                        if g in base and f"holt:{g}+{x}" in cs:
                            out.setdefault(f"holt:{g}+{x}", (base[g], [f"+{var}"]))
                else:
                    for g, x in gvs:
                        if f"holt:{g}+{x}" in cs:
                            out.setdefault(f"holt:{g}+{x}", (f"fresh:variant:{var}", [f"+{var}"]))
        return out

    def build(self):
        self.verdict_changed = []
        self.plumbing_changed = False
        self.setup_set()
        cells = self.universe()
        self.fresh = self.fresh_selection(cells)
        self.ncells = len(cells)
        if self.w.form == "names" and not self.w.stale:
            # names and family letters run those cells, fresh, and nothing else (the table in
            # "How every Test2 decides"); a variant word alone adds to the bare word (R27)
            cells = [c for c in cells if c in self.fresh]
        views = [self.view(c) for c in cells]
        for v in views:
            self.classify(v)
        if self.fam == "holt":
            self.rescue_notes(views)
            self.holt_rescuer_pass(views)
            self.holt_new_pass(views)
            self.evidence_pass(views)
        if self.fam == "stic":
            self.stic_class_pass(views)
        if self.fam == "guest":
            self.guest_try_pass(views)
            self.guest_update_pass(views)
        if self.fam in ("guest", "stic", "holt"):
            self.guest_notes(views)
        if self.fam == "gate":
            self.gate_commit_pass(views)
            self.one_per_class_pass(views)
        if self.fam == "img":
            self.img_refuse_pass(views)     # a refused image is no reason to run a soft-stale one beside it
        self.stale_pass(views)
        if self.fam == "img":
            self.img_refuse_pass(views)
        if self.fam == "img" and (self.w.release or self.w.form == "names"):
            for v in views:     # an image the word names, or that release must vouch for, and can't run
                if v.pc.status == "not-runnable":
                    v.pc.refused = True
        if self.w.form == "names" and self.w.stale:   # the named cells, fresh, and every soft-stale cell
            views = [v for v in views if v.cell in self.fresh or v.pc.rule == "stale"]
        for v in views:
            if v.pc.status in ("due",) and not v.res:
                v.pc.status = "not-runnable"
            if v.pc.status == "rescuer?":
                v.pc.status = "soft-stale"
        running = self.ctx.options.get("running") or {}
        skip = self.ctx.options.get("running_skip")   # (a holt run's own plan: another run has these cells)
        for v in views:
            r = running.get(v.cell) or (running.get("+img") if v.cell.endswith(("+img", "+rescue")) else None)
            if r:
                v.pc.running = r
                if skip and v.pc.status == "due":
                    v.pc.status = "not-runnable"
                    v.pc.reasons.append(f"running in {r}" + ("" if v.cell in running else " (it holds the +img pins)"))
        if self.verdict_changed:
            self.notes.append("verdict changed at an unchanged key: " + ", ".join(self.verdict_changed))
        differ = []
        for v in views:
            for res in v.res.values():
                for n in getattr(res, "notes", ()):
                    if (n.startswith(("guest identity unknown", "BIOS rescuer", "rescuer identity unknown", "no section "))
                            or n.endswith("test image isn't pinned yet: its identity is unknown")) and n not in self.notes:
                        self.notes.append(n)
            if v.pc.differ and v.pc.host == "any":
                differ.append(f"{v.cell} ({', '.join(v.pc.differ[:4])})")
        if differ:
            self.notes.append("inputs differ between hosts (a row counts only for the host whose key it matches): "
                              + "; ".join(differ[:10]) + (f"; +{len(differ) - 10} more" if len(differ) > 10 else ""))
        self.plan.cells = [v.pc for v in views]
        for v in (v for v in views if v.pc.vouchers):       # (asked once the run has ended, by this plan's checkout)
            for c in {v.cell}.union(*(d or {} for vo in v.pc.vouchers for d in (vo.cells, vo.mates))):
                self.plan.now[c] = self.plan.now.get(c) or self.now(c)
        if self.fam == "holt":
            self.plan.first = self.first_wave(views)
        self.estimate(views)
        self.header()
        return self.plan

    def gate_commit_pass(self, views):
        """gate:rescue tests rescue/, and gate:holt reads two files of docs/, one of rescue/ and parts of mondo/, as the
        copies' commit has them (keys.CheckoutSource): with something else there in the checkout, the cell's
        reasons and a note say what isn't tested."""
        for cell, root in (("gate:rescue", "rescue"),
                           *(("gate:holt", x) for x in (HOLT_SPEC, AUDIT_LEDGER, RESCUE_SCAN, *MONDO_READ))):
            v = next((x for x in views if x.cell == cell and x.res), None)
            if v is None or not self.ctx.head or not os.path.exists(os.path.join(self.ctx.checkout, root)):
                continue
            n = len(self.wt_names((root,)))
            if n and cell == "gate:holt":
                v.pc.reasons.append(f"reads {root} at {self.ctx.head[:7]}: its uncommitted edit is not tested")
                self.notes.append(f"the uncommitted edit of {root} is not tested: {cell} takes it from a commit")
            elif n:
                v.pc.reasons.append(f"tests {root}/ at {self.ctx.head[:7]}: {n} uncommitted file(s) there are not tested")
                self.notes.append(f"{n} uncommitted file(s) in {root}/ are not tested: {cell} takes it from a commit")

    def stale_pass(self, views):
        w = self.w
        if w.stale:
            for v in views:
                if v.pc.status == "soft-stale":
                    v.pc.status, v.pc.rule = "due", "stale"
        elif w.form == "bare" and any(v.pc.status == "due" for v in views):
            pool = [v for v in views if v.pc.status in ("soft-stale", "canary-verified") and v.res]
            pool.sort(key=lambda v: (self.last_run_t(v), v.cell))
            for v in pool[:int(self.policy.get("beside", 2))]:
                v.pc.status, v.pc.rule = "due", "stale:beside"
                v.pc.reasons.insert(0, "the stalest soft-stale cells run beside a bare run")

    # --- estimates and the header ---

    def estimate(self, views):
        ctx = self.ctx
        rows = {c: sorted(rs, key=lambda r: (row_t(r), r.get("id", ""))) for c, rs in self.rows_by_cell.items()}
        tsv = estimates.load_tsv(estimates.default_tsv_path(ctx.checkout))
        readme = estimates.readme_estimates(ctx.drive) if self.fam == "stic" else {}
        est = estimates.Estimator(rows, tsv, readme)
        for v in views:
            v.pc.est = est.cell(v.cell)
        due = [v for v in views if v.pc.status == "due"]
        gb = {h: 0.0 for h in ctx.hosts}
        wall = 0
        ties = hosts_table.tie_order(ctx.hosts)   # (F13: a tie goes by class, heat, then the table)
        if self.fam == "stic":
            have = {h: self.have(h) for h in ties if h in ctx.facts}
            if self.pending:
                have = {h: {f"{o}/{n}" for o in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "omnios", "haiku")
                            for n in ("restic-bko", "rustic-bko")} for h in have}
            first = [c[5:] for c in self.canaries("stic")] if self.plumbing_changed else ()
            lim = {h: hosts_table.limits(h) for h in have}
            wall, place, left = estimates.stic_wall(ctx.drive, [v.name for v in due],
                                                    {v.name: v.pc.est["wall_s"] for v in due}, have, first,
                                                    slots={h: lim[h]["stic_slots"] for h in have},
                                                    ceils={h: self.stic_ceiling(h) for h in have},
                                                    guest_slots={h: min(lim[h]["guest_slots"], ctx.drive.GUEST_SLOTS)
                                                                 for h in have},
                                                    ranks={h: hosts_table.class_rank(h) for h in have})
            for v in due:
                v.pc.placed = v.pc.own_host or place.get(v.name)
        elif self.fam in ("guest", "img"):
            reach = [h for h in ties if h in ctx.facts]
            # (An update runs on the fleet host, by its role, never the table's first row.)
            if self.w.update:
                from . import guest as guestmod
                first = [h for h in reach if h == guestmod.first_host()] or reach[:1]
            else:
                first = reach
            jobs = [(v.cell, v.pc.est["wall_s"], self.job_gib(v), [x for x in v.hosts if x in first] or None) for v in due]
            wall, place, left = estimates.pack(jobs, first, slots=2 if self.w.update else estimates.HOLT_JOBS)
            for v in due:
                v.pc.placed = place.get(v.cell)
        elif self.fam == "holt":
            sizes = estimates.load_ram_sizes(os.path.join(ctx.checkout, "testvm", "holttest1d", "ram-sizes.tsv"))
            jobs = [(v.cell, v.pc.est["wall_s"], sizes.get(v.cell[5:], sizes.get(v.name, 6)),
                     v.hosts or None) for v in due]
            hs = [h for h in ties if h in ctx.facts]
            wall, place, left = estimates.pack(jobs, hs, slots={h: hosts_table.limit(h, "holt_jobs") for h in hs},
                                               ranks={h: hosts_table.class_rank(h) for h in hs})
            for v in due:
                v.pc.placed = place.get(v.cell)
        else:
            from . import gate as gatemod
            part, host_of, spread = {}, {}, {}
            sf = ctx.specs.get("gate")
            for v in views:
                e = {}
                if sf is not None:
                    try:
                        e = sf.entry(v.name)
                    except KeyError:
                        e = {}
                v.pc.part = e.get("part") or ("slow" if v.name.startswith("loop:") else "fast")
                part[v.cell] = v.pc.part
                host_of[v.cell] = hosts_table.tie_first(v.hosts) if v.hosts else v.pc.host
                if v.pc.part == "fast" and not e.get("pin") and v.chost is None and len(v.hosts) > 1 \
                        and v.pc.status == "due":
                    spread[v.cell] = v.hosts
            # (F7: the unpinned fast layers, the shared host last and the forks spread)
            host_of.update(gatemod.fast_place(list(spread), spread, gatemod.shared_hosts()))
            # A layer with place_with W runs where W's run is (fork-root:restic reads fork:restic's
            # m run of the commit, on that host): W's placement here, else W's newest row's host.
            for v in views:
                w = (self.gate_entry(v.name) or {}).get("place_with")
                if not w or v.cell not in spread:
                    continue
                h = host_of.get("gate:" + w) if any(x.cell == "gate:" + w and x.pc.status == "due" for x in views) \
                    else self.newest_host("gate:" + w)
                if h in v.hosts:
                    host_of[v.cell] = h
            for v in views:
                v.pc.placed = host_of[v.cell] if v.pc.status == "due" else None
            wall = estimates.gate_wall([v.cell for v in due], {v.cell: v.pc.est for v in due}, part, host_of)
        for v in due:
            h = v.pc.placed or (hosts_table.tie_first(v.hosts) if v.hosts else None)
            if h in gb:
                gb[h] += v.pc.est.get("gb", 0.0)
        self.plan.totals = {"due": len(due), "gm": round(sum(v.pc.est["gm"] for v in due), 1), "wall_s": int(wall),
                            "gb": {h: round(x, 2) for h, x in gb.items()},
                            "counts": {s: sum(1 for v in views if v.pc.status == s) for s in STATUSES},
                            "cells": getattr(self, "ncells", len(views))}

    def job_gib(self, v):
        if v.family == "img":
            return 1
        run = (self.policy.get("guest") or {}).get("run") or {}
        return float(self.guest_entry(v.name).get("ram_gib") or run.get("ram_gib_first", 8))

    def header(self):
        from . import report
        ctx = self.ctx
        dirty = (ctx.copy_preview or {}).get("dirty") or {}
        pulled = ctx.options.get("pulled") or {}
        self.plan.header = {
            "base": (ctx.head or "")[:7], "uncommitted": len(dirty), "copy": (ctx.copy_preview or {}).get("id"),
            "ledger_rows": len(ctx.ledger),
            "pulled": {h: pulled.get(h) for h in list(ctx.hosts) + [x for x in pulled if x not in ctx.hosts]},
            "facts": {h: (ctx.facts.get(h) or {}).get("t") for h in ctx.hosts if h in ctx.facts},
            "unreachable": [h for h in ctx.hosts if h not in ctx.facts],
            "sweep": report.sweep_line(self.policy, ctx.options.get("last_sweep"), ctx.now),
        }
        cells = [c.cell for c in self.plan.cells]
        others = sorted(set(self.whole) - set(cells))
        if others:      # (the family's cells this word left out: the run's report counts them too)
            self.plan.header["others"] = others
        self.plan.header["fresh"] = report.fresh_line(self.fam, cells + others, ctx.ledger, self.policy, ctx.now,
                                                       ctx.head_sha256)
        if self.fam == "img" and self.plan.due():
            est = self.estimator()
            cells = [f"holt:{g}+img" for c in self.plan.due() for g in self.img_panel().get(c.cell[4:], {}).get("guests", ())]
            gm = sum(est.cell(c)["gm"] for c in cells)
            must = self.w.release or self.w.all
            self.plan.header["panel"] = (f"panel: {len(cells)} cells, {gm:.1f} gm" if must else
                                         f"panel: decided after the boot tests' manifests (at most {gm:.1f} gm)")
        for h in self.plan.header["unreachable"]:
            self.notes.append(f"{h} is unreachable: its cells use its last ledger mirror; nothing runs there")
        for h, p in sorted(pulled.items()):
            if h not in ctx.hosts and isinstance(p, dict) and p.get("stale"):
                self.notes.append(f"{h}'s ledger mirror wasn't refreshed (its pull failed): its rows are "
                                  f"as of {p.get('t') or 'its last pull'}")


def make(word, ctx):
    """The plan for WORD (a words.Word) in CTX.  Writes nothing."""
    return Planner(word, ctx).build()


def known_names(ctx):
    """What words.parse checks names against."""
    h = ctx.classes["holt"]
    gate, _ = Planner(words.Word("gate", ""), ctx).gate_entries()
    gl = []
    for n, e in gate:
        if "@" in n:
            gl.append(n)
        elif Planner.gate_per_host(n, e):
            gl += [f"{n}@{x}" for x in gate_hosts(ctx.hosts)]
        else:
            gl.append(n)
    try:
        stic = [g for g in ctx.drive.all_guests() if ctx.arch_ok(g)]
    except Exception:   # noqa: BLE001 - a missing drive.py only loses stic names
        stic = []
    variants = dict(h["variants"], img=[g for p in (h.get("img_panel") or {}).values() for g in p.get("guests", ())])
    gs = ctx.specs.get("guest")
    excl = (gs.data.get("excluded") or {}) if gs is not None else {}
    return {"stic": stic,
            "holt": {"sources": sorted({g for f in h["families"].values() for g in f} | set(h.get("no_family", []))),
                     "variants": variants, "families": h["families"], "refused": h.get("excluded", {})},
            "gate": gl,
            "guest": [n for n in gs.names() if n not in excl and ctx.arch_ok(n)] if gs is not None else [],
            "guest_refused": excl,
            "img": list(words.PLATS)}


def check_classes(ctx, holt_names=None, notes=None):
    """The class table's check (contract 1.8): every name exists (stic: a check directory; holt:
    a guest in the facts, else in holt/spec.json, else HOLT_NAMES for VM-less tests); the 87
    sources are exactly the families plus devuan6; every variant's guest is a source; the
    canaries, pins, panels and classes name sources or checks; the guest and img tables name
    what their specs have (a spec that isn't there yet is skipped, with a line in NOTES).
    Returns the errors."""
    c = ctx.classes
    errs = []
    try:
        stic = set(ctx.drive.all_guests())
    except Exception as e:   # noqa: BLE001
        return [f"no stic checks: {e}"]
    st = c.get("stic", {})
    members = [g for gs in st.get("classes", {}).values() for g in gs]
    for g in members + list(st.get("alone", [])) + list(st.get("canaries", {})) + list(st.get("non_linux", [])):
        if g not in stic:
            errs.append(f"stic: no check {g}")
    if len(members) != len(set(members)):
        errs.append("stic: a guest in two classes")
    if set(members) & set(st.get("alone", [])):
        errs.append("stic: a guest both in a class and alone")
    nl = set(st.get("non_linux", []))
    if set(members) - nl:
        errs.append(f"stic: Linux guests in a class (decision 1): {', '.join(sorted(set(members) - nl))}")
    h = c.get("holt", {})
    fam = [g for gs in h.get("families", {}).values() for g in gs]
    src = set(fam) | set(h.get("no_family", []))
    if len(fam) != len(set(fam)):
        errs.append("holt: a guest in two families")
    if len(src - arch_block_names(c)) != 119:
        errs.append(f"holt: {len(src - arch_block_names(c))} sources, not 119 (and the arm64 block's)")
    known = set(holt_names or ())
    if not known:
        for f in ctx.facts.values():
            known |= set((f.get("guests") or {}).keys())
    if not known:
        sf = ctx.specs.get("holt")
        if sf is not None:
            known = set(sf.names())
    if known:
        for g in sorted(src - known):
            errs.append(f"holt: source {g} is no guest (facts or holt/spec.json)")
    for g in h.get("excluded", {}):
        if g in src:
            errs.append(f"holt: {g} is excluded and a source")
    for var, gs in h.get("variants", {}).items():
        for g in gs:
            if g not in src:
                errs.append(f"holt: {var} variant of {g}, which is no source")
    for x, cells in h.get("family_variants", {}).items():
        for cell in cells:
            g, _, var = cell.partition("+")
            if g not in h.get("families", {}).get(x, ()) or g not in h.get("variants", {}).get(var, ()):
                errs.append(f"holt: family_variants {x}: {cell} isn't a variant of that family's guest")
    fw = h.get("first_wave")
    if fw is not None and not (isinstance(fw, dict) and set(fw) == {"cells", "fails"}
                               and all(type(x) is int and x > 0 for x in fw.values())):
        errs.append("holt.first_wave: cells and fails, two numbers over 0 (or leave it out: no first wave)")
    for g in list(h.get("canaries", [])) + list(h.get("pins", {})) + list(h.get("uefi", [])):
        if g not in src:
            errs.append(f"holt: {g} (canary, pin or uefi) is no source")
    hsf_ = ctx.specs.get("holt")
    for g in h.get("needs_host_zfs", []):
        if g not in src:
            errs.append(f"holt: needs_host_zfs {g} is no source")
            continue
        try:
            kind = hsf_.entry(g).get("kind") if hsf_ is not None else "linux"
        except KeyError:
            continue
        if kind != "linux":
            errs.append(f"holt: needs_host_zfs {g} is a {kind} source (only ht1.sh's Linux sources are mounted on the host)")
    for pk, p in h.get("rescuer_panel", {}).items():
        for g in list(p.get("guests", [])) + list(p.get("stalest_of", [])) + list(p.get("plus", [])):
            if g not in src:
                errs.append(f"holt: rescuer panel {pk}: {g} is no source")
    for pk, gs in h.get("rustic_panel", {}).items():
        for g in gs:
            if g not in src:
                errs.append(f"holt: rustic panel {pk}: {g} is no source")
    hsf = ctx.specs.get("holt")
    for pk, e in h.get("img_panel", {}).items():
        if pk not in words.PLATS:
            errs.append(f"holt: img_panel {pk}: no such platform")
        for g in e.get("guests", ()):
            if g not in src:
                errs.append(f"holt: img_panel {pk}: {g} is no source")
                continue
            try:
                plat = (hsf.entry(g).get("plat") or "linux") if hsf is not None else pk
            except KeyError:
                continue
            if plat != pk:
                errs.append(f"holt: img_panel {pk}: {g}'s platform is {plat}")
    sf = ctx.specs.get("holt")
    if sf is not None:
        spec_uefi = set()
        for g in sf.names():
            try:
                e = sf.entry(g)
            except KeyError:
                continue
            if e.get("firmware") == "uefi" and e.get("kind") in ("linux", "offline") and ctx.arch_ok(g):
                spec_uefi.add(g)
        if spec_uefi and spec_uefi != set(h.get("uefi", ())):
            errs.append(f"holt.uefi differs from holt/spec.json's UEFI Linux sources: "
                        f"{', '.join(sorted(spec_uefi ^ set(h.get('uefi', ()))))}")
    pol = c.get("policy", {})
    if pol.get("judge_change") not in ("due", "soft-stale"):
        errs.append("policy.judge_change: due or soft-stale")
    for fam_ in ("stic", "holt", "gate", "guest", "img"):
        if fam_ not in (pol.get("watch") or {}):
            errs.append(f"policy.watch has no {fam_}")
    gsf = ctx.specs.get("guest")
    if gsf is None:
        if notes is not None:
            notes.append(f"{keys.SPEC_PATHS['guest']} isn't there yet: guest.canaries not checked")
    else:
        excl = gsf.data.get("excluded") or {}
        for g in c.get("guest", {}).get("canaries", ()):
            if g not in gsf.names() or g in excl:
                errs.append(f"guest: canary {g} is no guest of guest/spec.json")
    if ctx.specs.get("img") is None and notes is not None:
        notes.append(f"{keys.SPEC_PATHS['img']} isn't there yet: not checked")
    return errs
