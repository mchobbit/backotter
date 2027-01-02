"""The picker: which guests a night updates and tests.  Pure: no file, no host, no clock of its own.

    Guest(name, ...)                     one guest: its cells and their minutes, its update, its marks
    World(guests, gate, img, ...)        what nolib/data.py read
    pick(world, now) -> Night            one night
    nights(world, now, n) -> [Night]     that night and the next ones, each as if the one before had run

The rules (docs/design/nightly-rotation.md section 9):
  Share     one seventh of every runnable guest's minutes: its GuestTest2, SticTest2 and HoltTest2
            cells, variants too, and its update.  Guests are taken until the share is reached, so
            seven nights cover them all.
  Order     the guest with the cell tested longest ago first (never tested: first of all).  A test
            counts whatever its verdict, so a guest that fails, or waits for its log lines, goes to
            the back like the rest.  A cell that two nights in a row planned and couldn't run
            counts as tested too (data.attempts).
  Return    a guest that a night had within RETURN_S, and some of whose cells didn't run then, comes back
            for those cells only.
  Moved up  a guest whose failure may be fixed, or whose own files changed (moved.py), is added to the
            share, never in its place, up to MOVED_PART of it (one at least): so no guest starves.
  Mix       a BSD or illumos guest and an encrypted one every night: added when the share has none.
  Extras    once a cycle the night with the fewest minutes also takes the GateTest2 cells that are
            due, the ImgTest2 cells that are due, and HoltTest2's +rescue cells that can run.  Each
            of the three has its own week, and only NightOtter's own runs of it count.
"""

import copy

from . import CYCLE_DAYS as CYCLE, DAY

MOVED_PART = 0.25
RETURN_S = 2.5 * DAY
STALE_S = 5 * DAY
EXTRAS_MIN_S = 4 * DAY - DAY / 4     # extras: from the fourth night after the last ones
GROUPS = ("gate", "img", "rescue")
UPDATE_SLOTS = 2                     # t2lib/guest.py UPDATE_JOBS: a round updates two guests at once, on Chopin


class Guest:
    def __init__(self, name, cells=None, update=None, can_update="no", update_why=None, last=None, bsd=False,
                 enc=False, moved=None, defaults=(), night=0):
        self.name = name
        self.cells = dict(cells or {})       # cell -> minutes, the runnable ones only
        self.update = update                 # minutes of an update, or None: never updated
        self.can_update = can_update         # yes | try (a --try PASS is due first) | no
        self.update_why = update_why
        self.last = dict(last or {})         # cell -> when it was last tested (epoch s)
        self.bsd, self.enc = bool(bsd), bool(enc)
        self.moved = moved                   # why it moves up, or None
        self.night = night                   # when a night of NightOtter last had it (epoch s), or 0
        self.defaults = tuple(defaults)      # what of its minutes is no measurement ("stic", "update"...)

    def minutes(self):
        return sum(self.cells.values()) + (self.update or 0 if self.can_update != "no" else 0)

    def oldest(self):
        """When its cell tested longest ago was tested; 0: never."""
        return min((self.last.get(c, 0) for c in self.cells), default=0)

    def newest(self):
        return max((self.last.get(c, 0) for c in self.cells), default=0)

    def left(self, now):
        """The cells to run when a night had it within RETURN_S and left some out, else None: all of them."""
        new = self.newest()
        if not self.night or now - self.night > RETURN_S:
            return None
        old = [c for c in self.cells if self.last.get(c, 0) < new - STALE_S]
        return old if old and len(old) < len(self.cells) else None


class World:
    def __init__(self, guests, gate=None, img=None, rescue=None, extras_last=None, out=None, notes=(), hosts=(), down=()):
        self.guests = {g.name: g for g in guests}
        self.gate = dict(gate or {})         # due cell -> minutes
        self.img = dict(img or {})
        self.rescue = dict(rescue or {})     # +rescue cell that can run -> minutes
        self.extras_last = dict(extras_last or {})   # group -> when a night of NightOtter last ran it
        self.out = dict(out or {})           # guest -> why none of its cells can run (held...)
        self.notes = list(notes)
        self.hosts, self.down = list(hosts), list(down)

    def extras(self, groups=GROUPS):
        return {c: m for g in groups for c, m in getattr(self, g).items()}

    def runnable(self):
        return [g for g in self.guests.values() if g.cells]

    def total(self):
        return sum(g.minutes() for g in self.runnable())


class Choice:
    """A guest of the night: its cells, why it was taken, whether it is updated."""

    def __init__(self, guest, why, cells=None):
        self.guest, self.why = guest, why
        self.last = guest.oldest()           # (as it was when the night took it)
        self.update_first = guest.can_update
        self.partial = cells is not None
        self.cells = sorted(cells if cells is not None else guest.cells)

    @property
    def name(self):
        return self.guest.name

    def can_update(self):
        return "no" if self.partial else self.update_first

    def minutes(self):
        m = sum(self.guest.cells[c] for c in self.cells)      # (a guest's minutes don't change)
        return m + ((self.guest.update or 0) if self.can_update() != "no" else 0)


class Night:
    def __init__(self, now, share, choices, extras, covered=None, runnable=None):
        self.now, self.share, self.choices, self.extras = now, share, choices, extras
        self.covered, self.runnable = covered, runnable

    def minutes(self, extras=True):
        return sum(c.minutes() for c in self.choices) + (sum(self.extras.values()) if extras else 0)

    def names(self):
        return [c.name for c in self.choices]

    def updates(self, want=("yes",)):
        return [c for c in self.choices if c.can_update() in want]

    def to_json(self):
        return {"now": self.now, "share": round(self.share, 1), "minutes": round(self.minutes(), 1),
                "guests": [{"guest": c.name, "why": c.why, "cells": c.cells, "minutes": round(c.minutes(), 1),
                            "update": c.can_update(), "update_why": c.guest.update_why, "bsd": c.guest.bsd,
                            "encrypted": c.guest.enc, "last": c.last, "defaults": list(c.guest.defaults)}
                           for c in self.choices],
                "extras": sorted(self.extras), "covered": self.covered, "runnable": self.runnable}


def _choose(world, now, limit=None):
    order = sorted(world.runnable(), key=lambda g: (g.oldest(), g.name))
    share = world.total() / CYCLE
    out, got = [], set()

    def take(g, why):
        c = Choice(g, why, g.left(now))
        out.append(c)
        got.add(g.name)
        return c.minutes()

    spent = 0.0
    for g in order:
        if spent >= share - 1e-9 or (limit and len(out) >= limit):
            break
        spent += take(g, "never tested" if not g.oldest() else "tested longest ago")
    if not limit:
        extra = 0.0
        for g in order:
            if not g.moved or g.name in got:
                continue
            if extra and extra + g.minutes() > MOVED_PART * share:
                continue
            extra += take(g, f"moved up: {g.moved}")
        for mark, text in (("bsd", "a BSD or illumos guest every night"), ("enc", "an encrypted guest every night")):
            if not any(getattr(c.guest, mark) for c in out):
                g = next((g for g in order if getattr(g, mark) and g.name not in got), None)
                if g is not None:
                    take(g, text)
    return share, out


def _extras_tonight(world, now, limit):
    """The groups of extras that go with this night."""
    return [] if limit else [g for g in GROUPS if getattr(world, g) and _group_tonight(world, now, world.extras_last.get(g))]


def _group_tonight(world, now, last):
    """True when a group that a night last ran at LAST goes with this one: the lightest of the nights that
    are left in the cycle since then; never run, or a cycle or more ago: now."""
    if last is None or now - last >= (CYCLE - 0.5) * DAY:
        return True
    if now - last < EXTRAS_MIN_S:
        return False
    w, t, costs = copy.deepcopy(world), now, []
    while t - last < CYCLE * DAY + DAY / 2:
        _, cs = _choose(w, t)
        costs.append(sum(c.minutes() for c in cs))
        _ran(w, cs, t)
        t += DAY
    return costs[0] <= min(costs)


def _ran(world, choices, now):
    """WORLD as it is once CHOICES were tested at NOW."""
    for c in choices:
        for cell in c.cells:
            c.guest.last[cell] = now
            world.guests[c.name].last[cell] = now
        g = world.guests[c.name]
        g.moved, g.night = None, now
        if g.can_update == "try":
            g.can_update = "yes"


def pick(world, now, limit=None):
    """The night of NOW: a Night.  LIMIT: so many guests, the first of the order, and nothing more
    (a trial evening)."""
    share, choices = _choose(world, now, limit)
    extras = world.extras(_extras_tonight(world, now, limit))
    run = world.runnable()
    names = {c.name for c in choices}
    covered = sum(1 for g in run if g.name in names or (g.oldest() and now - g.oldest() < (CYCLE - 0.5) * DAY))
    return Night(now, share, choices, extras, covered, len(run))


def nights(world, now, n, limit=None):
    """N nights from NOW, each picked as if the nights before it had run and nothing else had."""
    w, out = copy.deepcopy(world), []
    for k in range(n):
        t = now + k * DAY
        nt = pick(w, t, limit)
        _ran(w, nt.choices, t)
        nt.choices = copy.deepcopy(nt.choices)
        for group in GROUPS:
            if set(getattr(w, group)) & set(nt.extras):
                setattr(w, group, {})
                w.extras_last[group] = t
        out.append(nt)
    return out


def pack(walls, slots=UPDATE_SLOTS):
    """The wall time (the jobs' unit) of WALLS in SLOTS, longest first."""
    ends = [0.0] * slots
    for w in sorted(walls, reverse=True):
        ends[ends.index(min(ends))] += w
    return max(ends)


def fit_updates(choices, room):
    """([choice], [choice]): the guests whose updates end within ROOM minutes, and the rest.  The night's
    own order decides which."""
    yes, no = [], []
    for c in choices:
        if pack([x.guest.update or 0 for x in yes] + [c.guest.update or 0]) <= room:
            yes.append(c)
        else:
            no.append(c)
    return yes, no
