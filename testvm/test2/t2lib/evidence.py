"""What the ledger must say before a cell that ran nothing gets a PASS row, and when a FAIL is open: the one
rule (README, "How a plan decides").  plan.py asks it what is due, run.derived_rows what may be written.  No I/O."""

from . import copies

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


def value(r, k):
    return ((r.get("inputs") or {}).get(k[0]) or {}).get(k[1])


def has(r, want):
    """Whether R's inputs are WANT's, {(group, name): value}, None for one it hasn't (a #digest R doesn't record is not asked)."""
    return all(value(r, k) == x or "#" in k[1] and value(r, k) is None for k, x in want.items())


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
    the cell's own at any key (plan.own_fail); ANY_KEY(cell): whether such a FAIL stands there whatever changed since."""

    def __init__(self, by_cell, valid, own_fail, any_key=lambda c: c.split(":", 1)[0] in OWN_FAILS):
        self.by_cell, self.valid, self.own_fail, self.any_key = by_cell, valid, own_fail, any_key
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
                   for k, (a, b) in moved.items() if (a is None) != (b is None) and "#" not in k[1])

    def standing(self, cell, keys):
        """(CELL's rows that decide at KEYS {host: key}, its open FAILs), newest first and by key.

        A FAIL is open while it is the newest result at one of KEYS (R4 is per key: a PASS at the other host's says nothing
        of this one's), or newer than the last PASS at that PASS's key.  A SticTest or HoltTest guest's, and a gate layer's
        that one host of a class runs, is at any key until a run of the cell's own passes: a class or carried PASS ran
        nothing here, and a PASS of its own from before the FAIL answers it only at the key that the FAIL's host has now (the
        change that failed there is gone again).  own_fail says which FAILs count at their own key alone."""
        rows = [r for r in self.rows(cell)[0] if r.get("kind") in DECISIVE_KINDS and r.get("verdict") in DECISIVE_VERDICTS]
        at, since = [r for r in rows if r.get("key") in set(keys.values())], []
        P = next((r for r in self.rows(cell)[0] if r.get("verdict") == "PASS"), None)

        def mine(r):
            return self.valid(r)[1] and self.own_fail(cell, r)
        if P is not None:
            own, ak = next(iter(self.passes(cell)), None), self.any_key(cell)
            since = [r for r in rows if r["verdict"] in FAILS and (
                r.get("key") == P.get("key") and when(r) > when(P) or ak and (own is None or when(r) > when(own)) and mine(r))]
        if since and cell.split(":", 1)[0] in OWN_FAILS:
            at = [r for r in at if r.get("kind") == "run"]
            newest = {}
            for r in at:
                newest.setdefault(r.get("key"), r)
            left = [r for r in since if mine(r) and keys.get(r.get("host")) not in newest]
            if left and all(r["verdict"] == "PASS" for r in newest.values()):
                return [], left
        if not at:
            return [], since
        newest = {}
        for r in at:
            newest.setdefault(r.get("key"), r)
        return at, [newest[k] for k in sorted(newest) if newest[k]["verdict"] in FAILS]

    def open_fails(self, cell, keys):
        return self.standing(cell, keys)[1]

    def against(self, cell, keys, moved):
        """An open FAIL of CELL's own that speaks against the change MOVED {(group, name): (old, new, what is the same as
        new)} of a class mate's, or None: it ran with a new input that CELL has passed without, whatever it passed with
        since, and none of its inputs there has changed again."""
        for r in self.open_fails(cell, keys):
            old = [p for p in self.passes(cell) if when(p) < when(r)]
            if self.valid(r)[1] and self.own_fail(cell, r) and all(value(r, k) in (None,) + ab for k, ab in moved.items()) \
                    and any(value(r, k) in ab[1:] and any(value(p, k) not in ab[1:] for p in old) for k, ab in moved.items()):
                return r
        return None

    def lacking(self, vouchers):
        """({cell: the PASS by which it vouches}, [(cell, why it doesn't, voucher)])."""
        got, no = {}, []
        for vo in vouchers:
            for cell, keys in (vo.cells or {}).items():
                bad = self.open_fails(cell, keys)
                r = None if bad else next((r for r in self.passes(cell) if (not vo.at_key or r.get("key") in keys.values())
                                           and has(r, vo.want) and (vo.mates is None or self.made(cell, vo.moved, r))), None)
                if r is None:
                    no.append((cell, f"{bad[0]['verdict']} {bad[0].get('id')}" if bad else "no PASS that counts with it", vo))
                else:
                    got[cell] = r
            for cell, keys in (vo.mates or {}).items():
                r = self.against(cell, keys, vo.moved)
                if r is not None:
                    no.append((cell, f"{r['verdict']} {r.get('id')}", vo))
        return got, no
