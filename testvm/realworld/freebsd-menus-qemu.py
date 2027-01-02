#!/usr/bin/env python3
"""The FreeBSD rescue stick's menus around its own backups, in QEMU
(docs/design/freebsd-stick-backup.md, step 6): the loader's entry, the
console's items 5 and 6, and a restore through bko-rescue's own screens.

  freebsd-menus-qemu.py IMG BINS WORK prepare
  freebsd-menus-qemu.py IMG BINS WORK CASE...

IMG: a --test image (its first console is the serial port).  BINS: a folder
with bko-holt, bko-rescue and rustic-bko for FreeBSD.  WORK: a folder in
/mnt/bko-ram.  `prepare` makes WORK/test.img, IMG with the programs, the
console and the loader's files of this tree in it, with BackOtter's boot
screen put aside: then FreeBSD's own menu comes, with its entry for a backup
(docs/design/freebsd-stick-backup.md, "How the menu entry works").  Only the
cases row and item5 have the boot screen in its place, as a user's stick.  The guests' images
(VMS, default ~/backotter-work/vms) are only read, through overlays.

Cases (MODE: bios or uefi):
  menu:MODE      the loader's menu on the serial console: the default is the
                 rescue; U starts the backup there, once per boot
  row:MODE       the stick as users have it: BackOtter's boot screen comes, and
                 its row "Back up this PC" starts the backup on the first
                 console, once per boot, up to its password question
  item5:MODE     the same stick, whose countdown runs out: the rescue and no
                 backup.  Then the other way that the README gives:
                 bko-rescue's shell, menu, item 5
  wait:MODE      the release image's settings: BackOtter's boot screen starts
                 nothing by itself in 60 s, then Enter starts the rescue; and
                 without it, FreeBSD's menu still starts the rescue by itself
  countdown:MODE the release image's settings on a stick that BackShot1's
                 to-stick has set (bs1-to-stick's own code, on the stick's
                 file): FreeBSD reads it as meant, and it starts by itself
  screen:MODE    the same as menu with the release image's loader.conf, on the screen
                 (WORK/screen-MODE-*.ppm): the serial
                 console says that the backup runs on ttyv0
  full:GUEST:MODE  a backup by the loader's entry and one by item 5, both
                 listed by bko-rescue (item 6), one restored onto a blank disk,
                 which boots; the PC's disk has 0 writes
  rest:GUEST:MODE  the second half of a full case again, from its restore on
  boot:GUEST:MODE  the restored disk of a full case again, alone
  older          a new image over the stick of a full case: bko-rescue still
                 lists its backups, and restores one, writing nothing there
Exit 1 when a case fails.  Run on a KVM host under
cmp-run.sh --reserve 4 3 (a full case: 7 3)."""

from __future__ import annotations

import base64
import json
import os
import random
import re
import subprocess
import sys
import time
import traceback
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE))
from fsb_vm import BT, Vm, make_stick, sparse_copy, write_image  # noqa: E402

VMS = Path(os.environ.get("VMS", Path.home() / "backotter-work" / "vms"))
PW = "fsb-test-password"   # a test value
BACKUP = rb"BackOtter: backing this PC up to this stick\."
ASK = rb"(?:[Pp]assword[^\n]*|The same again): $"
YES = rb"Type YES[^\n]*: ?$"
MORE = rb"-- Enter: go on --$"
# On UEFI the firmware's own console is on the serial port too, so the loader's
# text comes there twice, letter by letter.
AUTOBOOT = rb"A+u+t+o+b+o+t+ +i+n+ +\d"
PASSED = rb"Enter: power off   r: reboot   m: menu $"
OTHER = rb"Enter: menu   r: reboot   p: power off $"
# (The kernel says what it has to say on every console: here, that the backup on the other one loads ZFS.)
MENU6 = rb"Choose \[1-6\]: (?:ZFS [^\n]*\n)*$"


def check(ok: object, what: str) -> None:
    if not ok:
        raise AssertionError(what)


class Seen:
    """What came up to PAT on V's serial console."""

    def __init__(self, v: Vm) -> None:
        self.v = v

    def to(self, pat: bytes, timeout: float = 300) -> str:
        c = re.compile(rb"(?s).*?(?:" + pat + rb")")
        got: list[bytes] = []

        class Keep:
            pattern = c.pattern

            @staticmethod
            def search(b: bytes):
                m = c.search(b)
                if m:
                    got.append(m[0])
                return m
        self.v.con.expect(Keep, timeout=timeout)
        return got[0].decode(errors="replace").replace("\r", "")

    def answer(self, pat: bytes, text: str, timeout: float = 300, enter: bool = True) -> str:
        t = self.to(pat, timeout)
        time.sleep(0.5)
        self.v.con.send(text + ("\n" if enter else ""))
        return t


class Bench:
    def __init__(self, img: Path, bins: Path, work: Path) -> None:
        self.img, self.bins, self.work = img, bins, work
        work.mkdir(parents=True, exist_ok=True)
        self.test, self.release = work / "test.img", work / "release.img"

    def prepare(self) -> None:
        d = self.work / "put"
        for p, src in (("usr/local/bin/bko-holt", self.bins / "bko-holt"), ("usr/local/bin/bko-rescue", self.bins / "bko-rescue"),
                       ("usr/local/bin/rustic-bko", self.bins / "rustic-bko"),
                       ("usr/local/bin/bko-stick-backup", ROOT / "stick/freebsd/bko-stick-backup"),
                       ("usr/local/lib/backotter/console", ROOT / "stick/bsd/console"),
                       *((f"boot/lua/{f.name}", f) for f in sorted((ROOT / "stick/freebsd/loader").glob("*.lua"))),
                       *((f"boot/images/backotter/{f.name}", f) for f in sorted((ROOT / "stick/freebsd/loader/images").iterdir())),
                       ("release", ROOT / "stick/freebsd/boot-tail.release"), ("test", ROOT / "stick/freebsd/boot-tail.test")):
            (d / p).parent.mkdir(parents=True, exist_ok=True)
            (d / p).write_bytes(src.read_bytes())
            (d / p).chmod(0o755)
        tar = self.work / "put.tar"
        subprocess.run(["tar", "-C", str(d), "-b", "128", "-cf", str(tar), "."], check=True)
        sparse_copy(self.img, self.test)
        tools = re.search(r"^for f in (s?bin/.*?); do", (ROOT / "stick/freebsd/build.sh").read_text(), re.M | re.S)
        assert tools
        with Vm(self.test, self.work / "prepare.log", extra=[tar]) as v:
            v.shell()
            v.ok("mount -u -o rw / && mkdir -p /tmp/x && tar -xf /dev/vtbd0 -C /tmp/x")
            v.ok("cd /tmp/x && for f in $(find usr boot -type f); do mkdir -p /${f%/*}; rm -f /$f; cp $f /$f && chmod 755 /$f || exit 1; done; cd /")
            v.ok("mv /boot/lua/backotter.lua /boot/lua/backotter.aside")   # So local.lua leaves FreeBSD's menu in its place.
            for f in tools[1].replace("\\\n", " ").split():
                v.ok(f"ls /{f}")
            v.ok("cp /boot/loader.conf /tmp/lc; n=$(wc -l </tmp/lc); head -n $((n - $(wc -l </tmp/x/test))) /tmp/lc >/tmp/lc.head; cat /tmp/lc.head /tmp/x/test | cmp - /tmp/lc")
            print(v.ok("df -h /; ls -la /boot/lua; tail -3 /boot/loader.conf"), flush=True)
            # On UEFI too the kernel's first console is to be the serial port, where this script reads.
            v.ok("echo 'boot_serial=\"YES\"' >>/boot/loader.conf")
            v.ok("sync")   # (No longer read-only: the console that runs is one of the files replaced.)
            v.poweroff()
        tar.rename(self.work / "programs.tar")

    def make_release(self) -> None:
        """The same with the release image's loader.conf."""
        if self.release.exists():
            return
        tar = self.work / "programs.tar"
        sparse_copy(self.test, self.release)
        with Vm(self.release, self.work / "prepare.log", extra=[tar]) as v:
            v.shell()
            v.ok("mount -u -o rw / && mkdir -p /tmp/x && tar -xf /dev/vtbd0 -C /tmp/x")
            v.ok("n=$(wc -l </boot/loader.conf); head -n $((n - 1 - $(wc -l </tmp/x/test))) /boot/loader.conf >/tmp/lc.head; cat /tmp/lc.head /tmp/x/release >/boot/loader.conf; sync")
            v.poweroff()

    def make_whole(self, release: bool = False) -> Path:
        """The same with BackOtter's boot screen, as in the test copy, or as in the image that users get."""
        img = self.work / ("whole-release.img" if release else "whole.img")
        if release:
            self.make_release()
        if not img.exists():
            sparse_copy(self.release if release else self.test, img)
            with Vm(img, self.work / "prepare.log") as v:
                v.shell()
                v.ok("mount -u -o rw / && mv /boot/lua/backotter.aside /boot/lua/backotter.lua && sync")
                v.poweroff()
        return img

    def stick(self, name: str, img: Path | None = None, gib: float = 10) -> Path:
        p = self.work / f"{name}.raw"
        make_stick(img or self.test, p, gib)
        return p

    def pc(self, guest: str, name: str) -> Path:
        p = self.work / f"{name}.qcow2"
        p.unlink(missing_ok=True)
        base = next((VMS / guest).glob("*.qcow2")).resolve()
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-b", str(base), "-F", "qcow2", str(p)], check=True)
        return p

    def vm(self, stick: Path, disks: list[Path], mode: str, mem: int = 2048, **kw) -> Vm:
        return Vm(stick, stick.with_suffix(".log"), mode=mode, mem=mem,
                  extra=[f"driver=qcow2,file.filename={d}" for d in disks], **kw)


def loader(v: Vm, key: str) -> str:
    """The loader's menu on the serial console, answered with KEY."""
    return Seen(v).answer(AUTOBOOT, key, 120, enter=False)


def press(v: Vm, key: str) -> None:
    """KEY at BackOtter's boot screen, once more if nothing starts by it: a BIOS loader that turns to its next console
    forgets what came on the serial line until then, and on a busy host that is late."""
    class Starts:
        pattern = rb"L+o+a+d+i+n+g+ +k+e+r+n+e+l+"   # (As at AUTOBOOT: UEFI has it twice.)

        @staticmethod
        def search(b: bytes):   # (What is heard stays there, for the next wait.)
            return re.match(rb"", b) if re.search(Starts.pattern, b) else None
    for n in range(3):
        time.sleep(0.7)
        v.con.send(key)
        try:
            v.con.expect(Starts, timeout=5 if n == 2 else 0.5)
            return
        except TimeoutError:
            print(f"{key!r}: nothing starts by it yet", flush=True)
    raise AssertionError(f"{key!r} starts nothing")


def plain(t: str) -> str:
    return re.sub(r"\x1b\[[0-9;]*H", "\n", re.sub(r"\x1b\[[0-9;?]*[A-GI-Za-z]", "", t))


def dialog(v: Vm, new: bool, pw: str = PW) -> str:
    """The backup's questions, answered; what it said up to its result."""
    s = Seen(v)
    said = s.answer(ASK, pw)
    if new:
        said += s.answer(ASK, pw)
    page = s.to(MORE + b"|" + YES)
    while re.search(MORE, page.encode()):    # A confirm screen longer than the terminal.
        said += page
        time.sleep(0.5)
        v.con.send("\n")
        page = s.to(MORE + b"|" + YES)
    time.sleep(0.5)
    v.con.send("YES\n")
    said += page
    rest = s.to(PASSED + b"|" + OTHER, 1800)
    check(rest.lstrip().startswith("YES"), f"the YES doesn't show as it is typed: {rest[:200]!r}")
    return said + rest


def unwritten(v: Vm, disk: str = "x0") -> None:
    check(v.writes()[disk] == 0, f"the PC's disk was written to: {v.writes()}")


def case_menu(b: Bench, mode: str) -> None:
    pc, st = b.pc("freebsd15-ufs", f"menu-{mode}"), b.stick(f"menu-{mode}")
    with b.vm(st, [pc], mode) as v:   # The countdown runs out: the rescue.
        t = Seen(v).to(AUTOBOOT, 120)
        t = plain(re.sub(r"(?s)(.)\1", r"\1", t) if "AAuuttoo" in t else t)
        print(t[-1500:], flush=True)
        for w in ("BackOtter rescue", "this PC to this stick"):   # (The u is in another colour.)
            check(w in t, f"{w!r} isn't in the loader's menu")
        t = Seen(v).to(BACKUP + b"|" + BT.RESCUE_FIRST, 240)
        check("backing this PC up" not in t, "the default entry started a backup")
        v.cut()
    with b.vm(st, [pc], mode) as v:   # U: the backup, here, and once.
        loader(v, "u")
        once(v, mode)
    untouched(st)


def untouched(st: Path) -> None:
    with st.open("rb") as f:
        f.seek(4 << 30)
        check(not f.read(1 << 20).strip(b"\0"), "partition 4 was written to")


def row_screen(v: Vm) -> str:
    """BackOtter's boot screen, up to its countdown; what the serial line got.  On
    UEFI the firmware's own console is there too, each letter twice perhaps."""
    t = Seen(v).to(rb"S+t+a+r+t+i+n+g+ +i+n+ +\d", 300)
    for w in BT.LOADER_ROWS:
        check(w in plain(t) or w in plain(re.sub(r"(?s)(.)\1", r"\1", t)), f"{w!r} isn't on BackOtter's boot screen: {plain(t)[:3000]}")
    return t


def case_row(b: Bench, mode: str) -> None:
    pc, st = b.pc("freebsd15-ufs", f"row-{mode}"), b.stick(f"row-{mode}", b.make_whole())
    with b.vm(st, [pc], mode) as v:
        print(plain(row_screen(v))[-1500:], flush=True)
        press(v, "u")
        t = once(v, mode)
        check("Starting BackOtter" in plain(t), f"not by BackOtter's boot screen: {plain(t)[:1500]}")
    untouched(st)


def lists_disks(t: str) -> None:
    """T, the console's menu, tells the stick from the PC's disk."""
    check(re.search(r"\n  da0 +10 GiB  USB  \S[^\n]*  \(this stick\)\n  vtbd0 +16 GiB\n\nRunning from this stick: leave it plugged in\.\n", t),
          f"the disks: {t}")


def once(v: Vm, mode: str) -> str:
    """A backup that a loader's menu started: here, on the first console, up to its
    password; once per boot; nothing written.  What came before it."""
    s = Seen(v)
    before = s.to(BACKUP, 240)
    t = s.answer(ASK, "\x03", 300)     # Ctrl-C at the password.
    print(t, flush=True)
    check("ZFS " not in t, f"a message of the kernel's in the backup's first screen: {t}")
    check(("asked for a disk's passphrase" in t) == (mode == "bios"), f"the note on the loader's question, on {mode}: {t}")
    t = s.answer(OTHER, "")
    print(t, flush=True)
    check("STOPPED: stopped by you (Ctrl-C)." in t, t)
    t = s.answer(MENU6, "x")
    print(t, flush=True)
    check("  Enter: start bko-rescue\n" in t and "5) Back up this PC to this stick\n  6) Restore this PC" in t, t)
    lists_disks(t)
    t = s.answer(MENU6, "1")
    check("That isn't on the list.\nChoose" in t, t)
    s.answer(BT.PROMPT.pattern, "kenv bko.stick-hidden-entry; kenv bko.stick-backup; sysctl -n kern.console; ls /var/run/backotter/boot-backup; ps -axo tt,command | grep '[b]ackotter/console'; "
             # (A look for backups that waits for the lock: what another console's menu says of it.)
             "lockf -k /var/run/bko-holt/stick-backup.lock sleep 8 & sleep 1; bko-holt store scan --json --base /tmp/look >/dev/null 2>&1 & sleep 1; "
             "(BKO_CONSOLE_LIB=1 . /usr/local/lib/backotter/console; run_elsewhere); wait")
    t = s.answer(rb"backotter/console[^\n]*\n(?:[^\n]*\n)*?[^\n]*[$#] $",
                 "(BKO_CONSOLE_LIB=1 . /usr/local/lib/backotter/console; shutdown() { echo EN''D; }; echo WORK''ING; sleep 4; result_screen 0; echo BA''CK)")
    print(t, flush=True)
    check("A look for backups is running on ttyu0\n" in t, t)
    s.answer(rb"WORKING", "\nr", enter=False)   # Typed while a backup runs: a line, and half a one.
    s.answer(rb"m: menu $", "m")
    t = s.to(rb"BACK")
    check("END" not in t, f"what was typed during the backup answered the result screen: {t}")
    s.answer(BT.PROMPT.pattern, "exit")
    s.answer(MENU6, "")
    s.to(BT.RESCUE_FIRST, 120)
    unwritten(v)
    v.cut()
    return before


def case_item5(b: Bench, mode: str) -> None:
    pc, st = b.pc("freebsd15-ufs", f"item5-{mode}"), b.stick(f"item5-{mode}", b.make_whole())
    with b.vm(st, [pc], mode) as v:
        s = Seen(v)
        flat = plain(row_screen(v) + s.to(BT.RESCUE_FIRST, 300))   # The countdown runs out.
        for w in ("backing this PC up", "Autoboot in", "Welcome to FreeBSD", "BackOtter: no", "can't start", "stopped:"):
            check(w not in flat, f"{w!r} is on the screen before bko-rescue")
        time.sleep(1)
        v.con.send("\ts")
        s.answer(BT.PROMPT.pattern, "kenv -q bko.stick-hidden-entry; kenv -q bko.stick-backup; menu", 60)
        t = s.answer(MENU6, "5", 60)
        check("5) Back up this PC to this stick" in t, t)
        s.answer(ASK, "\x03", 300)       # The backup's password: enough, Ctrl-C.
        unwritten(v)
        v.cut()
    untouched(st)


def case_wait(b: Bench, mode: str) -> None:
    pc = b.pc("freebsd15-ufs", f"wait-{mode}")
    with b.vm(b.stick(f"wait-{mode}", b.make_whole(True)), [pc], mode) as v:
        name, ok, detail = BT.loader_waits(v.con, v.qmp_path)
        shown = v.con.buf
        print(name, detail, flush=True)
        check(ok, detail)
        check(b"Starting in" not in shown and b"Space" not in shown, plain(shown.decode(errors="replace"))[-1500:])
        t = Seen(v).to(BT.RESCUE_FIRST, 300)
        check("backing this PC up" not in t, "Enter started a backup")
        v.cut()
    with b.vm(b.stick(f"wait-{mode}", b.release), [pc], mode) as v:   # FreeBSD's menu, and no key.
        t = Seen(v).to(BT.RESCUE_FIRST, 300)
        check("backing this PC up" not in t, "FreeBSD's menu started a backup")
        unwritten(v)
        v.cut()


def case_countdown(b: Bench, mode: str) -> None:
    """(No guest has python3, so bs1-to-stick's code runs here, on the stick's file; FreeBSD reads the partition before and
    after it, and shows that it may be written to while nothing of it is mounted.)"""
    st = b.stick(f"countdown-{mode}", b.make_whole(True))
    text = (ROOT / "testvm/realworld/backshot1/bs1-to-stick").read_text()
    patch = re.search(r"^patch_in_place\(\) \{\n.*?^\}$", text, re.M | re.S)[0]
    change = re.search(r"^ +(sed 's/\^bko_menu_delay=\"NO.*?) \"\$kt/old\"", text, re.M)[1]
    old, new = b.work / "loader.conf.old", b.work / "loader.conf.new"

    def look() -> bytes:
        with Vm(b.stick(f"countdown-{mode}-other"), b.work / f"countdown-{mode}-look.log") as v:
            v.shell()
            # (Only now: this stick has the same names.)
            v.qmp("blockdev-add", **{"node-name": "bs1", "driver": "raw", "file": {"driver": "file", "filename": str(st)}})
            v.qmp("device_add", driver="usb-storage", bus="usb.0", drive="bs1", id="bs1stick", removable=True, serial="BKOSTICK1")
            v.ok("for i in 1 2 3 4 5 6 7 8 9 10; do [ -e /dev/da1s2a ] && break; sleep 1; done; [ -e /dev/da1s2a ]")
            v.ok("dd if=/dev/da1s2a of=/tmp/b bs=4k count=1 && dd if=/tmp/b of=/dev/da1s2a bs=4k count=1 conv=notrunc")
            print(v.ok("fsck_ffs -n /dev/da1s2a | tail -3"), flush=True)
            t = v.ok("mkdir -p /tmp/g && mount -t ufs -o ro /dev/da1s2a /tmp/g && b64encode -r x </tmp/g/boot/loader.conf && umount /tmp/g")
            v.poweroff()
        return base64.b64decode(t)
    old.write_bytes(look())
    subprocess.run(["bash", "-c", f"set -e\n{patch}\n{change} {old} >{new}\npatch_in_place {st} {old} {new}"], check=True)
    now = look()
    check(now == new.read_bytes() and b'\nbko_menu_delay="10"\n' in now, f"loader.conf: {now[-300:]!r}")
    check(len(now) == old.stat().st_size and sum(x != y for x, y in zip(old.read_bytes(), now)) == 2, "more than two bytes differ")
    pc = b.pc("freebsd15-ufs", f"countdown-{mode}")
    with b.vm(st, [pc], mode) as v:     # And no key.
        t0 = time.monotonic()
        t = Seen(v).to(BT.RESCUE_FIRST, 300)
        print(f"started by itself: the rescue after {time.monotonic() - t0:.0f} s", flush=True)
        check("backing this PC up" not in t, "it started a backup")
        unwritten(v)
        v.cut()


def gone(v: Vm, secs: int = 150) -> bool:
    """Whether the PC goes off, its console read all the while."""
    end = time.monotonic() + secs
    while v.proc.poll() is None and time.monotonic() < end:
        try:
            v.con.expect(re.compile(rb"\n"), timeout=5)
        except Exception:   # Nothing said for a while, or QEMU has ended.
            time.sleep(0.5)
    return v.proc.poll() is not None


def shot(v: Vm, b: Bench, name: str) -> None:
    v.qmp("screendump", filename=str(b.work / f"{name}.ppm"))


def case_screen(b: Bench, mode: str) -> None:
    b.make_release()
    pc, st = b.pc("freebsd15-ufs", f"screen-{mode}"), b.stick(f"screen-{mode}", b.release)

    def key(*qcodes: str) -> None:
        v.qmp("send-key", keys=[{"type": "qcode", "data": q} for q in qcodes])
        time.sleep(0.3)
    with b.vm(st, [pc], mode) as v:
        time.sleep(6 if mode == "bios" else 9)
        for i in range(12):   # FreeBSD's countdown is 10 s: a key that isn't in the menu stops it.
            key("x")
            time.sleep(1)
        shot(v, b, f"screen-{mode}-loader")
        key("u")
        s = Seen(v)
        t = re.sub(r"ZFS (filesystem|storage pool) version: [^\n]*\n", "", s.to(MENU6, 300))   # (As at MENU6: anywhere in it.)
        check("The backup is running on ttyv0." in t, plain(t))
        check("Enter: start bko-rescue, once that run has ended" in t, plain(t))
        time.sleep(20)
        shot(v, b, f"screen-{mode}-backup")
        s.v.con.send("\n")
        check("The backup is running on ttyv0." in s.to(MENU6, 60), "Enter left the menu while the backup runs")
        for item, what, typed in (("3", "reboot", ""), ("4", "power off", "n")):   # Both ask, and neither answer is a y.
            s.v.con.send(item + "\n")
            t = s.answer(rb"back to the menu $", typed, 60)
            check(f"A backup is running on ttyv0.  Stopping it now leaves it unfinished.\ny: {what} all the same   Enter: " in t, t)
            t = s.to(MENU6, 60)
        print(plain(t), flush=True)
        check("That isn't on the list.\nChoose" in t, t)
        key("ctrl", "c")
        time.sleep(10)
        shot(v, b, f"screen-{mode}-stopped")
        s.v.con.send("\n")
        t = s.to(MENU6 + b"|" + BT.RESCUE_FIRST, 120)
        check("s: shell" in t, f"bko-rescue doesn't start here after the backup's end: {plain(t)[-600:]}")
        unwritten(v)
        v.cut()


def choose(text: str, rx: str) -> str:
    m = re.findall(rx, text)
    check(m, f"no {rx!r} in {text[-1500:]}")
    return m[-1]


def restore(v: Vm, host: str, target: str) -> None:
    """bko-rescue in plain mode, from its first screen to the end: HOST's
    newest backup of this stick onto TARGET, as a person answers it."""
    s = Seen(v)
    s.answer(BT.RESCUE_FIRST, "P", 180, enter=False)
    q = rb"Choose \[[^\]\n]*\]: $"
    t = s.to(q, 120)
    print(t, flush=True)
    check("Backups found on this stick:" in t and host in t, f"{host}'s backups aren't listed: {t}")
    v.con.send(choose(t, r"(\d+)\) [^\n]*backups of ") + "\n")
    s.answer(rb"Type the backup password.*\n> ?$", PW)
    t = s.to(q, 600)
    print(t, flush=True)
    check(re.search(r"  1\) .*newest", t), "the first row isn't the newest")
    v.con.send("1\n")
    t = s.to(q, 600)
    print(t, flush=True)
    if f"Goes to: {target}" not in t:
        v.con.send("1\n")
        t = s.to(q, 120)
        print(t, flush=True)
        check("da0" not in re.findall(r"\d+\) (\S+)", t), "N12: the stick is offered as a target")
        check(re.search(r"(?i)da0\b[^\n]*(?:stick|not offered)|stick[^\n]*da0\b|the rescue stick|this stick", t), f"N12: no word about the stick: {t}")
        v.con.send(choose(t, rf"(\d+)\) [^\n]*{target}\b") + "\n")
        t = s.to(q, 120)
        print(t, flush=True)
    v.con.send("o\n")
    while True:
        t = s.to(rb"or b to go back: $|" + q, 900)
        print(t, flush=True)
        m = re.search(r"type its size and name, (.+?), or b to go back:", t)
        n = re.search(r"Type the last six characters of disk (\d+)'s serial, or b to go back: ?$", t)
        if not (m or n):
            break
        # W24: the confirmation, as this disk's row says it (letter by letter there).
        v.con.send((m[1] if m else choose(t, rf"Disk {n[1]}: [^\n]*serial ((?:\w )*\w)\n").replace(" ", "")[-6:]) + "\n")
    check("r) restore" in t.lower() or "[r, " in t, f"not the Review: {t}")
    v.con.send("r\n")
    t = s.to(rf"{host} is restored|h\) help|Problem:".encode(), 2700)
    print(t[-2500:], flush=True)
    check(f"{host} is restored" in t, "the restore failed")


def boots(b: Bench, n: str, guest: str, dst: Path) -> None:
    """The restored disk alone, by the farm's own way in (ssh)."""
    port = 27500 + random.randrange(400)
    sh = f"""set -u; WORK={b.work}; . {ROOT}/testvm/vm-lib.sh; trap vm_halt EXIT
VM_IMAGE={dst} VM_IMAGE_KEY={VMS / guest}/id_ed25519 vm_boot {guest} {port} {b.work}/{n}-boot || exit 1
T=120 vm_ssh 'uname -a; mount -p | head -5; echo UP'"""
    r = subprocess.run(["bash", "-c", sh], capture_output=True, text=True, timeout=900)
    print(r.stdout[-1500:], flush=True)
    check(r.returncode == 0 and "UP" in r.stdout, f"the restored disk didn't boot: {(r.stdout + r.stderr)[-1500:]}")


def hostname(t: str) -> str:
    return choose(plain(t), r"backups of ([\w.-]+)")


def released(s: Seen) -> str:
    """From bko-rescue's first screen a shell, and in it item 5, on a PC
    whose disk is blank, while the other console's bko-rescue, too, has the
    stick's backups mounted, read-only: the backup's start gets the partition
    back from both.  What bko-rescue shows then, again."""
    s.answer(BT.RESCUE_FIRST, "s", 240, enter=False)
    s.answer(BT.PROMPT.pattern, "/usr/local/lib/backotter/console --menu")
    s.answer(MENU6, "5")
    t = s.answer(OTHER, "")
    print(plain(t)[-1500:], flush=True)
    check("RESULT: PASS" not in t and "STOPPED" in t, "a backup of a blank PC didn't stop")
    s.answer(MENU6, "")
    s.answer(BT.PROMPT.pattern, 'mount -p | grep bko-store; echo "M:$?"; ls /dev/da0.nop; echo "N:$?"; exit')
    t = s.to(BT.RESCUE_FIRST, 120)
    check("M:1" in t, f"the stick's partition is still mounted after a backup's start: {plain(t)[:600]}")
    check("N:0" not in t, "the gnop device was left behind")
    return t


def case_full(b: Bench, guest: str, mode: str) -> None:
    n = f"full-{guest}-{mode}"
    pc, st = b.pc(guest, n), b.stick(n)
    with b.vm(st, [pc], mode) as v:
        loader(v, "u")
        Seen(v).to(BACKUP, 240)
        v.con.send("early\n")           # Typed before bko-stick-backup runs, or while it opens the disks.
        t = dialog(v, new=True)
        check("early" not in t, f"what is typed early shows: {t[:1500]}")
        print(t[-2500:], flush=True)
        check("RESULT: PASS" in t, "the loader's backup")
        unwritten(v)
        v.con.send("m\n")               # The menu, and a second backup by item 5.
        Seen(v).answer(MENU6, "5")
        t = dialog(v, new=False)
        check("RESULT: PASS" in t, f"item 5's backup: {t[-1500:]}")
        unwritten(v)
        v.con.send("\n")
        check(gone(v), "Enter after PASS didn't power the PC off")
    case_rest(b, guest, mode)


def case_rest(b: Bench, guest: str, mode: str) -> None:
    n = f"full-{guest}-{mode}"
    pc, st, dst = b.work / f"{n}.qcow2", b.work / f"{n}.raw", b.work / f"{n}-dst.qcow2"
    size = json.loads(subprocess.run(["qemu-img", "info", "--output=json", str(pc)], check=True, capture_output=True).stdout)
    subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", str(dst), str(size["virtual-size"])], check=True)
    with b.vm(st, [dst], mode) as v:    # Another day: the PC's disk is new and blank.
        s = Seen(v)
        loader(v, "\r")
        t = released(s)
        host = hostname(t)
        v.con.buf = b""
        v.con.send("L")                 # (Draws the screen again.)
        restore(v, host, "vtbd0")
        s.answer(rb"Choose \[[^\]\n]*\]: $", "p", 60)
        check(gone(v), "bko-rescue's Power off didn't")
    boots(b, n, guest, dst)


def case_boot(b: Bench, guest: str, mode: str) -> None:
    n = f"full-{guest}-{mode}"
    boots(b, n, guest, b.work / f"{n}-dst.qcow2")


def case_older(b: Bench) -> None:
    """The stick of the first full case, with a new image written over it."""
    st = next(iter(sorted(b.work.glob("full-*.raw"))), None)
    check(st, "run a full case first")
    assert st
    write_image(b.test, st)
    dst = b.work / "older-dst.qcow2"
    subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", str(dst), "16G"], check=True)
    with b.vm(st, [dst], "bios") as v:
        loader(v, "\r")
        t = released(Seen(v))
        print(plain(t)[-2500:], flush=True)
        check("Backups found on this stick:" in t and "backups of" in t, "the older backups aren't listed")
        v.con.buf = b""
        v.con.send("L")
        restore(v, hostname(t), "vtbd0")
        Seen(v).answer(rb"Choose \[[^\]\n]*\]: $", "p", 60)
        check(gone(v), "bko-rescue's Power off didn't")
    with st.open("rb") as f:
        f.seek(446 + 3 * 16)
        check(f.read(16) == bytes(16), "a restore wrote partition 4's table entry")
    boots(b, "older", st.name.split("-", 1)[1].rsplit("-", 1)[0], dst)


def main() -> int:
    b = Bench(Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]))
    bad = 0
    for c in sys.argv[4:]:
        name, *args = c.split(":")
        t0 = time.monotonic()
        try:
            b.prepare() if name == "prepare" else globals()[f"case_{name}"](b, *args)
            print(f"PASS {c} ({time.monotonic() - t0:.0f} s)", flush=True)
        except Exception:
            traceback.print_exc(file=sys.stdout)
            print(f"FAIL {c} ({time.monotonic() - t0:.0f} s)", flush=True)
            bad += 1
        if name in ("menu", "row", "item5", "screen"):   # (A full case's stick is for `older`.)
            for f in b.work.glob(f"{name}-*"):
                if f.suffix in (".raw", ".qcow2"):
                    f.unlink()
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
