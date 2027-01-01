#!/usr/bin/env python3
"""The Linux stick's menu and backup screens as a person meets them: in QEMU, on tty1, with keys
from a keyboard, pictures of the screen and its text (docs/design/stick-backup.md, "What the screen
says"; docs/design/rescue-tui.md, "Reboot and Power off ask first").

Usage: stick-screens-qemu.py TEST_IMG GUEST_DIR WORK_DIR [--port N] [--text] [--cases A,B]

TEST_IMG (a "make-img.sh --test" image) and GUEST_DIR's disk are only read: every boot is over a
qcow2 overlay.  This checkout's scripts, the console's too, go over the image's at each boot, and
the consoles start again.  --text: a BIOS boot on VGA text, 80x25; else UEFI and a graphical
console.  Pictures (NAME.png) and texts (NAME.txt) land in WORK_DIR/shots.

  first  the menu, a wrong key; a first backup: keys typed ahead of the password, confirm,
         progress, PASS.  Meanwhile keys typed ahead on tty1, and items 3, 4 and 6 on the
         serial console
  second YES typed ahead, and Enter alone at YES; a backup without /home: PARTIAL; the next one
         asks about /home, Enter alone there starts nothing; then PARTIAL again; Ctrl-C during a
         backup
  small  an 8 GiB stick: too little room, and what to leave out
  six    six disks, and an fstab with a disk that isn't there (nofail) and a network share: the
         confirm screen, which needs pages at 80x25
  full   the stick fills up during a backup; and a btrfs that is out of room for metadata alone
  pull   the stick is pulled out during a backup (booted from RAM)
  end    the same right after the backup was checked and the stick unmounted

"second" and "full" use the stick "first" left (WORK_DIR/first.qcow2, kept)."""
import argparse
import importlib.util
import os
import re
import shutil
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("stick_backup_qemu", os.path.join(HERE, "stick-backup-qemu.py"))
SB = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(SB)
LIB = os.path.join(SB.REPO, "stick", "layer", "usr", "lib", "backotter")
KEYS = {" ": "spc", "\n": "ret", "-": "minus", "/": "slash", ".": "dot", ",": "comma", "'": "apostrophe",
        "\t": "tab", ";": "semicolon", "=": "equal"}
CHOOSE = r"Choose \[1-6\]:$"


class Screen:
    """tty1: keys by QMP, the text by /dev/vcsu1 over SSH, pictures by QMP."""

    def __init__(self, vm, shots: str):
        self.vm, self.shots, self.cols = vm, shots, 80

    def start(self) -> None:
        """The checkout's scripts in, and the consoles again."""
        self.vm.inject()
        names = ("console", "remote-access", "key-access")
        subprocess.run(["timeout", "60", "scp", *SB.SSH_OPTS, "-i", self.vm.a.key, "-P", str(self.vm.port),
                        *(os.path.join(LIB, n) for n in names), "backotter@127.0.0.1:/tmp/"], check=True, capture_output=True)
        self.vm.expect(SB.MENU, timeout=300)   # the first one, which ends now
        self.vm.root(f"cd /tmp && install -m 755 {' '.join(names)} /usr/lib/backotter/ && "
                     "systemctl restart getty@tty1 serial-getty@ttyS0; chvt 1", check=True)

    def key(self, *codes: str) -> None:
        self.vm.qmp("send-key", keys=[{"type": "qcode", "data": c} for c in codes])
        time.sleep(0.08)

    def type(self, text: str) -> None:
        for c in text:
            self.key(*(["shift", c.lower()] if c.isupper() else [KEYS.get(c, c)]))

    def text(self) -> str:
        r = self.vm.root("stty -F /dev/tty1 size; python3 -c 'import sys; sys.stdout.buffer.write(open(\"/dev/vcsu1\", \"rb\").read()"
                         ".decode(\"utf-32-le\", \"replace\").encode())'", 30)
        size, _, body = r.stdout.partition("\n")
        if not re.fullmatch(r"\d+ \d+", size):
            return ""
        self.cols = int(size.split()[1])
        return "\n".join(body[i:i + self.cols].rstrip() for i in range(0, len(body), self.cols)).rstrip()

    def wait(self, *patterns: str, timeout: float = 120) -> tuple[int, str]:
        """Until one of PATTERNS is on the screen: which, and the text."""
        end, t = time.monotonic() + timeout, ""
        while time.monotonic() < end:
            t = self.text()
            for i, p in enumerate(patterns):
                if re.search(p, t, re.M):
                    return i, t
            time.sleep(0.7)
        raise TimeoutError(f"{self.vm.name}: no {patterns} in {timeout:g} s; the screen:\n{t}")

    def shot(self, name: str) -> str:
        t = self.text()
        self.vm.qmp("screendump", filename=f"{self.shots}/{name}.png", format="png")
        with open(f"{self.shots}/{name}.txt", "w") as f:
            f.write(t + "\n")
        SB.log(f"   picture {name}")
        return t

    def to_menu(self) -> None:
        """From bko-rescue's first screen, through its shell."""
        i, t = self.wait(r"s: shell", CHOOSE, r"Enter: start bko-rescue", timeout=120)
        if i == 2:
            self.type("\n")
            i, t = self.wait(r"s: shell", CHOOSE)
        if i == 0:
            self.type("s" if "Arrows" in t.splitlines()[-1] else "\ts")
            self.wait(r"[$#]$", timeout=60)
            self.type("menu\n")
            self.wait(CHOOSE)

    def to_yes(self, name: str = "", timeout: float = 600) -> str:
        """To the YES question, with Enter at each page before it (pictures NAME-1...): the text."""
        n = 0
        while True:
            i, t = self.wait(r"^Type YES to start:\Z", r"^-- Enter: go on --\Z", timeout=timeout)
            if i == 0:
                return self.shot(name) if name else t
            n += 1
            if name:
                self.shot(f"{name}-{n}")
            self.type("\n")

    def old_password(self) -> None:
        self.wait(r"^The password of this PC's backups on the stick:", timeout=600)
        self.type(SB.PW + "\n")


def boot(a, name: str, stick: str, internal: str, more: tuple[str, ...] = ()):
    usb = SB.usb("stick", stick)
    # A real stick's speed: a run on this host's RAM disk ends before a key is typed.
    usb[1] += ",throttling.bps-write=25000000,throttling.bps-read=80000000"
    # --text: a card Linux has no driver for, so that the console stays VGA text.
    vm = SB.VM(a, name + a.sfx, [usb, SB.nvme(internal), *more], uefi=not a.text, serial=True,
               extra=["-vga", "none", "-device", "ati-vga,model=rage128p"] if a.text else None)
    if not vm.wait_ssh():
        raise RuntimeError(f"{name}: no SSH")
    s = Screen(vm, a.shots)
    s.start()
    return vm, s


def first(a, res, case: str) -> None:
    stick, internal = SB.overlay(a.first, a.base, "40G"), SB.overlay(f"{a.work}/first-internal.qcow2", a.guest)
    vm, s = boot(a, "first", stick, internal)
    try:
        s.to_menu()
        s.type("7\n")
        _, t = s.wait(r"^That isn't on the list\.")
        res.check(case, True, "a wrong key is said")
        s.shot("menu" + a.sfx)
        at = vm.seen
        vm.expect(SB.MENU, timeout=120)
        res.check(case, re.search(r"^  \w+: 10\.0\.2\.15\r?$", vm.since(at), re.M) is not None, "the address, as on the FreeBSD stick")
        s.type("5\n")
        s.wait(r"^Looking at the stick")
        s.type("\nearly\n")      # no password: "second" opens the backups with PW
        ahead = "New password" not in s.text()
        s.wait(r"^New password:", timeout=600)
        s.type(SB.PW + "\n")
        s.wait(r"^The same again:")
        s.type(SB.PW + "\n")
        t = s.to_yes("confirm" + a.sfx)
        res.check(case, ahead and "aren't the same" not in t, "keys typed ahead are no password")
        res.check(case, "How long it takes depends on the stick" in t and "BKOINTERNAL" in vm_log(vm), "the confirm screen")
        s.type("YES\n")
        s.wait(r"^  \d+% \(.* of .*\)", timeout=600)
        s.type("\n\nr\n")
        # The serial console, in the menu.
        for key, what in (("3", "reboot"), ("4", "power off")):
            at = vm.seen
            vm.type(key + "\n")
            vm.expect(rf"y: {what} all the same   Enter: back to the menu ", timeout=60)
            res.check(case, "A backup is running on tty1.  Stopping it now leaves it unfinished." in vm.since(at),
                      f"item {key} says what runs, and asks")
            vm.type("n\n" if key == "3" else "\n")
            vm.expect(SB.OLD_MENU, timeout=60)
            res.check(case, ("That isn't on the list." in vm.since(at)) == (key == "3"), f"and back to the menu (item {key})")
        vm.type("6\n")
        vm.expect(r"another run of bko-stick-backup", timeout=60)
        vm.expect(r"Enter: menu ", timeout=60)
        res.check(case, True, "item 6 refuses while a backup runs")
        vm.type("\n")
        s.shot("progress" + a.sfx)
        s.wait(r"^Checking the backup", timeout=3000)
        i, t = s.wait(r"RESULT: PASS", r"RESULT: (FAIL|PARTIAL)|^STOPPED", timeout=3000)
        s.wait(r"^Enter: (power off|menu)")
        time.sleep(5)
        t = s.shot("pass" + a.sfx)
        res.check(case, i == 0 and vm.proc.poll() is None and t.endswith("m: menu"),
                  "PASS, and the keys typed during the run didn't answer its result screen")
        s.type("m\n")
        s.wait(CHOOSE)
    finally:
        vm.stop()


def vm_log(vm) -> str:
    return vm.root("cat \"$(ls -1td /run/backotter/stick-backup/*/run.log | head -n 1)\"; lsblk -dno SERIAL", 30).stdout


def second(a, res, case: str) -> None:
    stick, internal = SB.overlay(f"{a.work}/second.qcow2", a.first), SB.overlay(f"{a.work}/second-internal.qcow2", a.guest)
    vm, s = boot(a, "second", stick, internal)
    try:
        s.to_menu()
        s.type("5\n")
        s.old_password()
        s.type("YES\n")    # while the store is opened
        ahead = "Type YES" not in s.text()
        s.to_yes()
        time.sleep(5)
        res.check(case, ahead and s.text().endswith("Type YES to start:"), "YES typed ahead doesn't answer")
        s.type("\n")
        _, t = s.wait(r"^STOPPED: .*")
        s.wait(r"^Enter: menu")
        res.check(case, "YES wasn't typed" in t, "Enter alone at YES starts nothing")
        s.type("\n")
        s.wait(CHOOSE)
        s.type("1\n")
        s.wait(r"[$#]$")
        s.type("clear; bko-stick-backup --exclude /home\n")
        s.old_password()
        s.to_yes("confirm-partial" + a.sfx)
        s.type("YES\n")
        partial(s, a, res, case, "partial")
        s.type("exit\n")
        s.wait(CHOOSE)
        # The next one: last time's folder is asked for first.
        s.type("5\n")
        s.old_password()
        s.wait(r"^Choose 1-3:", timeout=600)
        s.shot("last-time" + a.sfx)
        s.type("\n")
        _, t = s.wait(r"^STOPPED: .*")
        s.wait(r"^Enter: menu")
        res.check(case, "no number of the list was typed" in t, "Enter alone at last time's folders starts nothing")
        s.type("\n")
        s.wait(CHOOSE)
        s.type("5\n")
        s.old_password()
        s.wait(r"^Choose 1-3:", timeout=600)
        s.type("1\n")
        t = s.to_yes()
        res.check(case, "/home" in t, "the confirm screen names /home")
        s.type("YES\n")
        partial(s, a, res, case, "partial-again")
        s.wait(r"^Enter: ")
        s.type("\n")
        # Ctrl-C.
        if s.wait(CHOOSE)[0] == 0:
            s.type("5\n")
            s.old_password()
            s.wait(r"^Choose 1-3:", timeout=600)
            s.type("2\n")
            s.to_yes()
            s.type("YES\n")
            s.wait(r"^Saving this PC's files", timeout=300)
            s.key("ctrl", "c")
            _, t = s.wait(r"^RESULT: .*", timeout=300)
            s.wait(r"^Enter: menu")
            t = s.shot("ctrl-c" + a.sfx)
            res.check(case, "Stopping..." in t and "stopped by you (Ctrl-C)" in re.sub(r"\n", " ", t), "Ctrl-C is said")
            r = vm.root("findmnt -rn /run/backotter; ls /dev/mapper; lsof +D /run/backotter 2>/dev/null | head; stty -F /dev/tty1 -a", 30).stdout
            res.check(case, " -echo " not in r, "the terminal echoes again")
    finally:
        vm.stop()
    # The PARTIAL backup stays, for the restores.
    os.replace(stick, f"{a.work}/partial.qcow2")


def partial(s: Screen, a, res, case: str, name: str) -> None:
    i, _ = s.wait(r"^RESULT: PARTIAL", r"^RESULT: (FAIL|PASS)|^STOPPED", timeout=3000)
    s.wait(r"[$#]$|^Enter: ", timeout=60)
    t = s.shot(name + a.sfx)
    res.check(case, i == 0 and "/home" in t, "PARTIAL, naming /home")


def small(a, res, case: str) -> None:
    stick, internal = SB.overlay(f"{a.work}/small.qcow2", a.small), SB.overlay(f"{a.work}/small-internal.qcow2", a.guest)
    vm, s = boot(a, "small", stick, internal)
    try:
        s.to_menu()
        s.type("5\n")
        s.wait(r"^Choose 1-\d+:", timeout=600)
        t = s.shot("no-room" + a.sfx)
        res.check(case, "It may not fit" in t, "too little room: what to leave out is asked")
        s.type("\n")
        s.wait(r"^Enter: menu")
        t = s.shot("refusal" + a.sfx)
        res.check(case, "STOPPED: no number of the list was typed" in t and "Nothing was written" in t, "Enter alone starts nothing")
    finally:
        vm.stop()
    res.check(case, SB.own_data(stick) == 0 and SB.own_data(internal) == 0, "nothing was written to the stick or the disk")


def six(a, res, case: str) -> None:
    stick, internal = SB.overlay(f"{a.work}/six.qcow2", a.base, "40G"), SB.overlay(f"{a.work}/six-internal.qcow2", a.guest)
    more = []
    for i in range(1, 6):
        blank = f"{a.work}/six-internal-{i}.qcow2"
        SB.qimg("create", "-q", "-f", "qcow2", blank, f"{i}G")
        more.append(["-drive", f"if=none,id=more{i},format=qcow2,file={blank}", "-device", f"nvme,drive=more{i},serial=S7KHNJ0W10000{i}"])
    vm, s = boot(a, "six", stick, internal, more)
    try:
        r = vm.root("set -e; for p in $(lsblk -rnpo NAME,FSTYPE | grep -E ' (ext4|xfs|btrfs)$' | cut -d ' ' -f 1); do mkdir -p /run/m; "
                    "mount $p /run/m; f=$(ls /run/m/etc/fstab /run/m/@/etc/fstab 2>/dev/null | head -n 1); [ -z \"$f\" ] || { "
                    "echo 'UUID=0f9d3c1e-aaaa-4bbb-8ccc-1234567890ab /mnt/pictures ext4 nofail 0 2' >>$f; "
                    "echo 'nas:/export/films /mnt/films nfs defaults 0 0' >>$f; echo $f; }; umount /run/m; done", 120)
        res.check(case, "fstab" in r.stdout, "the fstab has both lines")
        s.to_menu()
        s.type("5\n")
        s.wait(r"^New password:", timeout=600)
        s.type(SB.PW + "\n")
        s.wait(r"^The same again:")
        s.type(SB.PW + "\n")
        t = s.to_yes("six-disks" + a.sfx)
        seen = [d for d in range(6) if re.search(rf"^  /dev/nvme{d}n1 \(", t, re.M)]
        res.check(case, len(seen) == 6 and "The stick: /dev/" in t and "Partition 4 will be added" in t,
                  f"on the screen with the question: the disks {seen}, the stick and partition 4")
        shots = [open(f"{a.shots}/{f}").read() for f in sorted(os.listdir(a.shots)) if f.startswith("six-disks" + a.sfx) and f.endswith(".txt")
                 and (a.text or "80x25" not in f)]
        every = re.sub(r"\s+", " ", " ".join(shots))
        for want in ("/mnt/pictures", "/mnt/films"):
            res.check(case, want in every, f"{want} is named")
        s.type("\n")
        s.wait(r"^STOPPED: YES wasn't typed")
    finally:
        vm.stop()
    res.check(case, SB.own_data(stick) == 0, "nothing was written to the stick")


def saving(s: Screen) -> None:
    s.to_menu()
    s.type("5\n")
    i, _ = s.wait(r"^The password of this PC's backups on the stick:", r"^New password:", timeout=600)
    s.type(SB.PW + "\n")
    if i == 1:
        s.wait(r"^The same again:")
        s.type(SB.PW + "\n")
    s.to_yes()
    s.type("YES\n")
    s.wait(r"^Saving this PC's files", timeout=300)


def full(a, res, case: str) -> None:
    stick, internal = SB.overlay(f"{a.work}/full.qcow2", a.base, "40G"), SB.overlay(f"{a.work}/full-internal.qcow2", a.guest)
    vm, s = boot(a, "full", stick, internal)
    try:
        saving(s)
        # The room that is left, taken away.
        r = vm.root("m=$(findmnt -rno TARGET -t btrfs | grep stick-backup | head -n 1); i=0; for s in 1G 100M 10M 1M; do "
                    "while fallocate -l $s $m/filler$((i += 1)) 2>/dev/null; do :; done; done; df -h $m", 120)
        SB.log(r.stdout + r.stderr)
        i, t = s.wait(r"the stick\s+is\s+full\.\s+Use\s+a\s+larger\s+stick", r"^RESULT: PASS", timeout=900)
        s.wait(r"^Enter: ", timeout=300)
        s.shot("full" + a.sfx)
        res.check(case, i == 0, "a full stick is said as that")
        # A btrfs whose metadata is full while df still shows room: no space that no block group
        # has, every second data file away, and small files, which go into the metadata.
        r = vm.root("cd /run && truncate -s 600M b.img && mkfs.btrfs -q b.img && mkdir -p b && mount -o loop,max_inline=2048 b.img b && "
                    "i=0; while fallocate -l 4M b/big$i 2>/dev/null; do i=$((i + 1)); done; rm -f b/big*[02468]; sync; "
                    "python3 -c 'import os, sys\nd = os.urandom(2000)\nfor i in range(400000):\n    with open(f\"b/{i}\", \"wb\") as f: f.write(d)' "
                    "2>&1 | tail -n 1 >&2; sync; df -B1 --output=avail b | tail -n 1; "
                    "btrfs filesystem usage -b b; BK=/run/b; eval \"$(sed -n '/^no_metadata_room()/,/^}/p' /usr/local/bin/bko-stick-backup)\"; "
                    "no_metadata_room && echo FULL; umount b; rm b.img", 900)
        SB.log(r.stdout + r.stderr)
        room = re.match(r"\d+", r.stdout)
        res.check(case, room is not None and int(room[0]) >= 16 << 20 and "\nFULL" in r.stdout, "no room for metadata, though df shows room")
    finally:
        vm.stop()


def pull(a, res, case: str) -> None:
    stick, internal = SB.overlay(f"{a.work}/pull.qcow2", a.base, "40G"), SB.overlay(f"{a.work}/pull-internal.qcow2", a.guest)
    SB.set_entry(a, stick, "other>bko-rescue-toram-serial")
    vm, s = boot(a, "pull", stick, internal)
    try:
        SB.log(vm.root("findmnt -nro FSTYPE,SOURCE /cdrom").stdout)
        saving(s)
        time.sleep(3)
        vm.qmp("device_del", id="dev-stick")
        i, t = s.wait(r"the\s+stick\s+isn't\s+there\s+any\s+more", r"^RESULT: PASS", timeout=900)
        s.wait(r"^Enter: ", timeout=300)
        s.shot("pulled" + a.sfx)
        res.check(case, i == 0, "a stick that was pulled out is said as that")
        SB.log(vm.root("tail -n 25 \"$(ls -1td /run/backotter/stick-backup/*/run.log | head -n 1)\"", 30).stdout)
    finally:
        vm.kill()
        vm.console.close()


def end(a, res, case: str) -> None:
    """Pulled between the unmounting and the last word: 30 s are put in there, to have the time."""
    stick, internal = SB.overlay(f"{a.work}/end.qcow2", a.base, "40G"), SB.overlay(f"{a.work}/end-internal.qcow2", a.guest)
    SB.set_entry(a, stick, "other>bko-rescue-toram-serial")
    vm, s = boot(a, "end", stick, internal)
    try:
        # (The first "sync" is the one in finish.)
        r = vm.root("sed -i '0,/^    sync$/s//    touch \\/run\\/at-end; sleep 30; sync/' /usr/local/bin/bko-stick-backup; "
                    "grep -c at-end /usr/local/bin/bko-stick-backup")
        res.check(case, r.stdout.strip() == "1", "the wait is in")
        saving(s)
        until = time.monotonic() + 3600
        while vm.root("[ -e /run/at-end ]").returncode and time.monotonic() < until:
            time.sleep(2)
        res.check(case, "stick-backup" not in vm.root("findmnt -rno TARGET -t btrfs").stdout, "the stick is unmounted")
        vm.qmp("device_del", id="dev-stick")
        i, t = s.wait(r"^RESULT: FAIL", r"^RESULT: (PASS|PARTIAL)", timeout=120)
        s.wait(r"^Enter: ", timeout=60)
        t = s.shot("pulled-at-the-end" + a.sfx)
        res.check(case, i == 0 and "You can turn this PC off" not in t and "RESULT: PASS" not in t and "back up again" in re.sub(r"\s+", " ", t),
                  "no PASS when the stick is gone at the very end")
    finally:
        vm.kill()
        vm.console.close()


CASES = {"first": first, "second": second, "small": small, "six": six, "full": full, "pull": pull, "end": end}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("img")
    ap.add_argument("guest_dir")
    ap.add_argument("work")
    ap.add_argument("--port", type=int, default=2692)
    ap.add_argument("--text", action="store_true", help="a BIOS boot on VGA text, 80x25")
    ap.add_argument("--cases", default=",".join(CASES))
    a = ap.parse_args()
    cases = a.cases.split(",")
    if bad := [c for c in cases if c not in CASES]:
        ap.error(f"no such case: {', '.join(bad)}")
    if a.text:      # their GRUB entry is set by the EFI partition: UEFI only
        cases = [c for c in cases if c not in ("pull", "end")]
    a.work = os.path.abspath(a.work)
    a.shots, a.sfx = f"{a.work}/shots", "-80x25" if a.text else ""
    os.makedirs(a.shots, exist_ok=True)
    a.key, a.vars, a.holt = f"{a.work}/stick_key", f"{a.work}/vars.fd", None
    a.base, a.small, a.first = f"{a.work}/base.qcow2", f"{a.work}/small-base.qcow2", f"{a.work}/first{a.sfx}.qcow2"
    a.guest = next(os.path.join(a.guest_dir, f) for f in sorted(os.listdir(a.guest_dir)) if f.endswith(".qcow2") and "overlay" not in f)
    if not os.path.exists(a.base):
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", a.key], check=True)
        raw = f"{a.work}/stick.raw"
        subprocess.run(["cp", "--sparse=always", a.img, raw], check=True)
        subprocess.run([SB.ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
        for path, size in ((a.small, "8G"), (a.base, "40G")):
            SB.qimg("convert", "-O", "qcow2", raw, path)
            SB.qimg("resize", "-q", path, size)
        shutil.copy(f"{SB.OVMF}/{SB.VARS}", a.vars)
    res = SB.Results(a.work)
    for c in cases:
        try:
            CASES[c](a, res, c)
        except Exception as e:      # the next case all the same
            res.check(c, False, f"{type(e).__name__}: {e}")
        for f in os.listdir(a.work):
            if f.startswith(f"{c}-internal") or c in ("small", "six", "full", "pull", "end") and f == f"{c}.qcow2":
                os.remove(f"{a.work}/{f}")
    bad = {c: f for c, f in res.fails.items() if f}
    for c in cases:
        SB.log(f"{c}{a.sfx}: {'FAIL: ' + '; '.join(bad[c]) if c in bad else ('PASS' if c in res.fails else 'not run')}")
    return 1 if bad or any(c not in res.fails for c in cases) else 0


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        sys.exit(main())
    finally:
        # A crash mustn't leave a guest running.
        for v in SB.VM.running:
            if v.proc.poll() is None:
                v.kill()
