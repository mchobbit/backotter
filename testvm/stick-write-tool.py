#!/usr/bin/env python3
"""stick-write-tool.py: virtual USB sticks and typing, for testvm/stick-write-check.sh
and testvm/stick-update-check.py.

  plug SOCK NAME FILE [--serial S] [--speed N] [--block N] [--read-only] [--fixed]
                              FILE as a USB stick in the running guest.  --speed: N bytes a second,
                              reading and writing together.  --fixed: it doesn't call itself
                              removable, as a USB hard disk
  unplug SOCK NAME            pulled out, whatever the guest does with it
  typed SOCK LOG SECONDS STEP... -- COMMAND...
                              runs COMMAND, does each STEP in turn, and ends with COMMAND's status.
                              LOG gets what it prints.  124: not done in SECONDS.  125: it ended
                              before the last step
  oldid STICK IMAGE           STICK, a copy of IMAGE, gets another image's ID, in its marker too
  state STICK IMAGE           what STICK holds: `zeros` (its first 4 KiB are), `image` (IMAGE, but
                              for partition 3), else `other`
  tail STICK IMAGE            exit 0: no byte but zero in STICK's last MiB, after IMAGE's end

A STEP: say:TEXT (waits until COMMAND prints TEXT), type:TEXT (\\n, \\3), secret:TEXT (the same, and LOG
doesn't get TEXT), wrote:NAME:N and read:NAME:N (waits until the guest has written or read N bytes on stick
NAME since the start), next-wrote:NAME:N, next-read:NAME:N and next-writes:NAME:N (the same since this step
began; the last counts writes, not bytes), limit:NAME:KEY=N,... (from now on, QEMU's limits for the stick:
bps-total, iops-write, iops-read; 0: none), sleep:SECONDS, run:COMMAND (on this host, by sh), end: (COMMAND is
left to itself and killed; status 0).

SOCK: QEMU's -qmp unix:SOCK,server=on,wait=off, with -device qemu-xhci,id=usb.  A stick is always a
plain file: anything else is refused, so no disk of this host can be given to a guest by mistake.
"""

import argparse
import importlib.util
import json
import os
import re
import stat
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CHUNK = 1 << 20


def load(name, *path):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, *path))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


qmp = load("bs2_qmp", "backshot2", "bs2-qmp.py")


def plain(path):
    """PATH, when it is a plain file and no link; else the end."""
    if not stat.S_ISREG(os.lstat(path).st_mode):
        sys.exit(f"stick-write-tool: {path} isn't a plain file: never used as a stick")
    return os.path.abspath(path)


# ---- The stick in the guest ----

def plug(q, name, path, a):
    limits = {"qom-type": "throttle-group", "id": name + "-speed", "limits": {"bps-total": a.speed}}
    q.cmd("object-add", **limits)
    q.cmd("blockdev-add", **{"driver": "throttle", "node-name": name, "throttle-group": name + "-speed", "read-only": a.read_only,
                             "file": {"driver": "file", "filename": path, "read-only": a.read_only}})
    dev = {"driver": "usb-storage", "id": name + "-dev", "drive": name, "bus": "usb.0", "removable": not a.fixed,
           "logical_block_size": a.block, "physical_block_size": a.block}
    if a.serial:
        dev["serial"] = a.serial
    q.cmd("device_add", **dev)


def unplug(q, name):
    qmp.unplug(q, 20, [name + "-dev"])
    end = time.time() + 20
    while True:   # (its last requests may still be under way)
        try:
            q.cmd("blockdev-del", **{"node-name": name})
            break
        except qmp.Fail:
            if time.time() > end:
                raise
            time.sleep(0.2)
    q.cmd("object-del", id=name + "-speed")


def limit(q, name, words):
    """Stick NAME's limits from now on, as `limit:` has them.  Those not named stay."""
    limits = {k: int(n) for k, _, n in (w.partition("=") for w in words.split(","))}
    q.cmd("qom-set", path=f"/objects/{name}-speed", property="limits", value=limits)


def moved(q, name):
    """The bytes that the guest has written and read on stick NAME, and its writes; None when it isn't plugged in."""
    for d in q.cmd("query-blockstats"):
        if d.get("node-name") == name or f"/{name}-dev" in d.get("qdev", ""):
            return {"wrote": d["stats"]["wr_bytes"], "read": d["stats"]["rd_bytes"], "writes": d["stats"]["wr_operations"]}
    return None


def ask(sock, work):
    """WORK with a connection of its own: QEMU serves one at a time."""
    q = qmp.QMP(sock)
    try:
        return work(q)
    finally:
        q.r.close()
        q.s.close()


# ---- Typing ----

class Output:
    """What COMMAND prints, read in a thread and put into LOG as it comes."""

    def __init__(self, pipe, log):
        self.text, self.at, self.done = "", 0, False
        self.thread = threading.Thread(target=self.follow, args=(pipe, log), daemon=True)
        self.thread.start()

    def follow(self, pipe, log):
        while data := os.read(pipe.fileno(), 65536):
            data = data.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
            log.write(data)
            log.flush()
            self.text += data.decode(errors="replace")
        self.done = True

    def has(self, want):
        at = self.text.find(want, self.at)
        if at >= 0:
            self.at = at + len(want)
        return at >= 0


def typed(sock, log, seconds, steps, command):
    end = time.monotonic() + seconds
    names = {s.split(":")[1] for s in steps if s.startswith(("wrote:", "read:"))}
    base = {n: ask(sock, lambda q, n=n: moved(q, n)) for n in names}
    p = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
    out = Output(p.stdout, log)

    def until(true, step):
        while not true():
            if time.monotonic() > end:
                p.kill()
                note(f"not in {seconds:g} s: {step}")
                sys.exit(124)
            if out.done and p.poll() is not None and not true():
                note(f"it ended (status {p.returncode}) before: {step}")
                sys.exit(125)
            time.sleep(0.05)

    def note(text):
        log.write(f"\n[{text}]\n".encode())
        log.flush()

    for step in steps:
        what, _, rest = step.partition(":")
        if what == "say":
            until(lambda: out.has(rest), step)
        elif what in ("type", "secret"):
            try:
                p.stdin.write(rest.replace("\\n", "\n").replace("\\3", "\x03").encode())
            except BrokenPipeError:
                until(lambda: False, step)
        elif what in ("wrote", "read"):
            name, n = rest.split(":")

            def enough():
                now = ask(sock, lambda q: moved(q, name))
                return now is not None and now[what] - base[name][what] >= int(n)
            until(enough, step)
        elif what in ("next-wrote", "next-read", "next-writes"):
            name, n = rest.split(":")
            key = what.removeprefix("next-")
            was = ask(sock, lambda q: moved(q, name))

            def more():
                now = ask(sock, lambda q: moved(q, name))
                return now is not None and now[key] - was[key] >= int(n)
            until(more, step)
        elif what == "limit":
            name, _, words = rest.partition(":")
            ask(sock, lambda q: limit(q, name, words))
        elif what == "sleep":
            time.sleep(float(rest))
        elif what == "run":
            r = subprocess.run(["/bin/sh", "-c", rest], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
            note(f"{rest}: {r.returncode} {(r.stdout + r.stderr).strip()}")
            if r.returncode:
                p.kill()
                sys.exit(126)
        elif what == "end":
            p.kill()
            p.wait()
            return 0
        else:
            p.kill()
            sys.exit(f"stick-write-tool: no such step: {step}")
        if what != "say":
            note({"run": "done", "secret": "typed a secret"}.get(what, step))
    while p.poll() is None:
        if time.monotonic() > end:
            p.kill()
            note(f"no end in {seconds:g} s")
            return 124
        time.sleep(0.05)
    out.thread.join(10)
    return p.returncode


# ---- What a stick holds ----

def config_part(image):
    """(offset, bytes) of IMAGE's partition 3."""
    first, n = load("img_gpt", "..", "stick", "img_gpt.py").part(image, 3)
    return first * 512, n * 512


def state(stick, image):
    size = os.path.getsize(image)
    with open(stick, "rb") as s, open(image, "rb") as i:
        if s.read(4096).count(0) == 4096:
            return "zeros"
        s.seek(0)
        at, n = config_part(image)
        for start, end in ((0, at), (at + n, size)):
            s.seek(start)
            i.seek(start)
            while start < end:
                k = min(CHUNK, end - start)
                if s.read(k) != i.read(k):
                    return "other"
                start += k
    return "image"


def empty_tail(stick, image):
    size, end = os.path.getsize(stick), os.path.getsize(image)
    with open(stick, "rb") as s:
        s.seek(max(end, size - CHUNK))
        rest = s.read()
    return rest.count(0) == len(rest)


def oldid(stick, image):
    """An image's ID is the same text in its marker (ISO 9660) and in stick.json (partition 3)."""
    at, n = config_part(image)
    with open(image, "rb") as f:
        f.seek(at)
        config = f.read(n)
    ids = set(re.findall(rb'"image_id": *"([0-9a-f-]{36})"', config))
    if len(ids) != 1:
        sys.exit(f"stick-write-tool: {len(ids)} image IDs in partition 3 of {image}")
    was = ids.pop()
    new = was[:-4] + (b"0000" if was[-4:] != b"0000" else b"1111")
    found, start, over = 0, 0, len(was) - 1
    with open(plain(stick), "r+b") as f:
        while True:
            f.seek(start)
            data = f.read(8 * CHUNK)
            if len(data) <= over:
                break
            k = data.find(was)
            while k >= 0:
                f.seek(start + k)
                f.write(new)
                found += 1
                k = data.find(was, k + 1)
            start += len(data) - over
    if found < 2:
        sys.exit(f"stick-write-tool: the image ID is {found} times in {stick}")
    print(new.decode())


def main(argv):
    if argv[:1] == ["typed"]:
        steps, _, command = argv[4:], None, []
        if "--" in steps:
            k = steps.index("--")
            steps, command = steps[:k], steps[k + 1:]
        if not command:
            print(__doc__, file=sys.stderr)
            return 2
        with open(argv[2], "ab") as log:
            return typed(argv[1], log, float(argv[3]), steps, command)
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="what", required=True)
    for word, names in (("plug", "sock name file"), ("unplug", "sock name"), ("state", "stick image"),
                        ("tail", "stick image"), ("oldid", "stick image")):
        s = sub.add_parser(word)
        for n in names.split():
            s.add_argument(n)
        if word == "plug":
            s.add_argument("--serial")
            s.add_argument("--speed", type=int, default=0)
            s.add_argument("--block", type=int, default=512)
            s.add_argument("--read-only", action="store_true")
            s.add_argument("--fixed", action="store_true")
    a = ap.parse_args(argv)
    if a.what == "state":
        print(state(a.stick, a.image))
    elif a.what == "tail":
        return 0 if empty_tail(a.stick, a.image) else 1
    elif a.what == "oldid":
        oldid(a.stick, a.image)
    else:
        try:
            if a.what == "plug":
                path = plain(a.file)
                ask(a.sock, lambda q: plug(q, a.name, path, a))
            else:
                ask(a.sock, lambda q: unplug(q, a.name))
        except (qmp.Fail, OSError) as e:
            print(f"stick-write-tool: {a.what} {a.name}: {e}", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
