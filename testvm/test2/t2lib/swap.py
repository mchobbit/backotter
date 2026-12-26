"""The swap rule's measure (run.HostHolds): the bytes a host swapped out to a real disk.

    CODE                    facts_host.swap_out's source: the one definition, for a script that
                            runs on a host (stic.HOST_LOAD; facts_host.py has it itself)
    CMD                     a shell command that prints it: "swap_out BYTES HOW"
    parse(text)             CMD's output -> (how, bytes), or None
    reading(d)              facts_host.swap_out's dict (JSON) -> (how, bytes), or None
    since(base, host, now)  the bytes swapped out since BASE's reading of HOST

HOW says what was counted: "disk:NAMES" the writes to those swap partitions (zram, which is
compressed RAM, left out; "disk:" when there is none), "all" every page swapped out (pswpout),
zram's too, where the disk's part can't be told.  Readings compare only when it is the same."""

import inspect
import re
import shlex

from . import facts_host

CODE = inspect.getsource(facts_host.swap_out)
CMD = "python3 -I -B -c " + shlex.quote(
    CODE + '\n_s = swap_out()\nif _s:\n    print("swap_out", _s["bytes"], _s["how"])\n')
LINE_RX = re.compile(r"^swap_out (\d+) (all|disk:\S*)$", re.M)


def parse(text):
    """CMD's line in TEXT -> (how, bytes), or None (none there, or garbled)."""
    m = LINE_RX.search(str(text or "").replace("\r", ""))
    return (m.group(2), int(m.group(1))) if m else None


def reading(d):
    """{"how", "bytes"} -> (how, bytes), or None for anything else."""
    if not isinstance(d, dict):
        return None
    how, n = d.get("how"), d.get("bytes")
    return (how, n) if isinstance(how, str) and isinstance(n, int) and not isinstance(n, bool) else None


def since(base, host, now):
    """The bytes swapped out on HOST since BASE[HOST] ([how, bytes], kept in a run's state), or
    None when NOW (a reading) is.  With no base, one of another HOW, or an older run's bare
    pswpout, NOW becomes the base: 0."""
    if now is None:
        return None
    b = base.get(host)
    if not (isinstance(b, (list, tuple)) and len(b) == 2 and b[0] == now[0] and isinstance(b[1], int)):
        b = base[host] = list(now)
    return now[1] - b[1]
