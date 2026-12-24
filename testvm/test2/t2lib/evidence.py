"""What the ledger must say before a cell that ran nothing gets a PASS row, and when a FAIL is open: the one
rule (README, "How a plan decides").  plan.py asks it what is due, run.derived_rows what may be written.  No I/O."""

from . import DEFAULT_HOSTS, HARD, copies
from .keys import UNKNOWN_IMG, key

OWN_FAILS = ("stic", "holt")            # the families whose own FAIL stands whatever changed since
DECISIVE_KINDS = ("run", "carried", "class")
DECISIVE_VERDICTS = ("PASS", "FAIL", "FLAKY-FAIL")
FAILS = ("FAIL", "FLAKY-FAIL")


def when(r):
    return r.get("t") or "", r.get("id", "")


def counting(ctx, also=lambda r: False):
    """row -> (valid, counts).  A row counts when it is valid, and committed (contract 1.5.6) or ALSO says so."""
    seen = {}

    def f(r):
        k = r.get("id"), r.get("c")
        if k not in seen:
            v = r.get("valid") is True
            seen[k] = v, v and (r.get("committed") is True or isinstance(r.get("dirty"), dict)
                                and copies.committed_ok(r, ctx.head_sha256) or also(r))
        return seen[k]
    return f


def as_left(r, inputs):
    """The hard inputs that a cell has now on the host of R, its newest result there: INPUTS, as far as they are known, and
    R's where they aren't, as if those hadn't changed since."""
    out = {}
    for g in HARD:
        had, now = (r.get("inputs") or {}).get(g) or {}, inputs.get(g) or {}
        told = {n: x for n, x in now.items() if x not in ("missing", UNKNOWN_IMG)}
        out[g] = told if len(told) == len(now) else dict(had, **told)
    return out


def as_ran(inputs, ran):
    """INPUTS with the plumbing and the host versions of RAN, the row of a run.  No key has them, so a row for a cell that
    ran nothing says the ones that its PASS ran with, never today's: the next plan sees then that they changed since."""
    x = ran.get("inputs") or {}
    soft = {n: y for n, y in (inputs.get("soft") or {}).items() if ":" in n}       # (its guest's are its own)
    return dict(inputs, plumbing=x.get("plumbing") or {},
                soft=dict(soft, **{n: y for n, y in (x.get("soft") or {}).items() if ":" not in n}))


def ran_on(r):
    """The host that row R's plumbing and host versions are of; None for a derived row that doesn't say."""
    return r.get("host") if r.get("kind") == "run" else (r.get("extra") or {}).get("ran_on")


def value(r, k):
    return ((r.get("inputs") or {}).get(k[0]) or {}).get(k[1])


def has(r, want):
    """Whether R's inputs are WANT's, {(group, name): value}, None for one it hasn't (a binary's #digest that R doesn't
    record is not asked; a guest's own limits.json#GUEST is: a mate hasn't it, and vouches for no change of it)."""
    return all(value(r, k) == x or k[1].endswith("#digest") and value(r, k) is None for k, x in want.items())


class Voucher:
    """What stands for some changed inputs of a cell that isn't run, MOVED {(group, name): (old, new)}: with no CELLS a
    proof (the planner read that the new input is the old one for this cell), else CELLS {cell: {host: its key now}},
    each of which must have passed with the inputs WANT (MOVED's new ones), AT_KEY: at a key it has now.  With MATES, the
    same of the others of a class, the cell in CELLS must have made() the change too, and no open FAIL of a mate's may
    speak against() it."""

    def __init__(self, rule, moved, cells=None, want=None, at_key=False, mates=None):
        self.rule, self.moved, self.cells = rule, dict(moved), cells
        self.want = {k: ab[1] for k, ab in self.moved.items()} if want is None else want
        self.at_key, self.mates = at_key, mates


class Evidence:
    """The rows of BY_CELL {cell: [row]}.  VALID(row): counting()'s; OWN_FAIL(cell, row): whether a FAIL that counts is
    the cell's own at any key (plan.own_fail); ANY_KEY(cell): whether such a FAIL stands there whatever changed since;
    NOW(cell): Planner.now's, or None."""

    def __init__(self, by_cell, valid, own_fail, any_key=lambda c: c.split(":", 1)[0] in OWN_FAILS, now=lambda c: None):
        self.by_cell, self.valid, self.own_fail, self.any_key, self.now = by_cell, valid, own_fail, any_key, now
        self._rows = {}

    def rows(self, cell):
        """(CELL's rows that say something, newest first: every one that counts, and a valid FAIL that doesn't but for a
        newer uncommitted PASS at its key; its PASSes that only lack the committed rule)."""
        if cell not in self._rows:
            out, unc, cleared = [], [], set()
            for r in sorted(self.by_cell.get(cell, ()), key=when, reverse=True):
                if cell.startswith("guest:") and (r.get("extra") or {}).get("merged"):
                    continue    # a merged update's row is no PASS: the merged image hasn't booted yet
                ok, counts = self.valid(r)
                if counts:
                    out.append(r)
                elif ok and r.get("verdict") == "PASS":
                    unc.append(r)
                    cleared.add(r.get("key"))
                elif ok and r.get("verdict") in FAILS and r.get("key") not in cleared:
                    out.append(r)    # the committed rule says what counts as a PASS; a FAIL at K is a FAIL
            self._rows[cell] = out, unc
        return self._rows[cell]

    def decisive(self, cell):
        return [r for r in self.rows(cell)[0] if r.get("kind") in DECISIVE_KINDS and r.get("verdict") in DECISIVE_VERDICTS]

    def passes(self, cell):
        """CELL's PASSes by runs of its own that count, newest first."""
        return [r for r in self.rows(cell)[0] if r.get("kind") == "run" and r.get("verdict") == "PASS"]

    def before(self, cell, want):
        """CELL's last own PASS that hadn't all the inputs WANT: what it was before the change to them, or None."""
        return next((p for p in self.passes(cell) if not has(p, want)), None)

    def made(self, cell, moved, r):
        """Whether CELL, before its PASS R, gained and dropped what MOVED does: passed without an input that is new there,
        and with one that is gone."""
        old = [p for p in self.passes(cell) if when(p) < when(r)]
        return all(any((value(p, k) is None) == (a is None) for p in old)
                   for k, (a, b) in moved.items() if (a is None) != (b is None) and not k[1].endswith("#digest"))

    def everywhere(self, cell, keys):
        """{host: CELL's key now} on every host of the farm that has one: KEYS, where it may run; those that it would have if
        its guest weren't held; and on a host for which the plan makes none (--hosts leaves it out, or it can't run CELL now),
        the one with what CELL's newest result there left, but for what the plan knows of today (as_left)."""
        free, rest = self.now(cell) or ({}, {})
        out = dict(free, **keys)
        for r in self.decisive(cell) if None in rest else ():
            if r.get("host") in DEFAULT_HOSTS:
                out.setdefault(r["host"], key(cell, as_left(r, rest.get(r["host"], rest[None]))))
        return out

    def standing(self, cell, keys):
        """(CELL's rows that decide at KEYS {host: key}, its open FAILs), newest first and by key.

        A FAIL is open while it is the newest result at one of KEYS (R4 is per key: a PASS at the other host's says nothing
        of this one's), or newer than the last PASS at that PASS's key.  A SticTest or HoltTest guest's, and a gate layer's
        that one host of a class runs, is at any key until a run of the cell's own passes: a class or carried PASS ran
        nothing here, and a PASS of its own from before the FAIL answers it only at the key that the FAIL's host has now (the
        change that failed there is gone again).  own_fail says which FAILs count at their own key alone."""
        rows = self.decisive(cell)
        at, since = [r for r in rows if r.get("key") in set(keys.values())], []
        P = next((r for r in self.rows(cell)[0] if r.get("verdict") == "PASS"), None)

        def mine(r):
            return self.valid(r)[1] and self.own_fail(cell, r)
        if P is not None:
            own, ak = next(iter(self.passes(cell)), None), self.any_key(cell)
            since = [r for r in rows if r["verdict"] in FAILS and (
                r.get("key") == P.get("key") and when(r) > when(P) or ak and (own is None or when(r) > when(own)) and mine(r))]
        if since and cell.split(":", 1)[0] in OWN_FAILS:
            now, newest = self.everywhere(cell, keys), {}
            for r in (r for r in rows if r.get("kind") == "run"):
                newest.setdefault(r.get("key"), r["verdict"])
            at = [r for r in at if r.get("kind") == "run"]
            since = [r for r in since if not (mine(r) and newest.get(now.get(r.get("host"))) == "PASS")]
            left = [r for r in since if mine(r)]
            if left and all(newest[r.get("key")] == "PASS" for r in at):
                return [], left
        if not at:
            return [], since
        newest = {}
        for r in at:
            newest.setdefault(r.get("key"), r)
        return at, [newest[k] for k in sorted(newest) if newest[k]["verdict"] in FAILS]

    def open_fails(self, cell, keys):
        return self.standing(cell, keys)[1]

    def speaking(self, cell, keys, want=None):
        """CELL's FAILs that are open for what they say of another cell: those that would be if every host of the farm were in
        the run and could run it, its guest held or not.  No run at KEYS answers one at another host's key.  A key that is as
        CELL's newest result left it is a guess: it hides no FAIL that is open by the keys that the plan makes, and adds those
        alone that ran with the inputs WANT (that host may have others by now, which the plan can't know)."""
        known = dict((self.now(cell) or ({},))[0], **keys)
        out = self.open_fails(cell, known) if known else []
        return out + [r for r in self.open_fails(cell, self.everywhere(cell, keys)) if r not in out and has(r, want or {})]

    def against(self, cell, keys, moved):
        """An open FAIL of CELL's that speaks against the change MOVED {(group, name): (old, new, what is the same as
        new)} of a class mate's, or None: it ran with a new input that CELL has passed without, whatever it passed with
        since, and none of its inputs there has changed again."""
        for r in self.speaking(cell, keys):
            old = [p for p in self.passes(cell) if when(p) < when(r)]
            if all(value(r, k) in (None,) + ab for k, ab in moved.items()) \
                    and any(value(r, k) in ab[1:] and any(value(p, k) not in ab[1:] for p in old) for k, ab in moved.items()):
                return r
        return None

    def lacking(self, vouchers, seen=None):
        """({cell: the PASS by which it vouches, which only a FAIL that no run of it here answers may still keep from it},
        [(cell, why it doesn't, voucher)]).  SEEN {cell: (verdict, its row's id)}, what didn't pass in the run that has just ended, only
        takes away: such a cell vouches for nothing, and a mate's FAIL whose row isn't here yet had the change."""
        got, no, seen = {}, [], seen or {}

        def said(r):
            return f"{r['verdict']} {r.get('id')}"
        for vo in vouchers:
            for cell, keys in (vo.cells or {}).items():
                here, bad = self.open_fails(cell, keys) if keys else [], self.speaking(cell, keys, vo.want)
                r = None if here else next((r for r in self.passes(cell) if (not vo.at_key or r.get("key") in keys.values())
                                            and has(r, vo.want) and (vo.mates is None or self.made(cell, vo.moved, r))), None)
                if r is not None:
                    got[cell] = r
                if here or bad:
                    no.append((cell, said(here[0]) if here else f"{said(bad[0])} on {bad[0]['host']}, which no run here answers", vo))
                elif r is None or cell in seen:
                    no.append((cell, "no PASS that counts with it" if r is None else f"{seen[cell][0]} in this run", vo))
            for cell, keys in (vo.mates or {}).items():
                r, (verdict, rid) = self.against(cell, keys, vo.moved), seen.get(cell, (None, None))
                if r is not None:
                    no.append((cell, said(r), vo))
                elif verdict in FAILS and all(x.get("id") != rid for x in self.by_cell.get(cell, ())):
                    no.append((cell, f"{verdict} in this run", vo))
        return got, no
