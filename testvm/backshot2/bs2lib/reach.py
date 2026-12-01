"""bs2lib/reach.py: how bs2 and bs2all reach a farm host by ssh through a LAN blip
(bs2all-20261128-101037 O3-ssh: chopin.local unresolved for 8 minutes in an avahi
name conflict; a Mac->cinqcent path stalled about 15 minutes; ssh resets mid-corpus).

- KEEPALIVE: every harness ssh's ServerAlive options: a stalled path is noticed and
  the session kept alive through a blip of up to 3 minutes, instead of hanging until
  the TCP stack gives up.
- dest(): the ssh arguments for a host: its name (USER@NAME.local), or, when that name
  doesn't resolve and the host table's row has an `ip`, hosts.py ssh_fallback()'s
  (-o HostKeyAlias=NAME.local USER@IP).  The lookup is made before ssh runs, so a
  command never runs twice.  Nothing about the hosts' own network is changed.

Run as a script (bs2all, bash): reach.py HOST|USER@HOST prints dest()'s arguments
one a line, the host table being BKO_HOSTS_JSON or testvm/hosts.json (hosts.py).
Stdlib only.
"""

import importlib.util
import os
import socket
import sys
import threading

KEEPALIVE = ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=6"]
# Seconds a name's lookup may take (an mDNS name that doesn't answer takes about 5).
LOOKUP_S = 8


def resolves(name, timeout=LOOKUP_S, lookup=None):
    """NAME resolves (LOOKUP, default socket.getaddrinfo) within TIMEOUT seconds."""
    lookup = lookup or socket.getaddrinfo
    out = []

    def one():
        try:
            out.append(bool(lookup(name, 22, type=socket.SOCK_STREAM)))
        except (OSError, UnicodeError):
            out.append(False)

    t = threading.Thread(target=one, daemon=True)
    t.start()
    t.join(timeout)
    return bool(out and out[0])


def dest(ssh, fallback):
    """The ssh arguments for the destination SSH (USER@NAME): [SSH], or FALLBACK
    (ssh_fallback()'s, None for a row with no ip) when NAME doesn't resolve."""
    if not fallback:
        return [ssh]
    return [ssh] if resolves(ssh.rsplit("@", 1)[-1]) else list(fallback)


def _hosts_table():
    p = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "test2", "t2lib", "hosts.py")
    spec = importlib.util.spec_from_file_location("bs2_reach_hosts", p)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def main(argv):
    if len(argv) != 1:
        print("usage: reach.py HOST|USER@HOST", file=sys.stderr)
        return 2
    t = argv[0]
    ssh, fb = t, None
    try:
        H = _hosts_table()
        name = H.short(t.rsplit("@", 1)[-1])
        if "@" not in t:
            ssh = H.ssh(name)
        fb = H.ssh_fallback(name)
    except Exception:   # (a host not in the table, or the table unreadable: by the name given)
        pass
    print("\n".join(dest(ssh, fb)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
