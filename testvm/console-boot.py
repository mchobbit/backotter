#!/usr/bin/env python3
"""Run a QEMU command whose serial console is its stdin and stdout
(-serial stdio), log the console to LOG, and type the passphrase in
PASSPHRASE_FILE (without its final newline) at each prompt for it: Debian's
"Please unlock disk NAME:" from cryptsetup-initramfs, FreeBSD's loader's
"GELI Passphrase for DEVICE " and loader.lua's "GELI Passphrase: " (with
geom_eli_passphrase_prompt, the boot-pool layout), OpenBSD's boot loader's
"Passphrase: "
(softraid CRYPTO) at the start of a line, "Enter passphrase", or
systemd-cryptsetup's "Please enter recovery key for disk NAME:" (GNOME OS
51's root, its TPM2 token unsealed by nothing on a new machine).  It types
one key at a time, and one Enter more when typing got no output for 30 s.
Exits with the command's status.

Usage: console-boot.py LOG PASSPHRASE_FILE -- COMMAND ARGS...
"""
import os
import re
import signal
import subprocess
import sys
import threading
import time

PROMPT = re.compile(rb"(?i)(please unlock disk [^\n]*:|geli passphrase for \S+|geli passphrase:|(?:^|\n)passphrase:|enter passphrase[^\n]*|enter recovery key for disk [^\n]*)\s*$")
# t2-only: mx254luks
# cryptsetup's decrypt_keyctl, crypttab's keyscript of MX Linux with two LUKS volumes, asks in
# the initramfs in words of its own: "Caching passphrase for NAME: " (docs/design/mx.md,
# "HoltTest").  No registered guest asks so, and this block keys no cell of theirs; once one
# does, its two marker lines have to go.
PROMPT = re.compile(PROMPT.pattern + rb"|caching passphrase for [^\n]*:\s*$")
# t2-only-end
# The FreeBSD kernel's GELI prompt (a root provider not unlocked by the
# loader).  It comes out while devices are still attaching, other lines after
# it, and uart0 attaching after it reset the port: keys typed at once were
# lost there and the key came out wrong (freebsd15-geli-bootpool, HoltTest1
# c1r3, 2026-12-15).  It is waited for anywhere since the last typing, and
# typed once the console has been quiet for KERNEL_SETTLE_S.
KERNEL_PROMPT = re.compile(rb"(?i)enter passphrase for [a-z]+\d+[a-z0-9.]*:")
TRIES_LEFT = re.compile(rb"(?i)tries left: (\d+)")
ANSI = re.compile(rb"\x1b\[[0-9;?]*[A-Za-z]")
NUDGE_S = 30
GUARD_S = 5             # a prompt within this of typing may be the same one
SETTLE_S = 1            # typing waits this long after a prompt
KERNEL_SETTLE_S = 3     # ... and the kernel's, for this long a quiet console
KERNEL_WAIT_S = 20      # ... but no longer than this after its prompt
RETYPES = 2             # prompts again within the guard typed at, at most
TICK_S = 0.2


def main() -> int:
    if len(sys.argv) < 5 or sys.argv[3] != "--":
        sys.exit(__doc__.strip().splitlines()[-1])
    log_path, key_path, cmd = sys.argv[1], sys.argv[2], sys.argv[4:]
    with open(key_path, "rb") as f:
        key = f.read().rstrip(b"\n")
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    # Stopped (timeout(1), vm_halt): the command too, with TERM, which
    # vm-run passes on to its QEMU, and KILL if it is still there after
    # 60 s.  The main thread's wait below reaps it (a wait in the handler
    # would block on that one's lock).
    stopped = []
    def stop(*_):
        stopped.append(True)
        proc.terminate()
        threading.Timer(60, proc.kill).start()
    signal.signal(signal.SIGTERM, stop)

    # Keys typed into a BIOS loader can still be lost (the keyboard buffer
    # takes 15; a host too busy to run the guest for a while hands it a
    # burst): when typing got no output at all for NUDGE_S, one Enter more,
    # so that a loader still waiting at the prompt takes what it has, finds
    # it wrong and asks again, and the passphrase is typed again.  (FreeBSD's
    # loader prints "Calculating GELI Decryption Key" at once.)
    lock = threading.Lock()     # the guest's stdin
    st = threading.Lock()       # s, below
    # at: when the passphrase was last typed with no output since; last:
    # when it was last typed at all, forgotten by a nudge, whose prompt is
    # new; out: the last output; buf: the console (escapes out) since the
    # last typing; pending: when a prompt was seen in it, kernel: whether it
    # is the kernel's, guarded: whether it was seen within GUARD_S of typing.
    # A guarded prompt is typed at only if it is still the console's last
    # word after the guard (the kernel's: still there) and RETYPES allows:
    # GELI's "Wrong key ... Tries left: 2." and its prompt again came within
    # the guard, and nothing more after them (c1r3, above).
    s = {"at": None, "last": 0.0, "nudges": 0, "out": time.monotonic(),
         "buf": b"", "pending": None, "kernel": False, "guarded": False,
         "retypes": 0}

    def send(data: bytes, gap: float) -> bool:
        try:
            with lock:
                for b in data:
                    proc.stdin.write(bytes([b]))
                    proc.stdin.flush()
                    time.sleep(gap)
        except OSError:
            return False
        return True

    def due(now: float) -> bool:
        """Whether the pending prompt is to be typed at now (s held)."""
        since = s["pending"]
        if since is None or now - s["last"] <= GUARD_S:
            return False
        text = ANSI.sub(b"", s["buf"])
        still = bool(KERNEL_PROMPT.search(text) if s["kernel"] else PROMPT.search(text))
        if s["guarded"]:
            m = TRIES_LEFT.findall(text)
            if not still or s["retypes"] >= RETYPES or (m and int(m[-1]) < 2):
                # Not typed at: an echo, or the passphrase is wrong (the last
                # try is not spent), or it was answered.  A new prompt starts
                # over (in new output: the kernel's prompt is looked for
                # anywhere in buf).
                s["pending"], s["buf"] = None, b""
                return False
        if s["kernel"]:
            return still and (now - s["out"] >= KERNEL_SETTLE_S or now - since >= KERNEL_WAIT_S)
        return now - since >= SETTLE_S

    def typer() -> None:
        while proc.poll() is None:
            time.sleep(TICK_S)
            now = time.monotonic()
            with st:
                if due(now):
                    if s["guarded"]:
                        s["retypes"] += 1
                    s["buf"], s["pending"] = b"", None
                    s["last"] = now
                    data, gap = key + b"\r", 0.05
                elif s["at"] is not None and now - s["at"] > NUDGE_S and s["nudges"] < 3:
                    s["at"], s["last"] = None, 0.0
                    s["nudges"] += 1
                    data, gap = b"\r", 0
                else:
                    continue
            # One key at a time: OpenBSD's /boot and FreeBSD's BIOS loader
            # read the BIOS keyboard buffer, which holds only 15 keys (all at
            # once, the Enter was lost there).
            if not send(data, gap):
                return
            if gap:
                with st:
                    s["at"] = s["last"] = time.monotonic()

    def console() -> None:
        with open(log_path, "wb") as log:
            while chunk := proc.stdout.read1(4096):
                log.write(chunk)
                log.flush()
                now = time.monotonic()
                with st:
                    s["at"], s["out"] = None, now
                    # The escapes come out of what was read so far, not chunk
                    # by chunk: a UART hands the console over a byte at a
                    # time, and an escape split between two reads stayed in
                    # the prompt (SeaBIOS's serial console put "GELI\e[15;04H
                    # \e[15;05HPassphrase for disk1p3: " out once, and nothing
                    # was typed).
                    s["buf"] = (s["buf"] + chunk)[-8192:]
                    if s["pending"] is None:
                        text = ANSI.sub(b"", s["buf"])
                        kernel = bool(KERNEL_PROMPT.search(text))
                        if kernel or PROMPT.search(text):
                            s["pending"], s["kernel"] = now, kernel
                            s["guarded"] = now - s["last"] <= GUARD_S

    threading.Thread(target=typer, daemon=True).start()
    t = threading.Thread(target=console, daemon=True)
    t.start()
    rc = proc.wait()
    t.join(5)
    if stopped:
        os._exit(124)       # not waiting for the KILL timer
    return rc


if __name__ == "__main__":
    sys.exit(main())
