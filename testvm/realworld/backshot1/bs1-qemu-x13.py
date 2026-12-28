#!/usr/bin/env python3
"""Rehearse MidnightBSD's hardware run on the X13 (G7) in QEMU, step by step
as docs/design/midnightbsd.md, "The run", writes it down.

Usage: bs1-qemu-x13.py [--port N] [--rounds N] IMG MEDIA_DIR TOP WORK_DIR

bs1-qemu-bsd.py rehearses the lane on a disk that was blank or held one of
the lane's own installs.  This starts from what the X13 has (read 2026-12-27):
a disk of its size with FreeBSD 15.2 on ZFS as bsdinstall lays it out for
BIOS and UEFI (efi, freebsd-boot, 2 GiB of swap, zroot), that system's boot
entry in the firmware, its pool last used by another system, and a lane
drive of the 16 GB stick's size that still is the FreeBSD installer.

IMG is a FreeBSD rescue image (the release's will do: SSH alone is used),
MEDIA_DIR FreeBSD 15.2's memstick and its checksums, TOP the run's directory
(tools/ is TOOLS_DIR, tool-root/ TOOL_ROOT), which is only read.  Everything
is written in WORK_DIR.

  seed      freebsd-bootstrap-qemu.sh installs that FreeBSD, from a copy of
            this tree whose freebsd-bootstrap.sh asks for the X13's layout
  the run   the installed FreeBSD is up; the stick is started once by the
            firmware's own entry for it (F12); the lane drive goes in then;
            find-rescue, format-lane, stage --rescue, the bootstrap (ufs),
            reboot, wait-host, adopt, restart, tools, stage, preflight,
            phase1, cycle
  network   the restored disk again, with an Intel port without a link and a
            USB network adapter, as the X13 has: the adapter's driver is
            loaded by itself, and a port whose link comes up after the boot
            gets its address.  QEMU has no ASIX adapter, and its own tells
            the system of no link, so devd asks for no address on it: SSH
            goes by the Intel port, its link switched on late

Under `cmp-run.sh --reserve 13 6`, from /mnt/bko-ram.  Exits 0 and prints
PASS if all of it held.
"""

import argparse
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True     # none in the checkout
TREE = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
spec = importlib.util.spec_from_file_location("bs1_qemu_bsd", os.path.join(HERE, "bs1-qemu-bsd.py"))
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
check, SERIAL, LANE, STICK, B = lane.check, lane.SERIAL, lane.LANE, lane.STICK, lane.B

LAYOUT = "midnightbsd-ufs"
# The X13's, read over SSH 2026-12-27: diskinfo's size, gpart show's table;
# the 16 GB stick's sectors, from its boot messages.
NVME_BYTES = 256060514304
X13_TABLE = [(40, 532480, "efi"), (532520, 1024, "freebsd-boot"), (534528, 4194304, "freebsd-swap"), (4728832, 495388672, "freebsd-zfs")]
LANE_BYTES = 31948800 * 512
# The seed's edits: (file, from, to), each found exactly once.
SEED_EDITS = (
    ("testvm/realworld/freebsd-bootstrap.sh", "ZFSBOOT_BOOT_TYPE=UEFI\"", "ZFSBOOT_BOOT_TYPE=BIOS+UEFI\""),
    ("testvm/realworld/freebsd-bootstrap.sh", "ZFSBOOT_SWAP_SIZE=8g\"", "ZFSBOOT_SWAP_SIZE=2g\""),
    ("testvm/realworld/freebsd-bootstrap-qemu.sh", "MEM=4096 NVME_SIZE=24G", f"MEM=4096 NVME_SIZE={NVME_BYTES}"),
    ("testvm/realworld/freebsd-bootstrap-qemu.sh", "one BE ($bes), swap on nda0p2\"", "one BE ($bes), swap on nda0p3\""),
    ("testvm/realworld/freebsd-bootstrap-qemu.sh", "&& grep -qE '^/dev/nda0p2[[:space:]]' '$W/$L-facts.txt' && test", "&& grep -qE '^/dev/nda0p3[[:space:]]' '$W/$L-facts.txt' && test"),
)


def gpt_table(text):
    """`gpart show DISK`: [(start, size, type)] of its partitions."""
    return [(int(m.group(1)), int(m.group(2)), m.group(3))
            for m in re.finditer(r"^\s+(\d+)\s+(\d+)\s+\d+\s+(\S+)", text, re.M)]


def stick_entry(nv, serial):
    """The firmware's own boot entry for the USB disk SERIAL, or None."""
    return next((n for n, (_, d) in sorted(nv["entries"].items()) if serial in d and "USB" in d.upper()), None)


def seed(a):
    """WORK_DIR as freebsd-bootstrap-qemu.sh leaves it, with the X13's
    FreeBSD on the NVMe disk; then the lane drive as the installer stick."""
    src = os.path.join(a.work, "seed-tree")
    shutil.copytree(TREE, src, symlinks=True, ignore=shutil.ignore_patterns("corpus", "target", ".git"))
    for name, old, new in SEED_EDITS:
        p = os.path.join(src, name)
        with open(p) as f:
            text = f.read()
        if text.count(old) != 1:
            sys.exit(f"bs1-qemu-x13: {name} has {text.count(old)} times {old!r}, not once")
        with open(p, "w") as f:
            f.write(text.replace(old, new))
    env = dict(os.environ, WITH_MIDNIGHTBSD="1", FREEBSD_RELEASE="15.2", MIDNIGHTBSD_MEDIA=os.path.join(a.tools, "midnightbsd", "media"),
               HOLT=os.path.join(a.tools, "bko-holt"), RUSTIC=os.path.join(a.tools, "rustic-bko"))
    with open(os.path.join(a.work, "seed.log"), "w") as f:
        r = subprocess.run(["bash", os.path.join(src, "testvm/realworld/freebsd-bootstrap-qemu.sh"), "zfs", a.img, a.media, a.work, str(a.port)],
                           stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT, env=env)
    with open(os.path.join(a.work, "seed.log")) as f:
        print("".join(f"  | {ln}" for ln in f if ln.startswith(("  FAIL", "FAILED", "PASS", "freebsd-bootstrap-qemu:"))), end="", flush=True)
    shutil.rmtree(src)
    if not check(r.returncode == 0, "the X13's FreeBSD 15.2 is installed and boots (seed.log)"):
        return False
    # The 16 GB stick: the installer's image on it, the rest of it empty.
    lane_raw = os.path.join(a.work, "lane.raw")
    os.remove(lane_raw)
    subprocess.run(["cp", "--sparse=always", os.path.join(a.media, "FreeBSD-15.2-RELEASE-amd64-memstick.img"), lane_raw], check=True)
    os.chmod(lane_raw, 0o644)
    os.truncate(lane_raw, LANE_BYTES)
    shutil.rmtree(os.path.join(a.work, "tools"))
    shutil.rmtree(os.path.join(a.work, "state"))
    os.makedirs(os.path.join(a.work, "state"))
    return True


class X13(lane.Rehearsal):
    def start(self, usbnet=False, sticks=True):
        w, port = self.w, self.a.port
        sock = os.path.join(w, "mon.sock")
        if os.path.exists(sock):
            os.remove(sock)
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "4096", "-display", "none",
               "-machine", "q35", "-monitor", f"unix:{sock},server=on,wait=off",
               "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={lane.OVMF}/OVMF_CODE_4M.fd",
               "-drive", f"if=pflash,format=raw,unit=1,file={w}/vars.fd",
               "-device", "usb-ehci,id=ehci", "-device", "virtio-rng-pci",
               "-drive", f"if=none,id=internal,format=qcow2,file={w}/internal.qcow2,discard=unmap",
               "-device", f"nvme,drive=internal,serial={SERIAL}"]
        if sticks:
            cmd += ["-drive", f"if=none,id=stick,format=qcow2,file={w}/stick.qcow2",
                    "-device", f"usb-storage,bus=ehci.0,drive=stick,serial={STICK}"]
        fwd = f"hostfwd=tcp:127.0.0.1:{port}-:22"
        if usbnet:
            cmd += ["-netdev", f"user,id=em,{fwd}", "-device", f"e1000e,netdev=em,mac={lane.MAC}",
                    "-device", "piix3-usb-uhci,id=uhci", "-netdev", "user,id=ue",
                    "-device", "usb-net,bus=uhci.0,netdev=ue,mac=c8:a3:62:50:99:10"]
        else:
            cmd += ["-nic", f"user,model=e1000e,mac={lane.MAC},{fwd}"]
        self.qlog = open(os.path.join(w, "qemu-lane.log"), "ab")
        self.vm = subprocess.Popen(["python3", lane.CONSOLE_BOOT, self.log_path, self.pw, "--", *cmd, "-serial", "stdio"],
                                   stdin=subprocess.DEVNULL, stdout=self.qlog, stderr=subprocess.STDOUT)
        for _ in range(30):
            if os.path.exists(sock):
                break
            time.sleep(1)
        if usbnet:
            self.mon.cmd("set_link em off")

    def step(self, what, *args, want=0, has=(), timeout=1800):
        """One of the runbook's commands; the seconds it took are shown."""
        t0 = time.monotonic()
        rc, out = self.drv(*args, timeout=timeout)
        ok = rc == want and all(x in out for x in has)
        check(ok, f"{what} ({int(time.monotonic() - t0)} s)" + ("" if ok else f": exit {rc}, wanted {want}, saying {list(has)}"))
        return ok, out

    def freebsd(self):
        """The X13 as it is: its FreeBSD up from the disk, then F12."""
        if not check(self.wait_user("root", 900), "the X13's FreeBSD boots from the disk by its own entry"):
            return False
        _, out = self.on("root", "gpart show nda0; zpool list -H -o name,health; efibootmgr -v", 60)
        with open(os.path.join(self.w, "freebsd-before.txt"), "w") as f:
            f.write(out)
        table = gpt_table(out)
        check(table == X13_TABLE, f"its partitions are the X13's, sector for sector ({table})")
        nv = self.nv("root")
        n = stick_entry(nv, STICK) if nv else None
        if not check(n is not None and lane.labelled(nv, "FreeBSD") != [], f"the firmware has FreeBSD's entry and one of its own for the stick (Boot{n})"):
            return False
        # F12: that entry, once.  The pool stays as a running system left it.
        self.on("root", f"efibootmgr -n -b {n} && (sleep 1; shutdown -r now) </dev/null >/dev/null 2>&1 &", 30)
        time.sleep(20)
        return check(self.wait_user("backotter", 600), "F12: the stick is up")

    def plug_lane(self):
        self.lane_n += 1
        n = self.lane_n
        self.mon.cmd(f"drive_add 0 if=none,id=lane{n},format=raw,file={self.w}/lane.raw,discard=unmap")
        self.mon.cmd(f"device_add usb-storage,bus=ehci.0,drive=lane{n},serial={LANE},id=lanedev{n}")
        time.sleep(10)

    def install(self):
        fp0 = self.fingerprint()
        ok, _ = self.step("find-rescue", "find-rescue", has=("RESCUE=127.0.0.1",))
        if not ok:
            return False
        # Before the lane drive is in: refused, nothing touched.
        self.step("format-lane without the drive is refused", "format-lane", LANE, "--yes", want=1)
        self.plug_lane()
        self.step("format-lane shows the drive, writes nothing", "format-lane", LANE, has=("nothing written",))
        if not self.step("format-lane --yes", "format-lane", LANE, "--yes", has=("LANE-FORMATTED /dev/ufs/BS1BSD",))[0]:
            return False
        if not self.step("stage --rescue", "stage", "--rescue", self.a.tools)[0]:
            return False
        check(self.fingerprint() == fp0, "the disk is untouched up to here")
        # What tells a person whose disk it is, read-only.
        rc, out = self.on("backotter", "mdo gpart show nda0; mdo zpool import", 120)
        with open(os.path.join(self.w, "whose-disk.txt"), "w") as f:
            f.write(out)
        check(rc == 0 and "pool: zroot" in out, "the stick shows the disk's FreeBSD pool, not imported (whose-disk.txt)")
        nv0 = self.nv("backotter")
        t0 = time.monotonic()
        rc, out = self.on("backotter", lane.bootstrap_for(LAYOUT, host="x13")["cmd"], 300)
        with open(os.path.join(self.w, "bootstrap.start"), "w") as f:
            f.write(out)
        if not check(rc == 0, f"midnightbsd-bootstrap.sh started over the user's FreeBSD, by the serial alone: {out.strip().splitlines()[-1:]}"):
            return False
        st = ""
        while not st and time.monotonic() - t0 < 2400:
            time.sleep(10)
            rc, out = self.on("backotter", "mdo cat /var/run/backotter/midnightbsd-install.exit 2>/dev/null; true", 30)
            st = out.strip() if rc == 0 else ""
        _, log = self.on("backotter", "mdo cat /var/run/backotter/midnightbsd-install.out", 60)
        with open(os.path.join(self.w, "bootstrap.log"), "w") as f:
            f.write(log)
        if not check(st == "0" and "BKO-MIDNIGHTBSD-INSTALL-OK" in log, f"the install ended well ({int(time.monotonic() - t0)} s)"):
            return False
        old, gone, nv = lane.labelled(nv0, "FreeBSD"), lane.deleted_entries(log), self.nv("backotter")
        check(bool(old) and gone == old and not lane.labelled(nv, "FreeBSD"), f"FreeBSD's boot entry is deleted (had {old}, deleted {gone})")
        ours = lane.labelled(nv, "MidnightBSD")
        check(len(ours) == 1 and nv["next"] == ours[0], f"one MidnightBSD entry, BootNext ({ours})")
        check("nda0p4: ZFS labels cleared" in log, "FreeBSD's ZFS labels are cleared")
        return True

    def run(self):
        self.step("reboot", "reboot")
        if not self.step("wait-host: MidnightBSD answers", "wait-host", has=("MidnightBSD 4.1.0",))[0]:
            return False
        _, out = self.on("root", "zpool import 2>&1; for p in 1 2 3; do echo \"LABELS p$p $(zdb -l /dev/nvd0p$p 2>&1 | grep -c \"name: 'zroot'\")\"; done; gpart show nvd0; "
                                 "kldxref -dv /boot/kernel 2>/dev/null | grep -i axge; ls /boot/kernel/if_axge.ko /boot/kernel/uether.ko; sysrc devmatch_enable", 120)
        with open(os.path.join(self.w, "midnightbsd-after.txt"), "w") as f:
            f.write(out)
        check("pool: " not in out and re.findall(r"^LABELS p[123] ([0-9]+)$", out, re.M) == ["0"] * 3, "no ZFS pool or label is left on the disk")
        # (The restart: MidnightBSD's second boot writes /etc/host.conf anew,
        # as its first one changed /etc/nsswitch.conf after it.  With the
        # backup taken before that, verify finds the file changed.)
        for what, args, has in (("adopt", ("adopt",), ()), ("restart", ("restart",), ("MidnightBSD 4.1.0",)), ("tools --from", ("tools", "--from", self.a.tool_root), ("TOOLS_MB=",)),
                                ("stage", ("stage", self.a.tools), ("is current",)), ("preflight", ("preflight",), ("UNLOCK=none", "PREFLIGHT OK"))):
            if not self.step(what, *args, has=has, timeout=2400)[0]:
                return False
        ok, out = self.step("phase1", "phase1", has=("RUN=midnightbsd-4.1.0-",), timeout=3600)
        if not ok:
            return False
        run = re.findall(r"^RUN=(\S+)$", out, re.M)[-1]
        n = self.a.rounds
        ok, out = self.step(f"cycle {run} {n}", "cycle", run, str(n), "--erase-serial", SERIAL, timeout=n * 4 * 3600)
        check(len(re.findall(r"^=== round [0-9]+ of [0-9]+: PASS", out, re.M)) == n, "every round's verify: PASS")
        self.churn_of(LAYOUT, run)
        check(not any(ps for _, ps in self.churn_seen.get("unexpected", [])), "no difference outside the churn lists")
        nv = self.nv("root")
        check(nv is not None and len(lane.labelled(nv, "MidnightBSD")) == 1 and not lane.labelled(nv, lane.RESCUE_LABEL) and nv["next"] is None,
              "at the end: one MidnightBSD entry, no \"BKO rescue\", no BootNext")
        self.step("release-drive", "release-drive")
        return True

    def network(self):
        """The restored system with a USB adapter, its own port's link late."""
        self.log_path = os.path.join(self.w, "console-usbnet.log")
        self.start(usbnet=True, sticks=False)
        try:
            for _ in range(60):
                if b"login:" in self.console():
                    break
                time.sleep(5)
            if not check(re.search(rb"ue0: Ethernet address: c8:a3:62:50:99:10", self.console()) is not None and not self.on("root", "true", 15)[0] == 0,
                         "the USB adapter is ue0, and nothing answers while em0 has no link"):
                return
            self.mon.cmd("set_link em on")
            if check(self.wait_user("root", 120), "em0's link comes up after the boot: it gets an address, and SSH answers"):
                _, out = self.on("root", "ifconfig; kldstat; dmesg | grep -i -E 'ue0|em0'", 60)
                with open(os.path.join(self.w, "usbnet.txt"), "w") as f:
                    f.write(out)
                check(re.search(r" uether\.ko$", out, re.M) is not None, "the adapter's modules were loaded by devmatch (usbnet.txt)")
        finally:
            self.stop()


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for x in ("img", "media", "top", "work"):
        ap.add_argument(x, type=os.path.abspath)
    ap.add_argument("--port", type=int, default=27362)
    ap.add_argument("--rounds", type=int, default=1)
    a = ap.parse_args()
    a.tools, a.tool_root = os.path.join(a.top, "tools"), os.path.join(a.top, "tool-root")
    # What Rehearsal reads of bs1-qemu-bsd.py's own arguments.
    a.layouts, a.release, a.stock_esp, a.no_bootstrap = [LAYOUT], lane.DEFAULT_RELEASE, False, True
    os.makedirs(a.work, exist_ok=True)
    print("== seed: the X13's FreeBSD 15.2, and the 16 GB stick as the installer", flush=True)
    if seed(a):
        x = X13(a)
        for name, text in (("arp", f"echo '? (127.0.0.1) at {lane.MAC} on lo0 ifscope [ethernet]'"), ("ping", "exit 0")):
            with open(os.path.join(a.work, "bin", name), "w") as f:
                f.write(f"#!/bin/sh\n{text}\n")
            os.chmod(os.path.join(a.work, "bin", name), 0o755)
        print("== the run", flush=True)
        x.start()
        try:
            done = x.freebsd() and x.install() and x.run()
        finally:
            x.stop()
        if done:
            print("== network", flush=True)
            x.network()
        else:
            check(False, "the run went to its end")
    if lane.fails:
        print(f"FAILED: {len(lane.fails)}: " + "; ".join(lane.fails))
        return 1
    print("PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
