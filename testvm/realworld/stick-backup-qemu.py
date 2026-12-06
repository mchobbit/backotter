#!/usr/bin/env python3
"""Rehearse bko-stick-backup in QEMU: cases Q1-Q24 of docs/design/stick-backup.md.

Usage: stick-backup-qemu.py TEST_IMG GUEST_DIR LUKS_GUEST_DIR WORK_DIR [--port N] [--cases Q1,Q2,...]
                            [--other-img IMG2] [--old-img OLD_IMG] [--holt BKO_HOLT] [--keep-failed]

TEST_IMG is an image from "make-img.sh --test".  GUEST_DIR is a plain UEFI test
guest (vms/ubuntu26-uefi), LUKS_GUEST_DIR one with LUKS or LVM
(vms/ubuntu26-luks); each GUEST_DIR/*.qcow2 is an internal disk, attached as
NVMe, its writes going to an overlay in WORK_DIR.  The stick is a USB disk: a
copy of TEST_IMG with an SSH key on it (stick/add-ssh-key.sh), grown to a
256 GiB sparse qcow2.  This checkout's bko-stick-lib and bko-stick-backup are
copied into each boot's /usr/local/bin over SSH (the stick's root is in RAM),
and every run is driven over SSH with --password-file in the stick's RAM.

  Q6  a 4 GiB stick: refused for room, nothing written
  Q7  a foreign partition 4 on the stick: refused, nothing written
  Q5  the LUKS guest: refused; stick and guest disk byte-identical
  Q1  first run (after a --dry-run and a "no"): partition 4 made, PASS, "Done"
  Q2  the grown stick boots under SeaBIOS, and (with Q3) under OVMF
  Q8  a wrong password on a later run: refused before any backup
  Q3  second run: same repository, a second snapshot
  Q9  QEMU killed mid-backup ("stick pulled"), then a rerun: PASS
  Q4  restore onto a blank disk from partition 4 (bko-holt load), compare, boot it
  Q10 a stick too small for the guest with its /home: --exclude /home passes,
      the restored guest has its /home/<user> folders, empty, owner and mode kept
  Q11-Q15: see docs/design/stick-backup.md
  Q16 an identical copy of the stick plugged in too: refused, nothing written;
      the stick that isn't /cdrom unplugged then (from Linux's view): still
      refused for the rest of the boot
  Q17 a stick of OLD_IMG (an image from before the two-stick fix: no
      live-media=) booted, with a TEST_IMG stick plugged in: refused, nothing
      written
  Q18 a stick of IMG2 (another make-img.sh build: another image_id) plugged in
      too: a boot faked to name IMG2's partition is refused; then a run passes,
      and only the booted stick grows (IMG2's overlay holds no writes)
  Q19 two sticks of TEST_IMG, one grown by a first run (which gave it its own
      GUIDs), the other not: each, booted beside the other, backs up to
      itself (the grown one beside the other both ungrown and grown), the
      boot's live-media= names its partition 1, and the other holds no writes
  Q20 a used stick with the image written over it again, the image's tail over
      the old partition 4's first superblock (zeros added up to it when this
      image's tail stops short): refused, naming the superblock's mirror; the
      copy-off command it prints, run as printed, copies the repository onto
      another disk, where it checks clean (--read-data); nothing written to the
      stick; --wipe-old-backups passes
  Q21 the GRUB entry "Back up this PC to this stick (serial console)": the
      console starts bko-stick-backup at boot; a first run, the password typed
      twice and YES over the serial console, PASS, and Enter powers the VM off;
      Q1's checks, exactly one run (one log dir) though tty1 ran the console
      too, then a restore onto a blank disk, booted
  Q22 a later run from the console's menu item 5 after a rescue-entry boot
      (Q21's stick): a snapshot added; "m" on the result screen returns to the
      menu; then a --dry-run on tty3 (a VT): the keyboard note is the line
      right before its password prompt (on ttyS0, in Q21, Q22 and Q24, none)
  Q23 Q6's 4 GiB stick booted from the backup entry: "the stick hasn't room",
      the password, Stop at its menu; the result screen, Enter shows the menu;
      nothing written
  Q24 "no" at the confirm screen of the run at boot: "nothing was changed",
      Enter shows the menu; the console ended (^D) and started again by
      systemd starts no second run; nothing written

In Q21-Q24 the entry is picked by docs/design/stick-backup-boot.md's hook:
"set bko_entry=ID" and "export bko_entry" at the top of the stick copy's EFI
partition boot/grub/grub.cfg (partition 2, through qemu-img convert, mtools and
qemu-io), in a base of the case's own under its boot's overlay, so that the
overlay still shows what the boot wrote.  What the person types goes in over
the serial console (QEMU's -serial stdio), the password too: it is never
written to any disk, the stick's included, nor to the logs.

In Q16-Q19 both sticks are on USB, the other on the port before the booted
one's, with boot index 3 (so that OVMF connects it, and GRUB sees it); which
one Linux numbers first is a race, and the log says.  Q17 and Q18 run only
when their image is given; without it a default run says SKIP for them.

"Nothing written" is checked twice: in the guest, by sha256 of the stick's
first 2 MiB, BACKOTTER, its last 2 MiB and the 1 GiB after the image (and of
the whole internal disk for Q5); on the host, by the overlays holding no data
of their own after the boot.  Nothing outside WORK_DIR is written.  Exits 0 if
every case asked for passed.

--holt BKO_HOLT puts that bko-holt on the stick, in place of the image's: in
BACKOTTER's backotter/bin (where the tools take it from) on the stick copy,
before the first boot, and in /usr/local/bin over SSH at each boot (for the
restores, which run bko-holt as the README says).  Q1 checks that the run used
it, and that README.txt has --only-disk exactly when its load takes it.

Each case's disk images and overlays are deleted as soon as it ends, pass or
fail, and the shared bases (the stick copies) once their last case has run;
its logs (*.out, console-*.log, ssh-*.log, results.txt) stay.  --keep-failed
keeps a failed case's files, and then every base too (its overlays need
them).  The run's peak use of WORK_DIR (allocated bytes, sampled every 2 s) is
logged at the end: a full run peaked at 15.3 GiB, in Q10 (2026-12-06), so
run it under `cmp-run.sh --reserve 17 8` (docs/design/stick-backup.md, "RAM
disk").  A run of only the cases that use neither (each base is made only for
the cases that use it) needs less: Q21,Q22 peaked at 10.0 GiB and Q23,Q24 at
2.9 GiB (2026-12-06).
"""

from __future__ import annotations

import argparse
import glob
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
STICK_BIN = os.path.join(REPO, "stick", "layer", "usr", "local", "bin")
ADD_KEY = os.path.join(REPO, "stick", "add-ssh-key.sh")
OVMF = "/usr/share/OVMF"
CODE = "OVMF_CODE_4M.fd"
VARS = "OVMF_VARS_4M.fd"
SGDISK = shutil.which("sgdisk") or "/sbin/sgdisk"
SSH_OPTS = ["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
            "-o", "ConnectTimeout=5", "-o", "LogLevel=ERROR"]
PW = "correct horse battery staple 7"
ALL = ["Q6", "Q23", "Q7", "Q5", "Q21", "Q22", "Q24", "Q13", "Q16", "Q17", "Q18", "Q19", "Q1", "Q2", "Q8", "Q3",
       "Q14", "Q9", "Q4", "Q11", "Q12", "Q20", "Q15", "Q10"]
DONE = "Done: the backup is checked.  You can shut down and remove the stick."
# The console's screens (stick/layer/usr/lib/backotter/console, docs/design/stick-backup-boot.md).
MENU5 = r"Choose \[1-5\]: "
PASS_SCREEN = r"Enter: power off   r: reboot   m: menu "
# bko-stick-backup's note before a password prompt, on a Linux VT only (stick-backup-boot.md, D5).
KEYBOARD = "The keyboard is the US layout (type the password with it)."
FAIL_SCREEN = r"Enter: menu   r: reboot   p: power off "
# The stick's device, its regions the tool may write, and their hashes.
STICK_DEV = "s=/dev/$(lsblk -no PKNAME $(findmnt -nro SOURCE /cdrom) | head -n 1)"
FINGERPRINT = (STICK_DEV + "; n=$(blockdev --getsz $s); { dd if=$s bs=512 count=4096 status=none; "
               "dd if=${s}3 bs=1M status=none; dd if=$s bs=512 skip=$((n - 4096)) status=none; "
               "dd if=$s bs=1M skip=1200 count=1024 status=none; } | sha256sum; "
               "sfdisk -d $s 2>/dev/null | sha256sum")


def log(msg: str) -> None:
    print(time.strftime("%H:%M:%S ") + msg, flush=True)


# The stick copies the cases' overlays are made over; each is deleted once the
# last case that uses it has run (Janitor.bases_done).
BASES = ("stick.raw", "image-sector0", "small-base.qcow2", "q10-base.qcow2", "foreign-base.qcow2",
         "stick-base.qcow2", "old-base.qcow2", "other-base.qcow2")


class Janitor:
    """Frees each case's big files when it ends, and measures WORK_DIR's peak use.

    A case's files are its disk images and overlays (never its logs).  With
    --keep-failed a failed case keeps them, and then no base is deleted: the
    kept overlays are made over them."""

    def __init__(self, a: argparse.Namespace, res: "Results"):
        self.a, self.res = a, res
        self.kept: list[str] = []
        self.case = "setup"
        self.peak, self.peak_at, self.peak_case = 0, "", ""
        self.stop = threading.Event()
        threading.Thread(target=self._sample, daemon=True).start()

    def used(self) -> int:
        """Bytes WORK_DIR's files take (allocated: sparse files count what they hold)."""
        n = 0
        for d, _, files in os.walk(self.a.work):
            for f in files:
                try:
                    n += os.lstat(os.path.join(d, f)).st_blocks * 512
                except OSError:
                    pass
        return n

    def _sample(self) -> None:
        while not self.stop.wait(2):
            n = self.used()
            if n > self.peak:
                self.peak, self.peak_at, self.peak_case = n, time.strftime("%H:%M:%S"), self.case

    def _rm(self, paths: list[str]) -> None:
        freed, gone = 0, []
        for p in paths:
            try:
                n = os.lstat(p).st_blocks * 512
                os.remove(p)
            except FileNotFoundError:
                continue
            freed += n
            gone.append(os.path.basename(p))
        if gone:
            log(f"   freed {freed / 2**30:.1f} GiB: {' '.join(gone)}")

    def done(self, cases: tuple[str, ...], *patterns: str) -> None:
        """CASES have ended: deletes WORK_DIR's files matching PATTERNS (never a base),
        unless --keep-failed and one of CASES failed."""
        paths = sorted({p for pat in patterns for p in glob.glob(os.path.join(self.a.work, pat))
                        if os.path.basename(p) not in BASES})
        failed = [c for c in cases if self.res.fails.get(c)]
        if failed and self.a.keep_failed:
            if paths:
                log(f"   kept for {','.join(failed)} (--keep-failed): {' '.join(os.path.basename(p) for p in paths)}")
            self.kept += paths
            return
        self._rm(paths)

    def bases_done(self, *names: str) -> None:
        """No case left uses the bases NAMES: deleted, unless a kept overlay may need them."""
        if not self.kept:
            self._rm([os.path.join(self.a.work, n) for n in names])

    def finish(self, crashed: bool = False) -> None:
        """The run's end: the bases left go too, and the peak is logged.  CRASHED: every
        disk image goes, unless --keep-failed."""
        self.stop.set()
        n = self.used()
        if n > self.peak:
            self.peak, self.peak_at, self.peak_case = n, time.strftime("%H:%M:%S"), self.case
        if crashed and self.a.keep_failed:
            log("   the run crashed: every file kept (--keep-failed)")
        elif crashed:
            self._rm(sorted(set(glob.glob(os.path.join(self.a.work, "*.qcow2")) + glob.glob(os.path.join(self.a.work, "*.raw"))
                                + [os.path.join(self.a.work, b) for b in BASES])))
        else:
            self.bases_done(*BASES, "vars.fd")
        log(f"peak use of WORK_DIR: {self.peak / 2**30:.1f} GiB at {self.peak_at} (during {self.peak_case}); "
            f"{self.used() / 2**30:.1f} GiB left now" + (f", {len(self.kept)} files kept (--keep-failed)" if self.kept else ""))


JANITOR: Janitor | None = None


class VM:
    running: list["VM"] = []

    def __init__(self, a: argparse.Namespace, name: str, disks: list[list[str]], uefi: bool = True,
                 vars_file: str | None = None, port: int | None = None, extra: list[str] | None = None,
                 serial: bool = False):
        """SERIAL: the serial console takes input (type) and is watched (expect)."""
        self.a, self.name, self.port = a, name, port or a.port
        # The serial console's output (all of it), and how far expect has read.
        self.out, self.seen, self.eof = b"", 0, False
        self.cond = threading.Condition()
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "6144",
               "-display", "none", "-serial", "stdio", "-monitor", "none", "-machine", "q35"]
        if uefi:
            cmd += ["-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF}/{CODE}",
                    "-drive", f"if=pflash,format=raw,unit=1,file={vars_file or a.vars}"]
        cmd += ["-device", "qemu-xhci,id=usb"]
        for d in disks:
            cmd += d
        cmd += extra or []
        cmd += ["-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{self.port}-:22", "-device", "virtio-net-pci,netdev=n"]
        log(f"== boot {name}: {' '.join(cmd)}")
        self.console = open(f"{a.work}/console-{name}.log", "ab")
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE if serial else subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        VM.running.append(self)
        threading.Thread(target=self._drain, daemon=True).start()

    def _drain(self) -> None:
        # Always read, so that QEMU (and the guest's tty) never waits on a full pipe.
        while chunk := os.read(self.proc.stdout.fileno(), 65536):
            self.console.write(chunk)
            self.console.flush()
            with self.cond:
                self.out += chunk
                self.cond.notify_all()
        with self.cond:
            self.eof = True
            self.cond.notify_all()

    def expect(self, *patterns: str, timeout: float) -> tuple[int, re.Match[bytes]]:
        """Waits until one of the regexes PATTERNS matches the serial console's output after
        what the last expect took (the earliest match wins); returns its index and match."""
        pats = [re.compile(p.encode()) for p in patterns]
        end = time.monotonic() + timeout
        with self.cond:
            while True:
                found = [(m.start(), i, m) for i, p in enumerate(pats) if (m := p.search(self.out, self.seen))]
                if found:
                    _, i, m = min(found, key=lambda f: (f[0], f[1]))
                    self.seen = m.end()
                    return i, m
                if self.eof:
                    raise EOFError(f"{self.name}: QEMU exited waiting for {patterns}")
                left = end - time.monotonic()
                if left <= 0:
                    raise TimeoutError(f"{self.name}: no {patterns} in {timeout:g} s")
                self.cond.wait(min(left, 5))

    def since(self, at: int) -> str:
        """The serial console's output from byte AT to what expect last took."""
        return self.out[at:self.seen].decode(errors="replace")

    def type(self, text: str) -> None:
        """TEXT on the serial console, 16 bytes at a time, paced as stick/boot-test.py's Console
        does for a slow console (the tty drops what its buffer can't hold).  Never logged: it
        may be the password."""
        data = text.encode()
        for i in range(0, len(data), 16):
            self.proc.stdin.write(data[i:i + 16])
            self.proc.stdin.flush()
            time.sleep(0.05)

    def ssh(self, command: str, timeout: int = 300, user: str = "backotter", key: str | None = None,
            check: bool = False, input: str | None = None) -> subprocess.CompletedProcess:
        # QEMU's user networking accepts before sshd is up: timeout matters.
        r = subprocess.run(["timeout", str(timeout), "ssh", *SSH_OPTS, "-i", key or self.a.key, "-p", str(self.port),
                            f"{user}@127.0.0.1", command], capture_output=True, text=True,
                           input=input if input is not None else "")
        with open(f"{self.a.work}/ssh-{self.name}.log", "a") as f:
            f.write(f"$ {command}\n{r.stdout}{r.stderr}[exit {r.returncode}]\n")
        if check and r.returncode != 0:
            raise RuntimeError(f"{self.name}: {command}: exit {r.returncode}\n{r.stdout[-2000:]}{r.stderr[-2000:]}")
        return r

    def root(self, command: str, timeout: int = 300, check: bool = False) -> subprocess.CompletedProcess:
        return self.ssh("sudo bash -c " + sh_quote(command), timeout, check=check)

    def wait_ssh(self, timeout: int = 420, user: str = "backotter", key: str | None = None) -> bool:
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.proc.poll() is not None:
                return False
            if self.ssh("true", 15, user, key).returncode == 0:
                return True
            time.sleep(5)
        return False

    def inject(self) -> None:
        files = [os.path.join(STICK_BIN, f) for f in ("bko-stick-lib", "bko-stick-backup")]
        subprocess.run(["timeout", "60", "scp", *SSH_OPTS, "-i", self.a.key, "-P", str(self.port), *files,
                        "backotter@127.0.0.1:/tmp/"], check=True, capture_output=True)
        self.root("install -m 644 /tmp/bko-stick-lib /usr/local/bin/ && install -m 755 /tmp/bko-stick-backup /usr/local/bin/",
                  check=True)
        if self.a.holt:
            subprocess.run(["timeout", "120", "scp", *SSH_OPTS, "-i", self.a.key, "-P", str(self.port), self.a.holt,
                            "backotter@127.0.0.1:/tmp/bko-holt"], check=True, capture_output=True)
            self.root("install -m 755 /tmp/bko-holt /usr/local/bin/bko-holt && rm /tmp/bko-holt", check=True)
        # On stdin: sudo logs its command lines, and the journal goes to the stick.
        for f, pw in (("/run/sbk-pw", PW), ("/run/sbk-wrong", "wrong-password")):
            self.ssh(f"sudo sh -c 'umask 077; cat >{f}'", 30, check=True, input=pw)

    def tool(self, case: str, args: str, answer: str = "YES", timeout: int = 3600, env: str = "") -> tuple[int, str]:
        r = self.root(f"printf '%s\\n' {sh_quote(answer)} | {env} bko-stick-backup {args}; echo rc=$?", timeout)
        out = r.stdout + r.stderr
        with open(f"{self.a.work}/{case}.out", "a") as f:
            f.write(f"### bko-stick-backup {args} (answer {answer})\n{out}\n")
        m = re.search(r"^rc=(\d+)\s*$", r.stdout, re.M)
        return (int(m.group(1)) if m else -1), out

    def stop(self, timeout: int = 120) -> None:
        if self.proc.poll() is None:
            self.ssh("sudo systemctl poweroff", 20)
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.kill()
        self.console.close()

    def kill(self) -> None:
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()


def sh_quote(s: str) -> str:
    return "'" + s.replace("'", "'\\''") + "'"


def qimg(*args: str) -> None:
    subprocess.run(["qemu-img", *args], check=True, capture_output=True)


def put_holt(raw: str, holt: str) -> None:
    """HOLT as the bko-holt in RAW's BACKOTTER (partition 3), where copy_tools takes it
    from; as stick/add-ssh-key.sh writes its keys there."""
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", raw], capture_output=True, text=True, check=True).stdout)
    start = next(p["start"] for p in j["partitiontable"]["partitions"] if p["node"].endswith("3"))
    target = f"{raw}@@{start * 512}"
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    subprocess.run(["mdir", "-i", target, "::/backotter/bin/bko-holt"], check=True, capture_output=True, env=env)
    subprocess.run(["mcopy", "-o", "-i", target, holt, "::/backotter/bin/bko-holt"], check=True, capture_output=True, env=env)


def set_entry(a: argparse.Namespace, disk: str, entry: str | None) -> None:
    """Picks DISK's GRUB entry by its --id (docs/design/stick-backup-boot.md): "set
    bko_entry=ENTRY" and "export bko_entry" at the top of its EFI partition's
    boot/grub/grub.cfg (partition 2), which then sources the menu, whose hook makes ENTRY
    the default with a 1 s timeout.  UEFI only.  None: no bko_entry, the menu's own
    default.  DISK is a qcow2 (an overlay of the stick); partition 2 is where stick.raw
    has it (a first run's GPT keeps it there).  Only the EFI partition changes: read
    through the raw driver's offset and size, written back with qemu-io."""
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", f"{a.work}/stick.raw"], capture_output=True, text=True,
                                  check=True).stdout)
    p2 = next(p for p in j["partitiontable"]["partitions"] if p["node"].endswith("2"))
    start, size = p2["start"], p2["size"]
    esp, cfg = f"{disk}.esp", f"{disk}.grub.cfg"
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    for f in (esp, cfg):
        if os.path.exists(f):
            os.remove(f)
    try:
        # (qemu-img dd can't skip that far: "cannot skip to specified offset".)
        subprocess.run(["qemu-img", "convert", "--image-opts", "-O", "raw",
                        f"driver=raw,offset={start * 512},size={size * 512},file.driver=qcow2,"
                        f"file.file.filename={disk.replace(',', ',,')}", esp], check=True, capture_output=True)
        old = subprocess.run(["mtype", "-i", esp, "::/boot/grub/grub.cfg"], check=True, capture_output=True,
                             text=True, env=env).stdout
        kept = [ln for ln in old.splitlines(True) if not ln.startswith(("set bko_entry=", "export bko_entry"))]
        with open(cfg, "w") as f:
            f.write((f"set bko_entry={entry}\nexport bko_entry\n" if entry else "") + "".join(kept))
        subprocess.run(["mcopy", "-o", "-i", esp, cfg, "::/boot/grub/grub.cfg"], check=True, capture_output=True, env=env)
        subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {esp} {start * 512} {size * 512}", disk],
                       check=True, capture_output=True)
    finally:
        for f in (esp, cfg):
            if os.path.exists(f):
                os.remove(f)
    log(f"   {os.path.basename(disk)}: GRUB entry {entry or '(the default)'}")


def overlay(path: str, backing: str, size: str | None = None) -> str:
    if os.path.exists(path):
        os.remove(path)
    qimg("create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", os.path.abspath(backing), path, *([size] if size else []))
    return path


def own_data(path: str) -> int:
    """Bytes of data an overlay holds itself: what a boot wrote to it."""
    r = subprocess.run(["qemu-img", "map", "--output=json", path], capture_output=True, text=True, check=True)
    return sum(e["length"] for e in json.loads(r.stdout) if e.get("depth") == 0 and e.get("data"))


def usb(name: str, path: str, serial: str = "BKOSTICK") -> list[str]:
    return ["-drive", f"if=none,id={name},format=qcow2,file={path}",
            "-device", f"usb-storage,bus=usb.0,drive={name},serial={serial},bootindex=1"]


def two_sticks(stick: str, other: str) -> list[list[str]]:
    """STICK, the one booted (serial BKOSTICK), on USB root port 2, and OTHER (BKOOTHER),
    boot index 3 (the internal disk has 2), on port 1.  Both on USB, as real sticks, so that OTHER is an external
    disk to the tools; OTHER's boot index makes OVMF connect it, so that GRUB sees it.  Which one Linux numbers first is a race (usb-storage
    scans each a second after it enumerates); stick/boot-test.py --other-stick puts the
    other one on SATA to make it first every time, and behind a hub OVMF would ignore
    STICK's boot index."""
    return [["-drive", f"if=none,id=other,format=qcow2,file={other}",
             "-device", "usb-storage,bus=usb.0,port=1,drive=other,serial=BKOOTHER,bootindex=3"],
            ["-drive", f"if=none,id=stick,format=qcow2,file={stick}",
             "-device", "usb-storage,bus=usb.0,port=2,drive=stick,serial=BKOSTICK,bootindex=1"]]


# The sticks as the guest sees them: "SERIAL NAME" a line, in /sys/block order.
STICKS = "lsblk -dnro SERIAL,NAME | awk '$1 ~ /^BKO(STICK|OTHER)$/'"


def nvme2(path: str, serial: str = "BKODATA") -> list[str]:
    return ["-drive", f"if=none,id=data,format=qcow2,file={path}", "-device", f"nvme,drive=data,serial={serial}"]


def nvme(path: str, boot: bool = False) -> list[str]:
    return ["-drive", f"if=none,id=internal,format=qcow2,file={path}",
            "-device", "nvme,drive=internal,serial=BKOINTERNAL" + (",bootindex=2" if not boot else ",bootindex=1")]


class Results:
    def __init__(self, work: str):
        self.path = f"{work}/results.txt"
        self.fails: dict[str, list[str]] = {}

    def check(self, case: str, ok: bool, what: str) -> bool:
        line = f"{case} {'ok  ' if ok else 'FAIL'} {what}"
        log("  " + line)
        with open(self.path, "a") as f:
            f.write(line + "\n")
        self.fails.setdefault(case, [])
        if not ok:
            self.fails[case].append(what)
        return ok


def snapshots(vm: VM, booted: bool = False) -> int:
    """Snapshots on partition 4, by its label; BOOTED: the booted stick's (two sticks may
    both have a BKOBACKUP)."""
    dev = STICK_DEV + "; mount -o ro ${s}4" if booted else "mount -o ro LABEL=BKOBACKUP"
    r = vm.root(f"mkdir -p /mnt/sc && {dev} /mnt/sc && ls /mnt/sc/backups/machines/*/repo/snapshots | grep -c '^[0-9a-f]'; umount /mnt/sc")
    try:
        return int(r.stdout.strip().splitlines()[0])
    except (ValueError, IndexError):
        return -1


def refused_case(a: argparse.Namespace, res: Results, case: str, stick: str, internal: str, expect: str) -> None:
    vm = VM(a, case, [usb("stick", stick), nvme(internal)])
    try:
        if not res.check(case, vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        before = vm.root(FINGERPRINT).stdout
        disk_before = vm.root("sha256sum /dev/nvme0n1", 900).stdout.split()[:1] if case == "Q5" else None
        rc, out = vm.tool(case, "--password-file /run/sbk-pw")
        res.check(case, rc == 1 and re.search(expect, out) is not None, f"refused ({expect!r}), exit {rc}")
        res.check(case, "Nothing was written" in out, "says nothing was written")
        res.check(case, vm.root(FINGERPRINT).stdout == before, "stick regions byte-identical (sha256 in the guest)")
        if disk_before is not None:
            after = vm.root("sha256sum /dev/nvme0n1", 900).stdout.split()[:1]
            res.check(case, after == disk_before and bool(after), f"internal disk byte-identical (sha256 {after})")
    finally:
        vm.stop()
    res.check(case, own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check(case, own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


def restore(vm: VM, res: Results, case: str, home_check: str | None = None) -> None:
    """Restores the blank internal disk from partition 4 as bko-realworld-1a does."""
    script = r"""
set -u
mkdir -p /mnt/q4 && mount -o ro LABEL=BKOBACKUP /mnt/q4 || exit 9
M=$(ls -d /mnt/q4/backups/machines/*/ | head -n 1); M=${M%/}
L=(bko-holt load "$M/layout.json" --map nvme0n1=/dev/nvme0n1 --erase /dev/nvme0n1 --repo "$M/repo"
   --password-file /run/sbk-pw --snapshot latest:/mnt/bko-src --archiver /usr/local/bin/rustic-bko)
# As README.txt has it: --only-disk when this bko-holt's load takes it.
h=$(bko-holt load --help 2>&1)
if grep -qE '^ +--only-disk[ =]' <<<"$h"; then L+=(--only-disk nvme0n1); echo "only-disk=yes"; else echo "only-disk=no"; fi
export RUSTIC_STRICT_EXIT=true
"${L[@]}" >/run/q4-plan.txt 2>&1; echo "plan=$?"; tail -n 30 /run/q4-plan.txt
"${L[@]}" --through restore --commit >/run/q4-restore.txt 2>&1; echo "restore=$?"; tail -n 30 /run/q4-restore.txt
rustic-bko -r "$M/repo" --password-file /run/sbk-pw --no-cache --no-progress diff latest:/mnt/bko-src /mnt/bko-target >/run/q4-diff.txt 2>&1
echo "diff=$?"; tail -n 12 /run/q4-diff.txt
echo "changes=$(awk '
    /^(Files|Dirs|Symlinks|Others) *:/ {
        n += $7
        if ($1 == "Dirs") { n += ($5 > 1 ? $5 - 1 : 0) } else { n += $5 }
        if ($1 != "Others") { n += $9 }
    }
    /^T[[:space:]]/ { n++ }
    END { print n + 0 }' /run/q4-diff.txt)"
HOMECHECK
"${L[@]}" --through close --commit >/run/q4-close.txt 2>&1; echo "close=$?"; tail -n 20 /run/q4-close.txt
"${L[@]}" --only status 2>&1 | tail -n 5
umount /mnt/q4
""".replace("HOMECHECK", home_check or "")
    r = vm.root(script, 3600)
    out = r.stdout + r.stderr
    with open(f"{vm.a.work}/{case}.out", "a") as f:
        f.write("### restore\n" + out + "\n")
    for step in ("plan", "restore", "diff", "close"):
        res.check(case, f"{step}=0" in out, f"bko-holt load / rustic {step} exit 0")
    if vm.a.holt:
        res.check(case, f"only-disk={'yes' if vm.a.holt_only_disk else 'no'}" in out,
                  f"load {'with' if vm.a.holt_only_disk else 'without'} --only-disk, as --holt's bko-holt takes it")
    m = re.search(r"changes=(\d+)", out)
    res.check(case, m is not None and m.group(1) == "0", f"compare: {m.group(1) if m else '?'} unexpected differences")
    vm.root("cat /run/q4-diff.txt", 60)


def restored_boot(a: argparse.Namespace, res: Results, case: str, disk: str, extra: str = "") -> str:
    vm = VM(a, case + "-restored", [nvme(disk, True)])
    out = ""
    try:
        up = vm.wait_ssh(480, "root", a.guest_key)
        r = vm.ssh("findmnt -n -o SOURCE /; systemctl is-system-running; " + extra, 60, "root", a.guest_key)
        out = r.stdout
        res.check(case, up and "/dev/nvme0n1" in r.stdout, "the restored guest boots and answers over SSH")
        log(r.stdout.strip())
        vm.ssh("poweroff", 20, "root", a.guest_key)
        try:
            vm.proc.wait(timeout=120)
        except subprocess.TimeoutExpired:
            vm.kill()
    finally:
        vm.kill()
        vm.console.close()
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("img")
    ap.add_argument("guest_dir")
    ap.add_argument("luks_dir")
    ap.add_argument("work")
    ap.add_argument("--port", type=int, default=2691)
    ap.add_argument("--cases")
    ap.add_argument("--other-img", help="another make-img.sh --test build, for Q18")
    ap.add_argument("--old-img", help="an image from before the two-stick fix (no live-media=), for Q17")
    ap.add_argument("--holt", help="a bko-holt for the stick, in place of the image's")
    ap.add_argument("--keep-failed", action="store_true",
                    help="keep a failed case's disk images and overlays (and the bases) for debugging")
    a = ap.parse_args()
    a.holt_only_disk = False
    if a.holt:
        a.holt = os.path.abspath(a.holt)
        h = subprocess.run([a.holt, "load", "--help"], capture_output=True, text=True)
        a.holt_only_disk = re.search(r"^ +--only-disk[ =]", h.stdout + h.stderr, re.M) is not None
        a.holt_sha = subprocess.run(["sha256sum", a.holt], capture_output=True, text=True, check=True).stdout.split()[0]
        log(f"--holt {a.holt}: sha256 {a.holt_sha}, load {'takes' if a.holt_only_disk else 'has no'} --only-disk")
    skipped: list[str] = []
    if a.cases:
        cases = a.cases.split(",")
        for c, opt, img in (("Q17", "--old-img", a.old_img), ("Q18", "--other-img", a.other_img)):
            if c in cases and not img:
                ap.error(f"{c} needs {opt}")
        if "Q22" in cases and "Q21" not in cases:
            ap.error("Q22 needs Q21 (its stick is Q21's)")
    else:
        cases = [c for c in ALL if not (c == "Q17" and not a.old_img or c == "Q18" and not a.other_img)]
        for c, opt in (("Q17", "--old-img"), ("Q18", "--other-img")):
            if c not in cases:
                log(f"SKIP {c}: no {opt} given; {c} isn't run")
                skipped.append(c)
    a.work = os.path.abspath(a.work)
    os.makedirs(a.work, exist_ok=True)

    def disk_of(d: str) -> str:
        g = [x for x in glob.glob(os.path.join(d, "*.qcow2")) if "overlay" not in os.path.basename(x)]
        if len(g) != 1:
            sys.exit(f"want one qcow2 in {d}, found {g}")
        return g[0]
    guest, luks = disk_of(a.guest_dir), disk_of(a.luks_dir)
    a.guest_key = os.path.join(a.guest_dir, "id_ed25519")
    a.key = f"{a.work}/stick_key"
    a.vars = f"{a.work}/vars.fd"
    res = Results(a.work)
    w = a.work
    global JANITOR
    JANITOR = jan = Janitor(a, res)

    def case(c: str) -> bool:
        if c in cases:
            jan.case = c
        return c in cases

    # ---- The sticks --------------------------------------------------------------
    # Only the bases the cases asked for use (each is a copy of the image, ~1.3 GiB).
    need = {"stick.raw", "image-sector0", "stick-base.qcow2"}
    if any(c in cases for c in ("Q6", "Q23", "Q10", "Q15")):
        need.add("small-base.qcow2")
    if any(c in cases for c in ("Q10", "Q15")):
        need.add("q10-base.qcow2")
    if "Q7" in cases:
        need.add("foreign-base.qcow2")
    if not all(os.path.exists(f"{w}/{b}") for b in need):
        log("== making the sticks")
        if not os.path.exists(a.key):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", a.key], check=True)
        raw = f"{w}/stick.raw"
        subprocess.run(["cp", "--sparse=always", a.img, raw], check=True)
        subprocess.run([ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
        if a.holt:
            put_holt(raw, a.holt)
        with open(raw, "rb") as f:
            open(f"{w}/image-sector0", "wb").write(f.read(512))
        if "small-base.qcow2" in need:
            qimg("convert", "-O", "qcow2", raw, f"{w}/small-base.qcow2")
            qimg("resize", "-q", f"{w}/small-base.qcow2", "4G")
        if "q10-base.qcow2" in need:
            # Q10's: the image, and room for the guest without its /home only.
            shutil.copy(f"{w}/small-base.qcow2", f"{w}/q10-base.qcow2")
        if "foreign-base.qcow2" in need:
            # A partition 4 that isn't ours: sgdisk on the raw file, sector 0 kept.
            foreign = f"{w}/foreign.raw"
            subprocess.run(["cp", "--sparse=always", raw, foreign], check=True)
            os.truncate(foreign, 256 << 30)
            subprocess.run([SGDISK, "-e", foreign], check=True, capture_output=True)
            subprocess.run([SGDISK, "-a", "2048", "-n", "4:0:+2G", "-t", "4:8300", "-c", "4:DATA", foreign], check=True, capture_output=True)
            with open(foreign, "r+b") as f:
                f.write(open(f"{w}/image-sector0", "rb").read())
            qimg("convert", "-O", "qcow2", foreign, f"{w}/foreign-base.qcow2")
            os.remove(foreign)
        qimg("convert", "-O", "qcow2", raw, f"{w}/stick-base.qcow2")
        qimg("resize", "-q", f"{w}/stick-base.qcow2", "256G")
        # Kept: Q12 and Q20 write the image over a used stick again.
    # Q17's and Q18's other sticks: OLD_IMG's booted (an SSH key on it), IMG2's not.
    for c, img, base, key in (("Q17", a.old_img, "old-base.qcow2", True), ("Q18", a.other_img, "other-base.qcow2", False)):
        if c in cases and not os.path.exists(f"{w}/{base}"):
            raw = f"{w}/{base}.raw"
            subprocess.run(["cp", "--sparse=always", img, raw], check=True)
            if key:
                subprocess.run([ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
            qimg("convert", "-O", "qcow2", raw, f"{w}/{base}")
            qimg("resize", "-q", f"{w}/{base}", "256G")
            os.remove(raw)
    if not os.path.exists(a.vars):
        shutil.copy(f"{OVMF}/{VARS}", a.vars)
    stick = f"{w}/stick.qcow2"
    internal = f"{w}/internal.qcow2"

    # ---- Refusals ----------------------------------------------------------------
    # Each case's files go as it ends (jan.done), each base after its last case.
    if case("Q6"):
        refused_case(a, res, "Q6", overlay(f"{w}/q6-stick.qcow2", f"{w}/small-base.qcow2"),
                     overlay(f"{w}/q6-internal.qcow2", guest), r"the stick hasn't room")
        jan.done(("Q6",), "q6-*.qcow2")
    if case("Q23"):
        q23(a, res, guest)
        jan.done(("Q23",), "q23-*.qcow2")
    jan.bases_done("small-base.qcow2")
    if case("Q7"):
        refused_case(a, res, "Q7", overlay(f"{w}/q7-stick.qcow2", f"{w}/foreign-base.qcow2"),
                     overlay(f"{w}/q7-internal.qcow2", guest), r"partition 4 is named 'DATA'")
        jan.done(("Q7",), "q7-*.qcow2")
    jan.bases_done("foreign-base.qcow2")
    if case("Q5"):
        refused_case(a, res, "Q5", overlay(f"{w}/q5-stick.qcow2", f"{w}/stick-base.qcow2"),
                     overlay(f"{w}/q5-internal.qcow2", luks), r"holds (crypto_LUKS|LVM2_member)")
        jan.done(("Q5",), "q5-*.qcow2")

    # ---- The backup at boot (docs/design/stick-backup-boot.md) --------------------
    if case("Q21"):
        q21(a, res, guest, "Q22" in cases and case("Q22"))
        jan.done(("Q21", "Q22"), "q21-*.qcow2", "q22-*.qcow2")
    if case("Q24"):
        q24(a, res, guest)
        jan.done(("Q24",), "q24-*.qcow2")

    for c, fn in (("Q13", q13), ("Q16", q16), ("Q17", q17), ("Q18", q18), ("Q19", q19)):
        if case(c):
            fn(a, res, guest)
            jan.done((c,), f"{c.lower()}-*.qcow2")
        if c in ("Q17", "Q18"):
            jan.bases_done({"Q17": "old-base.qcow2", "Q18": "other-base.qcow2"}[c])

    # ---- Q1: the first run -------------------------------------------------------
    if case("Q1"):
        overlay(stick, f"{w}/stick-base.qcow2")
        overlay(internal, guest)
        vm = VM(a, "Q1", [usb("stick", stick), nvme(internal)])
        try:
            res.check("Q1", vm.wait_ssh(), "the stick boots and answers over SSH")
            vm.inject()
            before = vm.root(FINGERPRINT).stdout
            rc, out = vm.tool("Q1", "--dry-run --password-file /run/sbk-pw")
            res.check("Q1", rc == 0 and "Dry run: nothing was written." in out and "will be CREATED" in out,
                      f"--dry-run says what it would do, exit {rc}")
            rc, out = vm.tool("Q1", "--password-file /run/sbk-pw", answer="no")
            res.check("Q1", rc == 1 and "not confirmed" in out, f"answering no stops, exit {rc}")
            res.check("Q1", vm.root(FINGERPRINT).stdout == before, "--dry-run and no wrote nothing (sha256)")
            rc, out = vm.tool("Q1", "--password-file /run/sbk-pw")
            res.check("Q1", rc == 0 and "RESULT: PASS" in out, f"first run PASS, exit {rc}")
            res.check("Q1", out.rstrip().splitlines()[-2:-1] == [DONE] or DONE in out, "prints the Done line")
            first_run_checks(vm, res, "Q1", out)
        finally:
            vm.stop()

    # ---- Q2: BIOS boot of the grown stick ---------------------------------------
    if case("Q2"):
        vm = VM(a, "Q2-bios", [usb("stick", stick), nvme(internal)], uefi=False)
        try:
            ok = vm.wait_ssh()
            r = vm.root(STICK_DEV + "; lsblk -no NAME,PARTLABEL $s; test -d /sys/firmware/efi && echo EFI || echo BIOS")
            res.check("Q2", ok and "BIOS" in r.stdout and "BKOBACKUP" in r.stdout, "the grown stick boots under SeaBIOS")
        finally:
            vm.stop()

    # ---- Q2 (UEFI), Q8, Q3 -------------------------------------------------------
    if any(case(c) for c in ("Q2", "Q8", "Q3")):
        vm = VM(a, "Q3", [usb("stick", stick), nvme(internal)])
        try:
            ok = vm.wait_ssh()
            r = vm.root("test -d /sys/firmware/efi && echo EFI")
            res.check("Q2", ok and "EFI" in r.stdout, "the grown stick boots under OVMF")
            vm.inject()
            n0 = snapshots(vm)
            if "Q8" in cases:
                rc, out = vm.tool("Q8", "--password-file /run/sbk-wrong")
                res.check("Q8", rc == 1 and "password doesn't open" in out, f"wrong password refused, exit {rc}")
                res.check("Q8", "backing up" not in out and "Type YES" not in out, "refused before the confirmation and any backup")
                res.check("Q8", snapshots(vm) == n0, f"no new snapshot ({n0})")
            if "Q3" in cases:
                rc, out = vm.tool("Q3", "--password-file /run/sbk-pw")
                res.check("Q3", rc == 0 and "RESULT: PASS" in out and DONE in out, f"second run PASS, exit {rc}")
                res.check("Q3", "Partition 4 is there already" in out and re.search(r"rustic-bko .* init$", out, re.M) is None,
                          "reuses partition 4 and the repository (no init)")
                n1 = snapshots(vm)
                res.check("Q3", n1 == n0 + 1, f"snapshots {n0} -> {n1}")
        finally:
            vm.stop()

    if case("Q14"):
        q14(a, res, stick, internal)

    # ---- Q9: killed mid-backup, then a rerun ------------------------------------
    if case("Q9"):
        vm = VM(a, "Q9-kill", [usb("stick", stick), nvme(internal)])
        killed = False
        try:
            vm.wait_ssh()
            vm.inject()
            n0 = snapshots(vm)
            vm.root("printf 'YES\\n' | setsid nohup bko-stick-backup --password-file /run/sbk-pw >/run/q9.out 2>&1 &", 30)
            end = time.monotonic() + 900
            while time.monotonic() < end:
                if "==== backing up" in vm.root("cat /run/q9.out", 30).stdout:
                    time.sleep(8)
                    out = vm.root("cat /run/q9.out", 30).stdout
                    killed = "RESULT" not in out
                    vm.kill()
                    with open(f"{w}/Q9.out", "a") as f:
                        f.write("### the killed run, as far as it got\n" + out)
                    break
                time.sleep(2)
        finally:
            vm.kill()
            vm.console.close()
        res.check("Q9", killed, "QEMU killed during the backup step")
        vm = VM(a, "Q9-rerun", [usb("stick", stick), nvme(internal)])
        try:
            vm.wait_ssh()
            vm.inject()
            r = vm.root("mkdir -p /mnt/p && mount LABEL=BKOBACKUP /mnt/p && M=$(ls -d /mnt/p/backups/machines/*/ | head -n 1) && "
                        "rustic-bko -r $M/repo --password-file /run/sbk-pw --no-cache --no-progress check; echo check=$?; umount /mnt/p", 1800)
            with open(f"{w}/Q9.out", "a") as f:
                f.write("### rustic-bko check after the kill\n" + r.stdout + r.stderr)
            res.check("Q9", "check=0" in r.stdout, "the repository checks clean after the kill")
            rc, out = vm.tool("Q9", "--password-file /run/sbk-pw")
            res.check("Q9", rc == 0 and DONE in out, f"the rerun PASSes, exit {rc}")
            res.check("Q9", snapshots(vm) == n0 + 1, "one new snapshot")
        finally:
            vm.stop()

    # Q4 needs the stick only.
    jan.done(("Q1", "Q2", "Q8", "Q3", "Q14", "Q9"), "internal.qcow2")

    # ---- Q4: restore from partition 4, and boot it ------------------------------
    if case("Q4"):
        blank = f"{w}/q4-internal.qcow2"
        qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(guest)))
        vm = VM(a, "Q4", [usb("stick", stick), nvme(blank)])
        try:
            vm.wait_ssh()
            vm.inject()
            restore(vm, res, "Q4")
        finally:
            vm.stop()
        restored_boot(a, res, "Q4", blank)
    jan.done(("Q1", "Q2", "Q8", "Q3", "Q14", "Q9", "Q4"), "stick.qcow2", "q4-*.qcow2")

    for c, fn in (("Q11", q11), ("Q12", q12), ("Q20", q20), ("Q15", q15), ("Q10", q10)):
        if case(c):
            fn(a, res, guest)
            jan.done((c,), f"{c.lower()}-*.qcow2")
        if c == "Q20":
            # Q15's and Q10's sticks are made over q10-base.
            jan.bases_done("stick-base.qcow2", "stick.raw", "image-sector0")
        elif c == "Q10":
            jan.bases_done("q10-base.qcow2")

    jan.case = "the end"
    jan.finish()
    log("== results")
    bad = {c: f for c, f in res.fails.items() if f}
    for c in cases:
        log(f"{c}: {'FAIL: ' + '; '.join(bad[c]) if c in bad else ('PASS' if c in res.fails else 'not run')}")
    for c in skipped:
        log(f"{c}: SKIP (its image wasn't given)")
    return 1 if bad else 0


def virtual_size(path: str) -> int:
    r = subprocess.run(["qemu-img", "info", "--output=json", path], capture_output=True, text=True, check=True)
    return json.loads(r.stdout)["virtual-size"]


def q10(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick with room for the guest without its /home, which gets ~6 GiB of
    data in a user's folder first.  --exclude /home must pass, and the restore
    keep /home/<user> (empty, owner and mode as they were)."""
    w = a.work
    internal = overlay(f"{w}/q10-internal.qcow2", guest)
    # Seed /home/q10user in the guest itself, as root over its own SSH.
    vm = VM(a, "Q10-seed", [nvme(internal, True)])
    try:
        vm.wait_ssh(480, "root", a.guest_key)
        r = vm.ssh("set -e; id q10user >/dev/null 2>&1 || useradd -m -s /bin/bash q10user; chmod 0710 /home/q10user; "
                   "head -c 6G /dev/urandom >/home/q10user/big.bin; chown q10user: /home/q10user/big.bin; "
                   "stat -c '%n %U %G %a' /home/q10user /home/*; df -B1 --output=used / | tail -n 1; sync; echo seeded",
                   900, "root", a.guest_key)
        res.check("Q10", "seeded" in r.stdout, "seeded 6 GiB in /home/q10user")
        homes = r.stdout
        vm.ssh("poweroff", 20, "root", a.guest_key)
        vm.proc.wait(timeout=180)
    finally:
        vm.kill()
        vm.console.close()
    # Room: the image's ~1.2 GiB, plus what the system uses without /home,
    # plus the margin; not enough with /home.
    used = int(re.findall(r"^(\d+)$", homes, re.M)[-1])
    without = used - (6 << 30)
    need_without = without + without // 10 + (4 << 30)
    size = ((1300 << 20) + need_without + (3 << 30)) >> 20 << 20   # qemu-img wants whole sectors
    stick = overlay(f"{w}/q10-stick.qcow2", f"{w}/q10-base.qcow2")
    qimg("resize", "-q", stick, str(size))
    log(f"Q10: guest uses {used >> 20} MiB, {without >> 20} without /home; stick {size >> 20} MiB")
    vm = VM(a, "Q10", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        rc, out = vm.tool("Q10", "--password-file /run/sbk-pw", answer="")
        res.check("Q10", rc == 1 and "hasn't room" in out and "/home" in out, f"without --exclude: refused, /home offered, exit {rc}")
        rc, out = vm.tool("Q10", "--password-file /run/sbk-pw --exclude /home")
        res.check("Q10", rc == 0 and "RESULT: PASS" in out, f"--exclude /home: PASS, exit {rc}")
        res.check("Q10", re.search(r"Done, but /home \([^)]*\) was NOT backed up\.  Back it up separately\.", out) is not None,
                  "the final message names /home")
        r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && M=$(ls -d /mnt/p/backups/machines/*/ | head -n 1) && "
                    "grep -i 'not backed up' $M/README.txt; rustic-bko -r $M/repo --password-file /run/sbk-pw --no-cache --no-progress snapshots; umount /mnt/p", 300)
        res.check("Q10", "excluded:/home" in r.stdout, "snapshot tagged excluded:/home")
        res.check("Q10", re.search(r"NOT BACKED UP.*/home", r.stdout) is not None, "README.txt says so")
    finally:
        vm.stop()
    blank = f"{w}/q10-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(guest)))
    vm = VM(a, "Q10-restore", [usb("stick", stick), nvme(blank)])
    try:
        vm.wait_ssh()
        vm.inject()
        restore(vm, res, "Q10")
    finally:
        vm.stop()
    out = restored_boot(a, res, "Q10", blank, "stat -c '%n %U %G %a' /home/q10user /home/*; ls -A /home/q10user | wc -l")
    want = re.search(r"^/home/q10user \S+ \S+ \d+$", homes, re.M)
    res.check("Q10", want is not None and want.group(0) in out, f"/home/q10user restored with its owner and mode ({want.group(0) if want else '?'})")
    res.check("Q10", re.search(r"^0$", out, re.M) is not None, "/home/q10user restored empty")


def first_run_checks(vm: VM, res: Results, case: str, out: str) -> None:
    """Q1's checks of a stick after its first run PASSed (OUT: what the run printed): its GPT,
    sector 0, stick.json, partition 4's marker, README.txt and RESULT."""
    a, w = vm.a, vm.a.work
    r = vm.root(STICK_DEV + "; sgdisk -p $s; sgdisk -v $s; lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTLABEL $s; "
                "dd if=$s bs=512 count=1 status=none | sha256sum; "
                "mkdir -p /mnt/c && mount -o ro ${s}3 /mnt/c && cat /mnt/c/backotter/stick.json; "
                "cp /mnt/c/backotter/bin/bko-holt /root/q1-holt; umount /mnt/c; chmod 700 /root/q1-holt; "
                "h=$(/root/q1-holt load --help 2>&1); rm -f /root/q1-holt; echo \"holt-only-disk=$(grep -cE '^ +--only-disk[ =]' <<<\"$h\")\"; "
                "mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && cat /mnt/p/backotter-backup.json && "
                "btrfs subvolume list /mnt/p && find /mnt/p/backups -maxdepth 4 | head -n 40 && "
                "cat /mnt/p/backups/machines/*/README.txt && cat /mnt/p/backups/machines/*/logs/*/RESULT; "
                "btrfs filesystem df /mnt/p; umount /mnt/p")
    log(r.stdout)
    sec0 = subprocess.run(["sha256sum", f"{w}/image-sector0"], capture_output=True, text=True).stdout.split()[0]
    res.check(case, sec0 in r.stdout, "sector 0 is the image's, byte for byte")
    res.check(case, re.search(r"^\s*4\s.*BKOBACKUP", r.stdout, re.M) is not None, "partition 4 BKOBACKUP in the GPT")
    res.check(case, "No problems found" in r.stdout, "sgdisk -v finds no problems")
    sid = re.search(r'"stick_id": "([0-9a-f-]{36})"', r.stdout)
    res.check(case, sid is not None and r.stdout.count(sid.group(1)) >= 2, "stick_id in stick.json and backotter-backup.json")
    res.check(case, re.search(r"^PASS", r.stdout, re.M) is not None, "RESULT PASS saved on partition 4")
    # README.txt's restore command: --only-disk exactly when the stick's bko-holt load takes it.
    m = re.search(r"^holt-only-disk=(\d+)$", r.stdout, re.M)
    takes = m is not None and m.group(1) != "0"
    readme = re.search(r"--only-disk nvme0n1 ", r.stdout) is not None
    res.check(case, m is not None and readme == takes,
              f"README.txt {'has' if readme else 'has no'} --only-disk; the stick's bko-holt load "
              f"{'takes' if takes else 'has no'} it")
    if a.holt:
        res.check(case, a.holt_sha in out, "the run used --holt's bko-holt (its sha256 in the log)")


def first_run(vm: VM, res: Results, case: str, what: str = "first run", args: str = "") -> str:
    rc, out = vm.tool(case, "--password-file /run/sbk-pw " + args)
    res.check(case, rc == 0 and "RESULT: PASS" in out and DONE in out, f"{what} PASS, exit {rc}")
    return out


def q11(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A first run stopped right after adding partition 4 (the test hook);
    the rerun finishes the partition and passes."""
    w = a.work
    stick = overlay(f"{w}/q11-stick.qcow2", f"{w}/stick-base.qcow2")
    vm = VM(a, "Q11", [usb("stick", stick), nvme(overlay(f"{w}/q11-internal.qcow2", guest))])
    try:
        res.check("Q11", vm.wait_ssh(), "the stick boots and answers over SSH")
        vm.inject()
        rc, out = vm.tool("Q11", "--password-file /run/sbk-pw", env="BKO_STICK_BACKUP_TEST_STOP=after-partition")
        res.check("Q11", rc == 1 and "test hook: stopping after adding partition 4" in out, f"first run stopped by the hook, exit {rc}")
        r = vm.root(STICK_DEV + "; dd if=$s bs=512 count=1 status=none | sha256sum; blkid -p ${s}4; "
                    "mkdir -p /mnt/c && mount -o ro ${s}3 /mnt/c && ls -R /mnt/c/backotter/stick-backup; umount /mnt/c")
        sec0 = subprocess.run(["sha256sum", f"{w}/image-sector0"], capture_output=True, text=True).stdout.split()[0]
        res.check("Q11", sec0 in r.stdout, "sector 0 is the image's after the stop")
        res.check("Q11", "sector0" in r.stdout and "gpt-before.sgdisk" in r.stdout, "the old GPT and sector 0 saved on BACKOTTER")
        out = first_run(vm, res, "Q11", "the rerun")
        res.check("Q11", "finish the partition a stopped run left" in out, "the confirm screen names the unfinished partition")
    finally:
        vm.stop()
    vm = VM(a, "Q11-bios", [usb("stick", stick)], uefi=False)
    try:
        res.check("Q11", vm.wait_ssh(), "the stick still boots under SeaBIOS")
    finally:
        vm.stop()


def q12(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick with an old BKOBACKUP, the image written over it again: refused,
    nothing written, the old backups named; --wipe-old-backups passes."""
    w = a.work
    used = overlay(f"{w}/q12-used.qcow2", f"{w}/stick-base.qcow2")
    internal = overlay(f"{w}/q12-internal.qcow2", guest)
    vm = VM(a, "Q12-first", [usb("stick", used), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q12", "the stick's first run")
    finally:
        vm.stop()
    raw = f"{w}/stick.raw"
    subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {raw} 0 {os.path.getsize(raw)}", used],
                   check=True, capture_output=True)
    stick = overlay(f"{w}/q12-stick.qcow2", used)
    vm = VM(a, "Q12", [usb("stick", stick), nvme(internal)])
    try:
        res.check("Q12", vm.wait_ssh(), "the rewritten stick boots")
        vm.inject()
        r = vm.root(STICK_DEV + "; sfdisk -d $s | grep -c '^/dev'")
        res.check("Q12", r.stdout.strip() == "3", f"the rewritten stick's GPT has 3 partitions ({r.stdout.strip()})")
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool("Q12", "--password-file /run/sbk-pw")
        res.check("Q12", rc == 1 and "OLD BACKUPS ARE STILL ON THE STICK" in out and "--wipe-old-backups" in out,
                  f"refused, naming the old backups, exit {rc}")
        res.check("Q12", "Nothing was written" in out and vm.root(FINGERPRINT).stdout == before, "nothing written (sha256)")
    finally:
        vm.stop()
    res.check("Q12", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    vm = VM(a, "Q12-wipe", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        out = first_run(vm, res, "Q12", "--wipe-old-backups", "--wipe-old-backups")
        res.check("Q12", "formatted OVER the OLD BACKUPS" in out, "the confirm screen names the wipe")
    finally:
        vm.stop()


def q20(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A used stick with the image written over it again, over the old partition
    4's first superblock: the 2026-12-06 image's tail (xorriso's padding and the
    backup GPT) runs 0.19 MiB past the MiB where partition 4 starts, so it takes
    the superblock 64 KiB in, and only its mirror (64 MiB in) is left.  Refused,
    naming the mirror; the copy-off command the refusal prints copies the
    repository onto another disk, where it checks clean; nothing written to the
    stick; --wipe-old-backups passes."""
    w = a.work
    used = overlay(f"{w}/q20-used.qcow2", f"{w}/stick-base.qcow2")
    internal = overlay(f"{w}/q20-internal.qcow2", guest)
    vm = VM(a, "Q20-first", [usb("stick", used), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q20", "the stick's first run")
    finally:
        vm.stop()
    raw = f"{w}/stick.raw"
    size = os.path.getsize(raw)
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", raw], capture_output=True, text=True, check=True).stdout)
    end = max(p["start"] + p["size"] for p in j["partitiontable"]["partitions"]) * 512
    p4 = (end + (1 << 20) - 1) >> 20 << 20
    sb_end = p4 + (64 << 10) + 4096
    subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {raw} 0 {size}", used], check=True, capture_output=True)
    if size < sb_end:
        subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -z {size} {sb_end - size}", used], check=True, capture_output=True)
    log(f"   the image ({size} bytes) written over the used stick; partition 4 was at {p4}, its first superblock ends at "
        f"{sb_end}: " + (f"zeros from {size} to there" if size < sb_end else "the image's tail covers it"))
    stick = overlay(f"{w}/q20-stick.qcow2", used)
    data = f"{w}/q20-data.qcow2"
    qimg("create", "-q", "-f", "qcow2", data, "16G")
    vm = VM(a, "Q20", [usb("stick", stick), nvme(internal), nvme2(data)])
    try:
        res.check("Q20", vm.wait_ssh(), "the rewritten stick boots")
        vm.inject()
        r = vm.root(STICK_DEV + "; sfdisk -d $s | grep -c '^/dev'; blkid -p -O " + str(p4) + " $s; echo blkid=$?")
        res.check("Q20", r.stdout.split()[:1] == ["3"] and "blkid=2" in r.stdout,
                  f"the rewritten stick's GPT has 3 partitions, and blkid finds nothing where partition 4 was ({r.stdout.split()})")
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool("Q20", "--password-file /run/sbk-pw")
        res.check("Q20", rc == 1 and "OLD BACKUPS ARE STILL ON THE STICK" in out and "superblock's mirror" in out
                  and "--wipe-old-backups" in out and f"at byte {p4}," in out,
                  f"refused, naming the old backups at byte {p4} and the superblock's mirror, exit {rc}")
        res.check("Q20", "Nothing was written" in out, "says nothing was written")
        m = re.search(r"To copy its files off first \(this writes nothing to the stick\): (.+?) DIR, with DIR", out)
        res.check("Q20", m is not None, "the refusal gives a copy-off command")
        if m:
            log(f"   the copy-off command: {m.group(1)} DIR")
            r = vm.root("set -u; d=/dev/$(lsblk -dnro SERIAL,NAME | awk '$1 == \"BKODATA\" { print $2 }'); "
                        "mkfs.ext4 -q $d && mkdir -p /mnt/q20 && mount $d /mnt/q20 || exit 9; "
                        + re.sub(r"\bDIR\b", "/mnt/q20/copy", m.group(1)) + " /mnt/q20/copy; echo restore=$?; losetup -d $l; "
                        "M=$(ls -d /mnt/q20/copy/backups/machines/*/repo | head -n 1); du -sh $M; "
                        "rustic-bko -r $M --password-file /run/sbk-pw --no-cache --no-progress snapshots; "
                        "rustic-bko -r $M --password-file /run/sbk-pw --no-cache --no-progress check --read-data; echo check=$?; "
                        "umount /mnt/q20", 3600)
            with open(f"{w}/Q20.out", "a") as f:
                f.write("### the copy-off command, then rustic-bko check --read-data of the copy\n" + r.stdout + r.stderr + "\n")
            res.check("Q20", "restore=0" in r.stdout and "check=0" in r.stdout and re.search(r"^1 snapshot", r.stdout, re.M) is not None,
                      "the copy-off command copies the repository: one snapshot, check --read-data exit 0")
        res.check("Q20", vm.root(FINGERPRINT).stdout == before, "nothing written to the stick, by the run or the copy (sha256)")
    finally:
        vm.stop()
    res.check("Q20", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    vm = VM(a, "Q20-wipe", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        out = first_run(vm, res, "Q20", "--wipe-old-backups", "--wipe-old-backups")
        res.check("Q20", "formatted OVER the OLD BACKUPS" in out, "the confirm screen names the wipe")
    finally:
        vm.stop()


def q13(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A second disk with an ext4 in fstab whose journal needs replaying (not
    the root): refused, nothing written.  The journal is left dirty before
    the stick boots, as a crash would leave it: the seed boot shuts the data
    file system down (FS_IOC_SHUTDOWN) with a write in its journal, and
    powers off normally, so the root, which bko-stick-backup checks first,
    stays clean.  The stick's boot must not replay it (docs/design/ro-boot.md:
    casper used to probe-mount every partition, and a read-only ext4 mount
    replays its journal), so nothing on the stick writes the data disk."""
    w = a.work
    internal = overlay(f"{w}/q13-internal.qcow2", guest)
    data = f"{w}/q13-data.qcow2"
    qimg("create", "-q", "-f", "qcow2", data, "2G")
    vm = VM(a, "Q13-seed", [nvme(internal, True), nvme2(data)])
    # EXT4_IOC_SHUTDOWN (_IOR('X', 125, __u32)) with EXT4_GOING_FLAGS_LOGFLUSH:
    # what xfs_io's "shutdown -f" asks, for a guest without xfsprogs.
    py_shutdown = ("import fcntl, os, struct; fd = os.open('/data', os.O_RDONLY); "
                   "fcntl.ioctl(fd, 0x8004587D, struct.pack('I', 1))")
    try:
        vm.wait_ssh(480, "root", a.guest_key)
        # After the sync, one more write, so the journal holds a transaction
        # that isn't checkpointed when the file system goes down.
        r = vm.ssh("set -e; d=/dev/$(lsblk -dno NAME,SERIAL | awk '$2 == \"BKODATA\" { print $1 }'); "
                   "echo ',,L' | sfdisk -q --label gpt $d; udevadm settle; p=$(lsblk -lnpo NAME,TYPE $d | awk '$2 == \"part\" { print $1 }'); "
                   "mkfs.ext4 -q -F $p; mkdir -p /data; echo \"UUID=$(blkid -s UUID -o value $p) /data ext4 defaults 0 2\" >>/etc/fstab; "
                   "mount /data; head -c 10M /dev/urandom >/data/f; sync; echo dirty >/data/g; "
                   "if command -v xfs_io >/dev/null; then xfs_io -x -c 'shutdown -f' /data; "
                   f"else echo 'no xfs_io: the ioctl from python3'; python3 -c {sh_quote(py_shutdown)}; fi; "
                   "umount /data; echo $p; echo needs_recovery=$(dumpe2fs -h $p 2>/dev/null | grep -c needs_recovery || true); "
                   "sync; echo seeded", 300, "root", a.guest_key)
        res.check("Q13", "seeded" in r.stdout, "a data ext4 in fstab, shut down with its journal dirty")
        res.check("Q13", "needs_recovery=1" in r.stdout, "the data partition needs recovery before the stick boots (dumpe2fs -h)")
        log(r.stdout + r.stderr)
        vm.ssh("poweroff", 20, "root", a.guest_key)
        vm.proc.wait(timeout=180)
    finally:
        vm.kill()
        vm.console.close()
    data2 = overlay(f"{w}/q13-data2.qcow2", data)
    stick = overlay(f"{w}/q13-stick.qcow2", f"{w}/stick-base.qcow2")
    internal2 = overlay(f"{w}/q13-internal2.qcow2", internal)
    # The console log is appended to: only this boot's part counts.
    console = f"{w}/console-Q13.log"
    console_at = os.path.getsize(console) if os.path.exists(console) else 0
    vm = VM(a, "Q13", [usb("stick", stick), nvme(internal2), nvme2(data2)])
    try:
        res.check("Q13", vm.wait_ssh(), "the stick boots")
        vm.inject()
        # Read-only: dumpe2fs -h, dmesg and the console say whether the boot
        # replayed the journal ("recovery required on readonly filesystem").
        part = "$(lsblk -lnpo NAME,TYPE /dev/$(lsblk -dno NAME,SERIAL | awk '$2 == \"BKODATA\" { print $1 }') | awk '$2 == \"part\" { print $1 }')"
        r = vm.root(f"p={part}; echo needs_recovery=$(dumpe2fs -h $p 2>/dev/null | grep -c needs_recovery); "
                    "echo replayed=$(dmesg | grep -c 'recovery required'); sha256sum $p", 60)
        res.check("Q13", "needs_recovery=1" in r.stdout, "the data partition still needs recovery after the stick booted (dumpe2fs -h)")
        with open(console, "rb") as f:
            f.seek(console_at)
            replayed = b"recovery required" in f.read()
        res.check("Q13", "replayed=0" in r.stdout and not replayed,
                  "the boot replayed no journal (no \"recovery required\" in dmesg or on the console)")
        before = r.stdout.split()[-2] if r.stdout.split() else ""
        rc, out = vm.tool("Q13", "--password-file /run/sbk-pw")
        res.check("Q13", rc == 1 and re.search(r"nvme\dn1p1 wasn't shut down cleanly", out) is not None,
                  f"refused, naming the data partition, exit {rc}")
        res.check("Q13", "Nothing was written" in out, "says nothing was written")
        after = vm.root(f"sha256sum {part}", 60).stdout.split()
        res.check("Q13", bool(before) and after[:1] == [before], "the data partition byte-identical across the run (sha256)")
    finally:
        vm.stop()
    # The data disk too: with the journal left alone, nothing writes it at all.
    for f in (stick, internal2, data2):
        res.check("Q13", own_data(f) == 0, f"{os.path.basename(f)} holds no writes")


def two_stick_refusal(a: argparse.Namespace, res: Results, case: str, stick: str, other: str, internal: str,
                      expect: str, unplug: bool = False) -> None:
    """Boots STICK with OTHER plugged in too; bko-stick-backup must refuse (EXPECT) and
    write nothing, to either stick or the internal disk.  UNPLUG: then the stick that
    isn't /cdrom is taken away (deleted from Linux's view, as an unplug does), and a
    second run must still refuse: which stick the system came up from is the same."""
    vm = VM(a, case, two_sticks(stick, other) + [nvme(internal)])
    try:
        if not res.check(case, vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        r = vm.root(f"{STICKS}; cat /proc/cmdline; findmnt -nro SOURCE /cdrom", 60)
        log(r.stdout.strip())
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool(case, "--password-file /run/sbk-pw")
        res.check(case, rc == 1 and re.search(expect, out) is not None, f"refused ({expect!r}), exit {rc}")
        res.check(case, "Nothing was written" in out, "says nothing was written")
        res.check(case, vm.root(FINGERPRINT).stdout == before, "stick regions byte-identical (sha256 in the guest)")
        if unplug:
            r = vm.root(STICK_DEV + "; for d in $(lsblk -dnro SERIAL,NAME | awk '$1 ~ /^BKO(STICK|OTHER)$/ { print $2 }'); do "
                        "[ /dev/$d = $s ] || { echo \"unplugging $d\"; echo 1 >/sys/block/$d/device/delete; }; done; "
                        "sleep 2; lsblk -dnro SERIAL,NAME", 60)
            log(r.stdout.strip())
            res.check(case, "unplugging " in r.stdout and len(re.findall(r"^BKO(?:STICK|OTHER) ", r.stdout, re.M)) == 1,
                      "the stick that isn't /cdrom is gone from Linux's view")
            rc, out = vm.tool(case, "--password-file /run/sbk-pw")
            res.check(case, rc == 1 and "an earlier run in this boot stopped because of another BackOtter stick" in out,
                      f"with it unplugged, the next run is still refused, exit {rc}")
            res.check(case, vm.root(FINGERPRINT).stdout == before, "stick regions still byte-identical")
    finally:
        vm.stop()
    for f in (stick, other, internal):
        res.check(case, own_data(f) == 0, f"{os.path.basename(f)} holds no writes ({own_data(f)} bytes)")


def q16(a: argparse.Namespace, res: Results, guest: str) -> None:
    """An identical copy of the stick plugged in too: which one /cdrom is can't be
    told, so the run is refused; and still refused once the stick that isn't /cdrom is
    unplugged."""
    w = a.work
    two_stick_refusal(a, res, "Q16", overlay(f"{w}/q16-stick.qcow2", f"{w}/stick-base.qcow2"),
                      overlay(f"{w}/q16-copy.qcow2", f"{w}/stick-base.qcow2"),
                      overlay(f"{w}/q16-internal.qcow2", guest), r"an identical copy of this stick is plugged in",
                      unplug=True)


def q17(a: argparse.Namespace, res: Results, guest: str) -> None:
    """An older stick (no live-media=) booted, with a stick of this build plugged in:
    the system may be running from either, so the run is refused."""
    w = a.work
    two_stick_refusal(a, res, "Q17", overlay(f"{w}/q17-stick.qcow2", f"{w}/old-base.qcow2"),
                      overlay(f"{w}/q17-other.qcow2", f"{w}/stick-base.qcow2"),
                      overlay(f"{w}/q17-internal.qcow2", guest), r"another BackOtter stick is plugged in")


def q18(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick of another build plugged in too.  A boot that named the other stick's
    partition (live-media=, faked by a bind mount over /proc/cmdline) is refused;
    then a run passes, and only the booted stick grows."""
    w = a.work
    stick = overlay(f"{w}/q18-stick.qcow2", f"{w}/stick-base.qcow2")
    other = overlay(f"{w}/q18-other.qcow2", f"{w}/other-base.qcow2")
    internal = overlay(f"{w}/q18-internal.qcow2", guest)
    vm = VM(a, "Q18", two_sticks(stick, other) + [nvme(internal)])
    other_dev = "o=/dev/$(lsblk -dnro SERIAL,NAME | awk '$1 == \"BKOOTHER\" { print $2 }')"
    try:
        if not res.check("Q18", vm.wait_ssh(), "the stick boots and answers over SSH"):
            return
        vm.inject()
        r = vm.root(f"{STICKS}; cat /proc/cmdline; " + STICK_DEV + "; lsblk -dno SERIAL $s", 60)
        log(r.stdout.strip())
        res.check("Q18", r.stdout.strip().splitlines()[-1:] == ["BKOSTICK"], "/cdrom is on the booted stick")
        res.check("Q18", "live-media=/dev/disk/by-partuuid/" in r.stdout, "the boot named its partition (live-media=)")
        sticks = [ln.split()[0] for ln in r.stdout.splitlines() if ln.startswith("BKO") and len(ln.split()) == 2]
        log(f"Q18: Linux numbered the sticks {sticks}" + ("" if sticks[:1] == ["BKOOTHER"] else " (the booted one first)"))
        # A boot that named the other stick's partition 1.
        vm.root(f"{other_dev}; u=$(sfdisk --part-uuid $o 1); "
                "sed \"s|live-media=[^ ]*|live-media=/dev/disk/by-partuuid/$u|\" /proc/cmdline >/run/fake-cmdline && "
                "mount --bind /run/fake-cmdline /proc/cmdline && cat /proc/cmdline", 60, check=True)
        before = vm.root(FINGERPRINT).stdout
        rc, out = vm.tool("Q18", "--password-file /run/sbk-pw")
        vm.root("umount /proc/cmdline", 60, check=True)
        res.check("Q18", rc == 1 and "came up from another stick than the one the computer booted" in out,
                  f"a boot naming the other stick's partition is refused, exit {rc}")
        res.check("Q18", "Nothing was written" in out and vm.root(FINGERPRINT).stdout == before, "nothing written (sha256)")
        # The refusal stands for the rest of the boot; this boot's was faked, so it goes.
        r = vm.root("cat /run/backotter/refused-two-sticks && rm /run/backotter/refused-two-sticks", 60)
        res.check("Q18", r.returncode == 0 and "came up from another stick" in r.stdout,
                  "the refusal is noted for the rest of the boot (removed: the boot was faked)")
        first_run(vm, res, "Q18", "with the other stick plugged in, the run")
        r = vm.root(STICK_DEV + f"; lsblk -no NAME,PARTLABEL $s; {other_dev}; echo other; sfdisk -d $o | grep -c '^/dev'", 60)
        log(r.stdout.strip())
        res.check("Q18", "BKOBACKUP" in r.stdout.split("other")[0], "partition 4 BKOBACKUP on the booted stick")
        res.check("Q18", r.stdout.strip().splitlines()[-1:] == ["3"], "the other stick still has 3 partitions")
    finally:
        vm.stop()
    res.check("Q18", own_data(other) == 0, f"the other stick's overlay holds no writes ({own_data(other)} bytes)")


def q19(a: argparse.Namespace, res: Results, guest: str) -> None:
    """Two sticks of one image: S grown by a first run alone (sgdisk -G gave it its own
    GUIDs), T not.  S booted beside an ungrown T: the run passes on S, a second snapshot.
    T booted beside S: the run passes and grows T; then S booted beside that grown T: the
    run passes on S, a second snapshot.  Each time the other stick holds no writes (a
    fresh overlay over it), /cdrom is the booted one, and the boot's live-media= names
    the booted stick's partition 1 by its PARTUUID now."""
    w = a.work
    s1 = overlay(f"{w}/q19-s1.qcow2", f"{w}/stick-base.qcow2")
    vm = VM(a, "Q19-grow", [usb("stick", s1), nvme(overlay(f"{w}/q19-internal.qcow2", guest))])
    try:
        if not res.check("Q19", vm.wait_ssh(), "S boots alone and answers over SSH"):
            return
        vm.inject()
        before = vm.root(STICK_DEV + "; sfdisk --part-uuid $s 1", 60).stdout.strip()
        first_run(vm, res, "Q19", "S's first run, alone,")
        r = vm.root(STICK_DEV + "; sfdisk --part-uuid $s 1; ls -l /dev/disk/by-partuuid/; cat /run/backotter/moved-partuuids", 60)
        log(r.stdout.strip())
        after = r.stdout.split()[0] if r.stdout.split() else ""
        res.check("Q19", bool(before) and bool(after) and before.lower() != after.lower(),
                  f"the first run gave S's partition 1 a new PARTUUID ({before} -> {after})")
        # The same boot: one_stick takes this boot's live-media=, the old PARTUUID.
        rc, out = vm.tool("Q19", "--dry-run --password-file /run/sbk-pw")
        res.check("Q19", rc == 0 and "became" in out, f"a later run in the same boot isn't refused, exit {rc}")
    finally:
        vm.stop()

    def beside(name: str, booted: str, other: str, want_snapshots: int) -> None:
        internal = overlay(f"{w}/q19-internal-{name}.qcow2", guest)
        vm = VM(a, f"Q19-{name}", two_sticks(booted, other) + [nvme(internal)])
        try:
            if not res.check("Q19", vm.wait_ssh(), f"{name}: the stick boots and answers over SSH"):
                return
            vm.inject()
            r = vm.root(f"{STICKS}; cat /proc/cmdline; " + STICK_DEV + "; lsblk -dno SERIAL $s", 60)
            log(r.stdout.strip())
            res.check("Q19", r.stdout.strip().splitlines()[-1:] == ["BKOSTICK"], f"{name}: /cdrom is on the booted stick")
            # As Q18: the boot named the booted stick's partition 1, by its PARTUUID now.
            r = vm.root("b=/dev/$(lsblk -dnro SERIAL,NAME | awk '$1 == \"BKOSTICK\" { print $2 }'); "
                        "echo \"booted $(sfdisk --part-uuid $b 1)\"; "
                        "echo \"named $(tr ' ' '\\n' </proc/cmdline | sed -n 's|^live-media=/dev/disk/by-partuuid/||p')\"", 60)
            log(r.stdout.strip())
            got = dict(ln.split(" ", 1) for ln in r.stdout.strip().splitlines() if ln.startswith(("booted ", "named ")))
            booted, named = got.get("booted", "").strip().lower(), got.get("named", "").strip().lower()
            res.check("Q19", bool(named) and named == booted,
                      f"{name}: live-media= names the booted stick's partition 1 ({named or 'none'}; it is {booted or '?'})")
            first_run(vm, res, "Q19", f"{name}: the run")
            res.check("Q19", snapshots(vm, booted=True) == want_snapshots, f"{name}: {want_snapshots} snapshot(s) on the booted stick")
        finally:
            vm.stop()
        res.check("Q19", own_data(other) == 0, f"{name}: the other stick holds no writes ({own_data(other)} bytes)")

    beside("grown-S-beside-ungrown-T", overlay(f"{w}/q19-s1b.qcow2", s1),
           overlay(f"{w}/q19-t0.qcow2", f"{w}/stick-base.qcow2"), 2)
    t1 = overlay(f"{w}/q19-t1.qcow2", f"{w}/stick-base.qcow2")
    beside("T-beside-grown-S", t1, overlay(f"{w}/q19-s2.qcow2", s1), 1)
    beside("grown-S-beside-T", overlay(f"{w}/q19-s3.qcow2", f"{w}/q19-s2.qcow2"),
           overlay(f"{w}/q19-t2.qcow2", t1), 2)


def serial_vm(a: argparse.Namespace, case: str, name: str, base: str, stick_base: str, entry: str,
              internal: str) -> tuple[VM, str]:
    """BASE, an overlay of STICK_BASE whose GRUB entry is ENTRY, and the stick, an overlay of
    BASE, booted with INTERNAL, the serial console watched and typed on.  Returns the VM and
    the stick."""
    set_entry(a, overlay(base, stick_base), entry)
    stick = overlay(base.replace("-base.qcow2", "-stick.qcow2"), base)
    return VM(a, name, [usb("stick", stick), nvme(internal)], serial=True), stick


def type_password(vm: VM, twice: bool) -> None:
    """The password at bko-stick-backup's prompts, over the serial console."""
    vm.expect(r"New password: " if twice else r"The backup's password: ", timeout=600)
    vm.type(PW + "\n")
    if twice:
        vm.expect(r"The same again: ", timeout=60)
        vm.type(PW + "\n")


def save_out(a: argparse.Namespace, case: str, what: str, text: str) -> None:
    with open(f"{a.work}/{case}.out", "a") as f:
        f.write(f"### {what}\n{text}\n")


def q21(a: argparse.Namespace, res: Results, guest: str, q22: bool) -> None:
    """Q21: the backup entry, a first run typed at the serial console; Q22 (Q22): a later run
    from the console's menu item 5, booted from the rescue entry."""
    w = a.work
    internal = overlay(f"{w}/q21-internal.qcow2", guest)
    vm, stick = serial_vm(a, "Q21", "Q21", f"{w}/q21-base.qcow2", f"{w}/stick-base.qcow2", "bko-backup-serial", internal)
    try:
        i, _ = vm.expect(r"New password: ", MENU5, FAIL_SCREEN, timeout=900)
        if not res.check("Q21", i == 0, "the backup entry starts bko-stick-backup at boot, before any menu"):
            save_out(a, "Q21", "the serial console", vm.since(0))
            return
        vm.seen = 0     # type_password waits for that prompt itself
        type_password(vm, twice=True)
        vm.expect(r"Type YES to go ahead: ", timeout=600)
        vm.type("YES\n")
        i, _ = vm.expect(PASS_SCREEN, FAIL_SCREEN, MENU5, timeout=3600)
        out = vm.since(0)
        save_out(a, "Q21", "the serial console, boot to the result screen", out)
        res.check("Q21", i == 0 and "RESULT: PASS" in out and DONE in out,
                  "PASS, \"Done\", then the result screen \"Enter: power off   r: reboot   m: menu\"")
        res.check("Q21", KEYBOARD not in out, "no keyboard note on ttyS0 (the far terminal sends the characters)")
        res.check("Q21", vm.wait_ssh(), "the stick answers over SSH")
        r = vm.root("echo cmdline=$(cat /proc/cmdline); echo active=$(cat /sys/class/tty/console/active); "
                    "ls -d /run/backotter/boot-backup /run/backotter/boot-backup/ended; "
                    "echo runs=$(ls /run/backotter/stick-backup | wc -l); "
                    "echo tty1=$(systemctl is-active getty@tty1.service); "
                    "grep -aqF 'The backup is running on ttyS0.' /dev/vcs1 && echo tty1-says-running; "
                    "mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && "
                    "echo logdirs=$(ls -d /mnt/p/backups/machines/*/logs/*/ | wc -l); umount /mnt/p")
        log(r.stdout.strip())
        res.check("Q21", "bko.stick-backup" in r.stdout and "active=tty0 ttyS0" in r.stdout,
                  "bko.stick-backup on the command line; the primary console ttyS0")
        res.check("Q21", "runs=1" in r.stdout and "logdirs=1" in r.stdout and "/run/backotter/boot-backup/ended" in r.stdout,
                  "exactly one run (one log dir in RAM and one on partition 4)")
        res.check("Q21", "tty1=active" in r.stdout and "tty1-says-running" in r.stdout,
                  "tty1 ran the console too, which says \"The backup is running on ttyS0.\"")
        first_run_checks(vm, res, "Q21", out)
        vm.type("\n")
        try:
            vm.proc.wait(timeout=180)
            off = True
        except subprocess.TimeoutExpired:
            off = False
        res.check("Q21", off, "Enter on the result screen powers the VM off")
    finally:
        vm.kill()
        vm.console.close()
    # The restore, from a boot of the plain rescue entry (the menu's default).
    rstick = overlay(f"{w}/q21-rstick.qcow2", stick)
    set_entry(a, rstick, None)
    blank = f"{w}/q21-restored.qcow2"
    qimg("create", "-q", "-f", "qcow2", blank, str(virtual_size(guest)))
    vm = VM(a, "Q21-restore", [usb("stick", rstick), nvme(blank)])
    try:
        res.check("Q21", vm.wait_ssh(), "the rescue entry boots the grown stick")
        r = vm.root("test -e /run/backotter/boot-backup && echo started || echo none")
        res.check("Q21", "none" in r.stdout, "no run at boot from the rescue entry")
        vm.inject()
        restore(vm, res, "Q21")
    finally:
        vm.stop()
    restored_boot(a, res, "Q21", blank)
    if not q22:
        return

    # ---- Q22: a later run from menu item 5 --------------------------------------
    q22stick = overlay(f"{w}/q22-stick.qcow2", stick)
    set_entry(a, q22stick, "bko-rescue-serial")
    vm = VM(a, "Q22", [usb("stick", q22stick), nvme(internal)], serial=True)
    try:
        i, _ = vm.expect(MENU5, r"New password: |The backup's password: ", timeout=900)
        if not res.check("Q22", i == 0, "the rescue entry shows the menu, [1-5], and starts no run"):
            return
        res.check("Q22", "5) Back up this PC to this stick" in vm.since(0), "item 5 is on the menu")
        vm.wait_ssh()
        n0 = snapshots(vm)
        mark = vm.seen
        vm.type("5\n")
        type_password(vm, twice=False)
        vm.expect(r"Type YES to go ahead: ", timeout=600)
        vm.type("YES\n")
        i, _ = vm.expect(PASS_SCREEN, FAIL_SCREEN, MENU5, timeout=3600)
        out = vm.since(mark)
        save_out(a, "Q22", "the serial console, item 5 to the result screen", out)
        res.check("Q22", i == 0 and "RESULT: PASS" in out and DONE in out, "item 5's run PASSes, then the result screen")
        res.check("Q22", "Partition 4 is there already" in out, "it adds a snapshot to partition 4")
        res.check("Q22", KEYBOARD not in out, "no keyboard note on ttyS0")
        n1 = snapshots(vm)
        res.check("Q22", n0 >= 1 and n1 == n0 + 1, f"snapshots {n0} -> {n1}")
        vm.type("m\n")
        i, _ = vm.expect(MENU5, PASS_SCREEN, timeout=60)
        res.check("Q22", i == 0, "\"m\" returns to the menu")
        # On a VT the note comes right before the prompt: a --dry-run with tty3 as its
        # terminal (no one logs in there), its screen read from /dev/vcs3, then stopped.
        r = vm.root("setsid bash -c 'exec </dev/tty3 >/dev/tty3 2>&1; exec bko-stick-backup --dry-run' & p=$!; "
                    "for i in $(seq 120); do grep -aqF \"The backup's password:\" /dev/vcs3 2>/dev/null && break; "
                    "sleep 1; done; tr -s ' ' </dev/vcs3; echo; kill $p; wait $p; echo stopped=$?", 300)
        screen = r.stdout
        k, pw = screen.find(KEYBOARD), screen.find("The backup's password:")
        res.check("Q22", 0 <= k < pw and not screen[k + len(KEYBOARD):pw].strip(),
                  "on tty3 (a VT) the keyboard note is the line right before the password prompt")
    finally:
        vm.stop()


def q23(a: argparse.Namespace, res: Results, guest: str) -> None:
    """Q6's 4 GiB stick from the backup entry: the room refusal, at a terminal (where
    bko-stick-backup offers its folder menu: Stop), then the menu; nothing written."""
    w = a.work
    internal = overlay(f"{w}/q23-internal.qcow2", guest)
    vm, stick = serial_vm(a, "Q23", "Q23", f"{w}/q23-base.qcow2", f"{w}/small-base.qcow2", "bko-backup-serial", internal)
    try:
        i, _ = vm.expect(r"the stick hasn't room", MENU5, FAIL_SCREEN, timeout=900)
        if not res.check("Q23", i == 0, "started at boot, it finds the stick hasn't room"):
            save_out(a, "Q23", "the serial console", vm.since(0))
            return
        type_password(vm, twice=True)
        _, m = vm.expect(r"  (\d+)\. Stop\r?\n", timeout=600)
        vm.expect(r"Choose 1-\d+: ", timeout=60)
        vm.type(m.group(1).decode() + "\n")
        i, _ = vm.expect(FAIL_SCREEN, PASS_SCREEN, MENU5, timeout=600)
        out = vm.since(0)
        save_out(a, "Q23", "the serial console, boot to the result screen", out)
        res.check("Q23", i == 0 and "RESULT: FAIL: stopped; nothing was changed" in out
                  and "Nothing was written: the stick and the internal disks are as they were." in out,
                  "the reason, \"nothing was written\", then \"Enter: menu   r: reboot   p: power off\"")
        vm.type("\n")
        i, _ = vm.expect(MENU5, r"New password: ", timeout=60)
        res.check("Q23", i == 0, "Enter shows the menu")
    finally:
        vm.stop()
    res.check("Q23", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check("Q23", own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


def q24(a: argparse.Namespace, res: Results, guest: str) -> None:
    """"no" at the confirm screen of the run at boot; then the console ended and started
    again (^D at the menu: systemd restarts its getty) starts no second run."""
    w = a.work
    internal = overlay(f"{w}/q24-internal.qcow2", guest)
    vm, stick = serial_vm(a, "Q24", "Q24", f"{w}/q24-base.qcow2", f"{w}/stick-base.qcow2", "bko-backup-serial", internal)
    try:
        type_password(vm, twice=True)
        vm.expect(r"Type YES to go ahead: ", timeout=600)
        vm.type("no\n")
        i, _ = vm.expect(FAIL_SCREEN, PASS_SCREEN, MENU5, timeout=600)
        out = vm.since(0)
        save_out(a, "Q24", "the serial console, boot to the result screen", out)
        res.check("Q24", i == 0 and "not confirmed; nothing was changed" in out,
                  "\"not confirmed; nothing was changed\", then the failure's result screen")
        res.check("Q24", KEYBOARD not in out, "no keyboard note on ttyS0")
        vm.type("\n")
        i, _ = vm.expect(MENU5, r"New password: ", timeout=60)
        res.check("Q24", i == 0, "Enter shows the menu")
        res.check("Q24", vm.wait_ssh(), "the stick answers over SSH")
        restarts = "systemctl show -p NRestarts --value serial-getty@ttyS0.service"
        r0 = vm.root(restarts).stdout.strip()
        vm.type("\x04")
        i, _ = vm.expect(MENU5, r"New password: ", timeout=120)
        time.sleep(10)
        later = vm.out[vm.seen:].decode(errors="replace")
        r = vm.root(f"echo restarts=$({restarts}); echo runs=$(ls /run/backotter/stick-backup | wc -l)")
        log(f"   NRestarts {r0} -> {r.stdout.strip()}")
        res.check("Q24", i == 0 and "New password" not in later, "after ^D the console starts again with the menu")
        m = re.search(r"restarts=(\d+)", r.stdout)
        res.check("Q24", m is not None and r0.isdigit() and int(m.group(1)) > int(r0),
                  f"systemd restarted the serial getty (NRestarts {r0} -> {m.group(1) if m else '?'})")
        res.check("Q24", "runs=1" in r.stdout, "exactly one run in this boot")
    finally:
        vm.stop()
    res.check("Q24", own_data(stick) == 0, f"stick overlay holds no writes ({own_data(stick)} bytes)")
    res.check("Q24", own_data(internal) == 0, f"internal overlay holds no writes ({own_data(internal)} bytes)")


def q14(a: argparse.Namespace, res: Results, stick: str, internal: str) -> None:
    """A second run while one is going: refused; the first still passes."""
    vm = VM(a, "Q14", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        vm.root("printf 'YES\\n' | setsid nohup bko-stick-backup --password-file /run/sbk-pw >/run/q14.out 2>&1 &", 30)
        end = time.monotonic() + 900
        while time.monotonic() < end and "==== backing up" not in vm.root("cat /run/q14.out", 30).stdout:
            time.sleep(2)
        rc, out = vm.tool("Q14", "--dry-run --password-file /run/sbk-pw")
        res.check("Q14", rc == 2 and "another run of bko-stick-backup or bko-realworld-1a is going" in out,
                  f"a second run (--dry-run) is refused, exit {rc}")
        end = time.monotonic() + 1800
        while time.monotonic() < end:
            first = vm.root("cat /run/q14.out", 30).stdout
            if "RESULT:" in first and ("Done" in first or "FAIL" in first):
                break
            time.sleep(5)
        with open(f"{a.work}/Q14.out", "a") as f:
            f.write("### the first run\n" + first)
        res.check("Q14", "RESULT: PASS" in first and DONE in first, "the first run still passes")
    finally:
        vm.stop()


def q15(a: argparse.Namespace, res: Results, guest: str) -> None:
    """A stick with room for the first run and little more: the system uses
    more than half the free space left, and the second run still passes."""
    w = a.work
    internal = overlay(f"{w}/q15-internal.qcow2", guest)
    stick = overlay(f"{w}/q15-stick.qcow2", f"{w}/q10-base.qcow2")
    vm = VM(a, "Q15-size", [usb("stick", f"{w}/q15-stick.qcow2"), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        rc, out = vm.tool("Q15", "--dry-run --password-file /run/sbk-pw")
        m = re.search(r"the system uses \((\d+) MiB\)|estimate: what the system uses \((\d+) MiB", out)
        used = int(next(g for g in m.groups() if g)) << 20 if m else 6 << 30
    finally:
        vm.stop()
    size = ((1300 << 20) + used + used // 10 + (4 << 30) + (512 << 20)) >> 20 << 20
    qimg("resize", "-q", stick, str(size))
    log(f"Q15: guest uses {used >> 20} MiB; stick {size >> 20} MiB")
    vm = VM(a, "Q15", [usb("stick", stick), nvme(internal)])
    try:
        vm.wait_ssh()
        vm.inject()
        first_run(vm, res, "Q15", "the first run")
        r = vm.root("mkdir -p /mnt/p && mount -o ro LABEL=BKOBACKUP /mnt/p && df -B1 --output=avail /mnt/p | tail -n 1; umount /mnt/p")
        free = int(r.stdout.split()[0]) if r.stdout.split() else 0
        res.check("Q15", used * 2 > free > 0, f"the system uses {used >> 20} MiB, over half the {free >> 20} MiB free")
        out = first_run(vm, res, "Q15", "the second run")
        res.check("Q15", "hasn't room" not in out and "estimate: 4 GiB + what grew" in out, "no menu, the later-run estimate in the log")
    finally:
        vm.stop()


if __name__ == "__main__":
    # Started in the background, SIGINT is ignored: SIGTERM stops it, guests too.
    import signal
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        sys.exit(main())
    finally:
        # A crash mustn't leave a guest running.
        for v in VM.running:
            if v.proc.poll() is None:
                v.proc.kill()
                v.proc.wait()
        # Nor its disk images (unless --keep-failed).
        if JANITOR is not None and not JANITOR.stop.is_set():
            JANITOR.finish(crashed=True)
