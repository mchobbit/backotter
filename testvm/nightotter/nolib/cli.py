"""The command line of nightotter (its docstring is the usage)."""

import json
import sys
import time

from . import CYCLE_DAYS, Refused, data, pick


def _usage():
    return sys.modules["__main__"].__doc__ or "nightotter plan | run | report | status | pause | resume | skip | collect"


def take(argv, spec):
    """({option: value}, rest); SPEC: {option: takes a value}."""
    opts, rest, i = {}, [], 0
    while i < len(argv):
        a = argv[i]
        if a in spec and spec[a]:
            if i + 1 >= len(argv):
                raise Refused(f"{a} needs a value")
            opts[a] = argv[i + 1]
            i += 1
        elif a in spec:
            opts[a] = True
        elif a.startswith("-"):
            raise Refused(f"no option {a}")
        else:
            rest.append(a)
        i += 1
    return opts, rest


def number(opts, name):
    if name not in opts:
        return None
    if not str(opts[name]).isdigit() or not int(opts[name]):
        raise Refused(f"{name} takes a number from 1 up")
    return int(opts[name])


def ago(t, now):
    return "never" if not t else f"{max(0, int((now - t) // 86400))} d ago"


def night_lines(nt, world, n):
    """One night of a plan, as text."""
    day = time.strftime("%a %Y-%m-%d", time.localtime(nt.now))
    out = [f"night {n}, {day}: {len(nt.choices)} guests, {nt.minutes():.0f} job-minutes (the share is {nt.share:.0f})"]
    for c in nt.choices:
        marks = ", ".join(x for x in ("BSD or illumos" if c.guest.bsd else "", "encrypted" if c.guest.enc else "") if x)
        up = {"yes": "update", "try": "try, then update", "no": "no update"}[c.can_update()]
        no = c.can_update() == "no" and not c.partial and c.guest.update_why
        out.append(f"  {c.name:22} {c.minutes():5.0f} min  {up:17} {c.why}"
                   + (f" ({ago(c.last, nt.now)})" if c.why == "tested longest ago" else "")
                   + (f"; only {', '.join(c.cells)}" if c.partial else "") + (f"  [{marks}]" if marks else "")
                   + (f"; not updated: {no[:100]}" if no else ""))
    if nt.extras:
        out.append(f"  and GateTest2, ImgTest2 and +rescue, what is due: {len(nt.extras)} tests, {sum(nt.extras.values()):.0f} min")
    return out


def summary(ns, world):
    """What the nights cover together, as text."""
    want = {g.name for g in world.runnable()}
    seen = {}
    for n in ns:
        for c in n.choices:
            seen.setdefault(c.name, []).append(c)
    missing = sorted(want - set(seen))
    twice = sorted(n for n, cs in seen.items() if len(cs) > 1)
    last = {n: cs[-1] for n, cs in seen.items()}
    no = {n: str(c.guest.update_why or "no reason given").split(" (")[0][:100] for n, c in last.items() if c.can_update() == "no"}
    lines = [f"{len(ns)} night(s): {len(seen)} of {len(want)} runnable guests tested at least once"
             + (f"; not in them: {', '.join(missing)}" if missing else ""),
             f"more than once: {', '.join(twice) if twice else 'none'}",
             f"every night has a BSD or illumos guest: {'yes' if all(any(c.guest.bsd for c in n.choices) for n in ns) else 'NO'}; "
             f"an encrypted one: {'yes' if all(any(c.guest.enc for c in n.choices) for n in ns) else 'NO'}",
             "minutes a night: " + ", ".join(f"{n.minutes():.0f}" for n in ns),
             f"all the runnable guests together: {world.total():.0f} job-minutes, a seventh is {world.total() / CYCLE_DAYS:.0f}"]
    lines.append(f"updated: {len(seen) - len(no)} of the {len(seen)} guests; not updated: {len(no)}")
    lines += [f"  {len(gs)}: {w}: {', '.join(gs)}" for w, gs in
              sorted(((w, sorted(n for n in no if no[n] == w)) for w in set(no.values())), key=lambda x: (-len(x[1]), x[0]))]
    if world.out:
        lines.append(f"{len(world.out)} guest(s) can't run now: " + ", ".join(sorted(world.out)))
    if world.down:
        lines.append(f"left out, no answer: {', '.join(world.down)}")
    return lines + [f"note: {x}" for x in world.notes]


def cmd_plan(argv):
    opts, rest = take(argv, {"--nights": True, "--guests": True, "--json": False})
    if rest:
        raise Refused(f"plan takes no {rest[0]}")
    n, limit = number(opts, "--nights") or 1, number(opts, "--guests")
    now = time.time()
    w, stamps = data.read(now=now, say=lambda s: print(f"nightotter: {s}", file=sys.stderr, flush=True))
    ns = pick.nights(w, now, n, limit)
    if opts.get("--json"):
        print(json.dumps({"nights": [x.to_json() for x in ns], "stamps": stamps, "total": round(w.total(), 1),
                          "runnable": len(w.runnable()), "out": w.out, "notes": w.notes, "down": w.down}, indent=1))
        return 0
    for i, x in enumerate(ns, 1):
        print("\n".join(night_lines(x, w, i)) + "\n")
    print("\n".join(summary(ns, w)))
    return 0


def main(argv):
    from . import night
    cmds = {"plan": cmd_plan, **night.COMMANDS}
    if not argv or argv[0] in ("-h", "--help", "help"):
        print(_usage())
        return 0 if argv else 2
    if argv[0] not in cmds:
        print(f"nightotter: no command {argv[0]}\n{_usage()}", file=sys.stderr)
        return 2
    try:
        return cmds[argv[0]](argv[1:])
    except Refused as e:
        print(f"nightotter: {e}", file=sys.stderr)
        return 2
