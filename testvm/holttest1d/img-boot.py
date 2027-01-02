#!/usr/bin/env python3
"""Run a rescue image under QEMU with its serial console on our stdin and stdout
(vm-run with no --serial-log: -serial stdio), log the console to LOG, and at each
BackOtter console menu pick "Shell" and start an sshd that takes the run's key.

Usage: img-boot.py LOG PLATFORM PUBKEY_FILE -- COMMAND ARGS...

HoltTest's +img variant (README; ht1.sh's HT_VARIANT=img): the image's sshd is off
and refuses root by its own config, and no key is in any image, so a per-run key is
typed here: the public half goes to /tmp/bko-k, host keys are made, and sshd starts
with command-line options, which win over the image's own settings (AllowUsers adds
up).  Nothing in the image changes.  img-boot.d/PLATFORM.json holds what differs per
system (see its "about").  The menu, the prompt, the typing rates and the
console nudge are stick/boot-test.py's, so the two can't drift apart: on NetBSD a
console quiet for QUIET_S s gets ^T (Enter while it waits for the shell's prompt;
nothing while it waits for the menu), as boot-test.py's does (the netbsd-uefi
flake: com(4) on QEMU's 16550 now and then holds the guest's output, or the rest
of a typed line, until another byte arrives).  After the lines it waits for
sshd's BKO-IMG-SSHD-n echo, so a stalled sshd line is woken there; each nudge is
a "note: " line on stderr ($log.vm-run).  It re-arms at every "Choose [1-4]: ":
a rescuer that reboots during a rebuild (Haiku's does) gets it again.  Exits with
the command's status.

An image whose console runs bko-rescue (since RT13) must have shown bko-rescue's own
screen by then: its menu alone is the fallback for one that doesn't come up.  Then no
sshd is started, so that the run FAILs (its rescuer never answers), and stderr says why:
"img-boot: console-rescue FAIL: ..." (stick/boot-test.py's check of that name, with its
rules; an image from before RT13 isn't checked, a "note: " line).
"""
import importlib.util
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.realpath(__file__))
BOOT_TEST = os.path.join(os.path.dirname(os.path.dirname(HERE)), "stick", "boot-test.py")


def load_boot_test():
    spec = importlib.util.spec_from_file_location("boot_test", BOOT_TEST)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def config(platform):
    """img-boot.d/PLATFORM.json, with its defaults filled in."""
    with open(os.path.join(HERE, "img-boot.d", platform + ".json"), encoding="utf-8") as f:
        c = json.load(f)
    return {"user": c.get("user") or "root", "extra": list(c.get("extra") or []), "rate": c.get("rate")}


def shell_lines(pubkey, cfg):
    """What is typed at the root shell, in order.  Echo goes off first (the key needn't be
    in the log), and then the system's own lines (FreeBSD's libedit must be off before a
    long one).  The key file's umask is its subshell's only: sshd and every SSH session
    it starts inherit the shell's, and a run's rebuild (grub-install, update-grub in the
    chroot) must write with the image's default, as a console user's would, not 077.
    ssh-keygen -A: the images have no host keys.  UseDNS=no: an image built before
    stick/bsd/sshd_config.backotter set it keeps FreeBSD's default, yes, and one lost PTR
    answer for 10.0.2.2 (QEMU's DNS to the host's nameserver) holds each login up 5 s."""
    return (["export TERM=dumb; stty -echo"] + list(cfg["extra"])
            + ["(umask 077; printf '%s\\n' " + shquote(pubkey) + " >/tmp/bko-k)", "ssh-keygen -A",
               "$(command -v sshd) -o AuthorizedKeysFile=/tmp/bko-k -o StrictModes=no"
               f" -o PermitRootLogin=prohibit-password -o AllowUsers={cfg['user']} -o PasswordAuthentication=no"
               " -o UseDNS=no",
               "echo BKO-IMG-SSHD-$?"])


def shquote(s):
    return "'" + s.replace("'", "'\\''") + "'"


# What the last line prints: sshd's exit status (its own echo can't match: "$?" isn't a digit).
SSHD_OK = re.compile(rb"BKO-IMG-SSHD-0\r?\n")
SSHD_BAD = re.compile(rb"BKO-IMG-SSHD-([1-9][0-9]*)")
SSHD_WAIT_S = 120.0


def expect(con, *patterns, timeout, nudge=None):
    """con.expect, with NUDGE for this wait where con is boot-test.py's Console (rescue/spike.py's
    SerialLine takes none)."""
    if nudge is not None and hasattr(con, "notes"):
        return con.expect(*patterns, timeout=timeout, nudge=nudge)
    return con.expect(*patterns, timeout=timeout)


def bootstrap(con, bt, lines, wait_prompt=30.0, wait_sshd=None, say=None, to_sh=None):
    """At a menu that has just been matched: "Shell", then, once the shell's prompt has come,
    TO_SH (boot-test.py's, for the platforms it names: from bash to the system's sh) and its
    prompt, then the lines.  With WAIT_SSHD, then sshd's BKO-IMG-SSHD-n echo, at most that many seconds
    (a NetBSD console that stalls on the sshd line is nudged awake here).  True once the last
    line is typed (and, with WAIT_SSHD, sshd started: n is 0); False when the prompt or the
    echo didn't come, or sshd failed (SAY, a callable, is told why; the next menu tries
    again); None when the menu came back while it waited for the echo (the rescuer
    rebooted: answer it at once)."""
    con.send("1\n")
    try:
        expect(con, bt.PROMPT, timeout=wait_prompt, nudge="\r")
        if to_sh:
            con.send(to_sh + "\n")
            expect(con, bt.PROMPT, timeout=wait_prompt, nudge="\r")
        for line in lines:
            con.send(line + "\n")
            time.sleep(0.2)
    except TimeoutError:
        if say:
            say(f"no shell prompt in {wait_prompt:g} s after Shell at the menu")
        return False
    if not wait_sshd:
        return True
    try:
        got = expect(con, SSHD_OK, SSHD_BAD, bt.MENU, timeout=wait_sshd)   # (the Console's own nudge)
    except TimeoutError as e:
        if say:
            say(f"no BKO-IMG-SSHD echo in {wait_sshd:g} s: {e}")
        return False
    if got == 2:
        if say:
            say("the menu came back before sshd's BKO-IMG-SSHD echo")
        return None
    if got == 1:
        if say:
            say("sshd didn't start (BKO-IMG-SSHD-n with n not 0)")
        return False
    return True


def rescue_up(con, bt, say):
    """At a menu that has just been matched: boot-test.py's console-rescue on all the console has
    said so far.  False (SAY is told why): an image that carries bko-rescue never showed it, or
    can't tell; bootstrap() is not to go on."""
    ok, why = bt.console_rescue(bt.log_contents(con.log.name))
    if ok is None:
        con.notes.append(f"console-rescue not checked: {why}")
    elif not ok:
        say(f"console-rescue FAIL: {why}; no sshd started")
    return ok is not False


def serve(con, bt, lines, out=None, to_sh=None):
    """The console's thread: at each menu, bootstrap(), its sshd echo awaited; then con.notes
    (boot-test.py's nudges) and what failed as lines on OUT (stderr: $log.vm-run under both
    ht1.sh and ht1-bsd.sh).  Returns when the command's output ends."""
    out = out or sys.stderr
    told = [0]

    def write(text):
        try:
            out.write(text)
            out.flush()
        except (OSError, ValueError):   # a log gone takes nothing from the console
            pass

    def say(text):
        write(f"img-boot: {text}\n")

    def tell():
        notes = getattr(con, "notes", [])
        write("".join(f"note: {n}\n" for n in notes[told[0]:]))
        told[0] = len(notes)

    again = False
    while True:
        try:
            if not again:
                # Never nudged: a key in the boot loader's countdown would stop it.
                expect(con, bt.MENU, timeout=3600, nudge="")
        except TimeoutError:
            continue
        except (EOFError, OSError, ValueError):
            return
        try:
            again = (rescue_up(con, bt, say)
                     and bootstrap(con, bt, lines, wait_sshd=SSHD_WAIT_S, say=say, to_sh=to_sh) is None)
        except (EOFError, OSError, ValueError):
            return
        finally:
            tell()


# t2-only: rescue
# IMG_BOOT_RELAY=PATH (HT_VARIANT=rescue, docs/design/rescue-tui.md RT14: rescue-drive.py):
# a Unix socket at PATH (mode 0600) that a client may connect to between menus.  While it is
# connected, the console is its alone, every byte both ways as it comes (still logged), and
# nothing here matches the menu; once it closes, the menus are answered again (a rescuer that
# reboots gets its sshd).  Without the variable, serve is as above.  (A t2-only block: the +img
# cells don't key it.)
RELAY_POLL_S = 0.5   # how often, between menus, the socket is looked at for a client


def relay_listener(path):
    """IMG_BOOT_RELAY's socket, PATH: a Unix socket only its owner may use, not blocking."""
    import socket
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    old = os.umask(0o177)
    try:
        s.bind(path)
    finally:
        os.umask(old)
    s.listen(1)
    s.setblocking(False)
    return s


def relay(con, client):
    """The console handed to CLIENT until it closes: every byte from the console to it (and to
    the log, as ever), every byte from it to the console, as it comes.  Nothing is matched
    meanwhile; the match buffer is emptied first, so a screen from before the client came
    isn't answered again once it has gone."""
    import select
    assert con.proc.stdout is not None and con.proc.stdin is not None
    fd = con.proc.stdout.fileno()
    con.buf = b""
    client.setblocking(True)
    try:
        while True:
            ready, _, _ = select.select([fd, client], [], [], 1.0)
            if fd in ready:
                chunk = os.read(fd, 65536)
                if not chunk:
                    raise EOFError("QEMU exited")
                con.log.write(chunk)
                con.log.flush()
                try:
                    client.sendall(chunk)
                except OSError:
                    return
            if client in ready:
                try:
                    data = client.recv(65536)
                except OSError:
                    return
                if not data:
                    return
                con.proc.stdin.write(data)
                con.proc.stdin.flush()
    finally:
        client.close()


def serve_relay(con, bt, lines, out=None, listener=None, to_sh=None):
    """serve, with LISTENER (relay_listener's) looked at between menus: a client that
    connects gets the console (relay) until it closes."""
    out = out or sys.stderr
    told = [0]

    def write(text):
        try:
            out.write(text)
            out.flush()
        except (OSError, ValueError):
            pass

    def say(text):
        write(f"img-boot: {text}\n")

    def tell():
        notes = getattr(con, "notes", [])
        write("".join(f"note: {n}\n" for n in notes[told[0]:]))
        told[0] = len(notes)

    again = False
    while True:
        try:
            if not again:
                expect(con, bt.MENU, timeout=RELAY_POLL_S, nudge="")
        except TimeoutError:
            try:
                client, _ = listener.accept()
            except BlockingIOError:
                continue
            say("a client took the console (IMG_BOOT_RELAY)")
            try:
                relay(con, client)
            except (EOFError, OSError, ValueError):
                return
            say("the client let the console go")
            continue
        except (EOFError, OSError, ValueError):
            return
        try:
            again = (rescue_up(con, bt, say)
                     and bootstrap(con, bt, lines, wait_sshd=SSHD_WAIT_S, say=say, to_sh=to_sh) is None)
        except (EOFError, OSError, ValueError):
            return
        finally:
            tell()


if os.environ.get("IMG_BOOT_RELAY"):
    _RELAY_PATH = os.environ["IMG_BOOT_RELAY"]

    def serve(con, bt, lines, out=None, to_sh=None):  # noqa: F811 (the relay's serve, IMG_BOOT_RELAY only)
        try:
            listener = relay_listener(_RELAY_PATH)
        except OSError as e:
            # (As rescue_up says it: ht1.sh's img_dead then waits no more for the rescuer.)
            print(f"img-boot: console-rescue FAIL: no socket for rescue-drive.py at {_RELAY_PATH}: {e}; no sshd started",
                  file=out or sys.stderr, flush=True)
            return None
        return serve_relay(con, bt, lines, out=out, listener=listener, to_sh=to_sh)


# t2-only-end
def main():
    if len(sys.argv) < 6 or sys.argv[4] != "--":
        sys.exit(next(x for x in __doc__.splitlines() if x.startswith("Usage:")))
    log_path, platform, key_path, cmd = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[5:]
    with open(key_path, encoding="utf-8") as f:
        pubkey = f.read().strip()
    bt = load_boot_test()
    cfg = config(platform)
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    # Stopped (vm_halt, a kill): the command too, with TERM, which vm-run passes on to
    # its QEMU, and KILL if it is still there after 60 s; main's wait reaps it.
    stopped = []

    def stop(*_):
        stopped.append(True)
        proc.terminate()
        threading.Timer(60, proc.kill).start()
    signal.signal(signal.SIGTERM, stop)

    rate = cfg["rate"] if cfg["rate"] else bt.TYPING_RATE.get(platform)
    lines = shell_lines(pubkey, cfg)
    with open(log_path, "wb") as log:
        con = bt.Console(proc, log, rate, bt.NUDGE.get(platform))
        t = threading.Thread(target=serve, args=(con, bt, lines, None, bt.TO_SH.get(platform)), daemon=True)
        t.start()
        rc = proc.wait()
        t.join(5)
    if stopped:
        os._exit(124)
    return rc


if __name__ == "__main__":
    sys.exit(main())
