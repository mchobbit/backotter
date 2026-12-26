#!/usr/bin/env python3
"""BB4's proof, bko-rescue's half (docs/design/bko-backup.md, build steps;
store_scan.rs runs it): the real bko-rescue, on a pty (testvm/rescue's
drive.py), with no stick (the fake bko-holt's stick-missing scenario),
finds the store store.rs wrote through its scan, `bko-store scan --json`,
the real bko-store, which a wrapper first on PATH runs with --no-mount
(a shared test host's other disks are never mounted) and whose `release`
it answers itself (nothing was mounted).  Then the password opens the
machine's repository through the real rustic-bko, and Which backup? lists
the machine's backups.

    rescue_found.py BKO_RESCUE RUSTIC_BKO BKO_STORE PASSWORD_FILE TOP HOST SIZE_BYTES WORK

Exit 0 when every check passes.  Python's stdlib only.
"""

import os
import shlex
import signal
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
RESCUE_TESTS = os.path.join(HERE, "..", "..", "testvm", "rescue")
sys.path.insert(0, RESCUE_TESTS)
import drive  # noqa: E402
import screen  # noqa: E402

FAILS = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        FAILS.append(what)
    return ok


def main():
    rescue, rustic, bko_store, pw_file, top, host, size, work = sys.argv[1:9]
    os.makedirs(work, mode=0o700, exist_ok=True)
    bin_dir = os.path.join(work, "bin")
    os.makedirs(bin_dir, mode=0o700, exist_ok=True)
    calls = os.path.join(work, "bko-store.calls")
    wrapper = os.path.join(bin_dir, "bko-store")
    with open(wrapper, "w") as f:
        f.write("#!/bin/sh\n"
                "echo \"$*\" >>%s\n"
                "case $1 in\n"
                "scan) shift; exec python3 -I %s scan --no-mount \"$@\" ;;\n"
                "release) exit 0 ;;\n"
                "esac\n"
                "exec python3 -I %s \"$@\"\n" % (shlex.quote(calls), shlex.quote(bko_store), shlex.quote(bko_store)))
    os.chmod(wrapper, 0o755)
    run_dir = os.path.join(work, "run")
    holt_run = os.path.join(work, "holt-run")
    os.makedirs(holt_run, mode=0o700, exist_ok=True)
    env = {
        "TERM": "xterm",
        "BKO_RESCUE_RUN_DIR": run_dir,
        "BKO_RESCUE_ASSUME_REACHABLE": "1",
        "FAKE_BKO_HOLT_SCENARIO": os.path.join(RESCUE_TESTS, "scenarios", "stick-missing"),
        "FAKE_BKO_HOLT_LOG": os.path.join(work, "fake.log"),
        "FAKE_BKO_HOLT_REMOVE_SECS": "120",
        "FAKE_BKO_HOLT_RUN_DIR": holt_run,
        "PATH": ":".join([bin_dir, os.path.join(RESCUE_TESTS, "fake-ssh"), "/usr/bin", "/bin"]),
    }
    holt = os.path.join(RESCUE_TESTS, "fake-bko-holt")
    d = drive.Drive(rescue, ["--holt", holt, "--rustic", rustic], 24, 80, env, timeout=60)

    def text():
        # The screen's characters, not its attribute map.
        return "\n".join(d.dump().splitlines()[:24])

    def says(phrase):
        t = d.dump() if d.plain else "".join(" " if c in screen.BOX else c for c in d.screen.text())
        return " ".join(phrase.split()) in " ".join(t.split())

    try:
        d.wait("Where is the backup?")
        print(text())
        check(says("disk: backups of %s" % host), "the found list: a row for the store, \"backups of %s\"" % host)
        check(says("(*)"), "the found list: its row chosen")
        d.keys("Enter")
        d.wait("The backup password")
        check(says("kept in this folder:"), "the password screen: the store's folder said")
        with open(pw_file) as f:
            d.type(f.read())
        d.keys("Enter")
        d.wait("Which backup?")
        print(text())
        check(says("%s's backups, newest first:" % host), "Which backup?: the machine's backups, from its repository")
    except drive.Failed as e:
        check(False, "bko-rescue: %s" % e)
        print(text())
    d.signal(signal.SIGTERM)
    code = d.exit(10)
    check(code == 143, "bko-rescue ended by SIGTERM (%s: %s)" % (code, d.err.strip()[-300:]))
    d.close()
    try:
        with open(calls) as f:
            got = [l.strip() for l in f if l.strip()]
    except FileNotFoundError:
        got = []
    check("scan --json" in got, "bko-rescue ran bko-store scan --json (%s)" % got)
    left = [n for n in os.listdir(run_dir) if n != "reports"] if os.path.isdir(run_dir) else []
    check(left == [], "the session's directory removed (%s)" % left)
    print("%d failed" % len(FAILS))
    return 1 if FAILS else 0


if __name__ == "__main__":
    sys.exit(main())
