#!/usr/bin/env python3
"""bko-rescue's side of the pipe, played from a script, for the GUI's
tests (docs/design/ui.md, "Development and tests").  Stdlib only.

    fake_rescue.py --ui=pipe --script FILE.jsonl [--log FILE]

Each line of the script is one step:

    {"send": {...}}        write this message (a line of JSON)
    {"raw": "text"}        write this line as it is (junk for fault tests)
    {"expect": {...}}      read one answer; every key given must equal its value
                           (unless the hello, the first line read is the GUI's hello
                           and is checked by the "hello" step)
    {"hello": true}        read the GUI's hello and check it
    {"read": true}         read one line, check nothing
    {"stderr": "text"}     write this to stderr
    {"sleep": MS}
    {"ticks": {"id": N, "count": C, "every_ms": E}}   C ticks, pct 0..100
    {"exit": CODE}         exit now with CODE
    {"kill": SIGNUM}       kill itself with SIGNUM
    {"eof": true}          wait for EOF on stdin

At the end of the script: wait for EOF (or a `quit`), then exit 0.  Every
line read is appended to --log, as JSON (secrets and all: this is a test
fake; the tests use a canary).  A failed expect writes
{"mismatch": ...} to the log and exits 9.
"""

import json
import os
import signal
import sys
import time


def main(argv):
    script = log = None
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--script":
            script = argv[i + 1]
            i += 1
        elif a == "--log":
            log = argv[i + 1]
            i += 1
        i += 1
    if not script:
        print("fake_rescue: --script FILE", file=sys.stderr)
        return 2
    steps = [json.loads(l) for l in open(script, encoding="utf-8") if l.strip() and not l.startswith("#")]
    out = sys.stdout.buffer
    inp = sys.stdin.buffer

    def note(obj):
        if log:
            with open(log, "a", encoding="utf-8") as f:
                f.write(json.dumps(obj, ensure_ascii=False) + "\n")

    def send_line(b):
        try:
            out.write(b + b"\n")
            out.flush()
        except BrokenPipeError:
            sys.exit(0)

    def read():
        line = inp.readline()
        if not line:
            note({"eof": True})
            return None
        msg = json.loads(line)
        note(msg)
        return msg

    for st in steps:
        if "send" in st:
            send_line(json.dumps(st["send"], ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
        elif "raw" in st:
            send_line(st["raw"].encode("utf-8", "surrogateescape"))
        elif "hello" in st:
            m = read()
            if not m or m.get("type") != "hello" or m.get("bko_rescue_ui") != 1 or m.get("program") != "bko-rescue-gui":
                note({"mismatch": "hello", "got": m})
                return 9
        elif "expect" in st:
            m = read()
            want = st["expect"]
            if m is None or any(m.get(k) != v for k, v in want.items()):
                note({"mismatch": want, "got": m})
                return 9
        elif "read" in st:
            if read() is None:
                return 0
        elif "stderr" in st:
            sys.stderr.write(st["stderr"])
            sys.stderr.flush()
        elif "sleep" in st:
            time.sleep(st["sleep"] / 1000)
        elif "ticks" in st:
            t = st["ticks"]
            n = t["count"]
            for k in range(n):
                pct = (k * 100) // max(1, n - 1)
                send_line(json.dumps({"type": "tick", "id": t["id"], "text": None, "pct": pct,
                                      "line": "%d of %d" % (k + 1, n)}).encode())
                time.sleep(t.get("every_ms", 5) / 1000)
        elif "exit" in st:
            return st["exit"]
        elif "kill" in st:
            sys.stdout.flush()
            os.kill(os.getpid(), st["kill"])
            time.sleep(5)
        elif "eof" in st:
            while read() is not None:
                pass
    while True:
        m = read()
        if m is None or m.get("answer") == "quit":
            return 0


if __name__ == "__main__":
    signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    sys.exit(main(sys.argv[1:]))
