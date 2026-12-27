"""A FreeBSD rescue stick in QEMU, driven over its serial console: what
freebsd-slice-qemu.py (docs/design/freebsd-stick-backup.md, step 3) runs its
cases on.  The stick is a raw file on a USB 2 (EHCI) port, never qcow2: a
killed QEMU loses qcow2's own tables, and a power cut here is QEMU killed.
Runs on a KVM test host; needs the --test image, whose first console is the
serial port."""

from __future__ import annotations

import importlib.util
import json
import os
import re
import select
import shutil
import socket
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OVMF = "/usr/share/OVMF"


def _boot_test():
    spec = importlib.util.spec_from_file_location("boot_test", ROOT / "stick" / "boot-test.py")
    assert spec and spec.loader
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


BT = _boot_test()


def sparse_copy(src: str | Path, dst: str | Path) -> None:
    subprocess.run(["cp", "--sparse=always", str(src), str(dst)], check=True)


def make_stick(img: str | Path, dst: str | Path, gib: float) -> None:
    """IMG written to a blank stick of GIB GiB."""
    sparse_copy(img, dst)
    os.truncate(dst, int(gib * (1 << 30)) // 512 * 512)


def write_image(img: str | Path, dst: str | Path) -> None:
    """IMG written over the stick DST, as dd does: the rest of it is kept."""
    subprocess.run(["dd", f"if={img}", f"of={dst}", "bs=4M", "conv=notrunc", "status=none"], check=True)


class Vm:
    """One boot of STICK.  EXTRA: more disks (virtio, vtbd0 on, in order), raw
    files or whole -drive options ("driver=..."); USB: more raw sticks (da1 on); BPS/IOPS: the stick's write limits."""

    def __init__(self, stick: str | Path, log: str | Path, mode: str = "bios", extra: list[str | Path] = (),
                 usb: list[str | Path] = (), bps: int = 0, iops: int = 0, mem: int = 2048,
                 cache: str = "writeback", stick_opts: str = "", tmp: str | Path | None = None) -> None:
        self.stick = str(stick)
        self.log = open(log, "ab")
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", str(mem),
               "-display", "none", "-serial", "stdio", "-monitor", "none", "-nic", "none", "-machine", "q35",
               "-device", "usb-ehci,id=usb"]
        limits = "".join([f",throttling.bps-write={bps}" if bps else "", f",throttling.iops-write={iops}" if iops else ""])
        cmd += ["-drive", f"if=none,id=stick,format=raw,cache={cache},file={stick}{limits}{stick_opts}",
                "-device", "usb-storage,id=thestick,bus=usb.0,drive=stick,bootindex=1,removable=on,serial=BKOSTICK0"]
        self.qmp_path = str(Path(tmp or Path(stick).parent) / (Path(stick).name + ".qmp"))
        cmd += ["-qmp", f"unix:{self.qmp_path},server=on,wait=off"]
        for i, u in enumerate(usb):
            cmd += ["-drive", f"if=none,id=usb{i},format=raw,file={u}",
                    "-device", f"usb-storage,bus=usb.0,drive=usb{i},removable=on,serial=BKOSTICK{i + 1}"]
        for i, e in enumerate(extra):
            what = e if str(e).startswith("driver=") else f"format=raw,file={e}"
            cmd += ["-drive", f"if=none,id=x{i},{what}",
                    "-device", f"virtio-blk-pci,drive=x{i},serial=BKOX{i}"]
        if mode == "uefi":
            v = Path(tmp or Path(stick).parent) / (Path(stick).name + ".vars")
            shutil.copy(f"{OVMF}/OVMF_VARS_4M.fd", v)
            cmd += ["-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF}/OVMF_CODE_4M.fd",
                    "-drive", f"if=pflash,format=raw,unit=1,file={v}"]
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.con = BT.Console(self.proc, self.log)
        self.n = 0

    def shell(self, timeout: float = 240) -> "Vm":
        """To root's shell, with nothing echoed and no line editing."""
        self.con.expect(BT.MENU, timeout=timeout)
        self.con.send("1\n")
        self.con.expect(BT.PROMPT, timeout=60)
        self.con.send("exec /bin/sh\n")
        self.con.expect(BT.PROMPT, timeout=60)
        self.con.send("set +o emacs +o vi; stty -echo; PS1=; PATH=$PATH:/usr/local/bin\n")
        time.sleep(1)
        self.run("dmesg -c >/dev/null 2>&1; conscontrol mute on >/dev/null 2>&1; true")
        return self

    def run(self, cmd: str, timeout: float = 120) -> tuple[int, str]:
        """CMD (one line under 300 characters) in the shell: its status and output."""
        assert len(cmd) < 300 and "\n" not in cmd, cmd
        self.n += 1
        self.con.buf = b""
        self.con.send(f"echo B{self.n}'E'G; {{ {cmd}\n}} </dev/null 2>&1; echo B{self.n}'E'ND:$?\n")
        pat = re.compile(rb"B%dEG\r?\n(.*?)B%dEND:(\d+)" % (self.n, self.n), re.S)
        got: list[re.Match[bytes]] = []

        class Keep:
            pattern = pat.pattern

            @staticmethod
            def search(b: bytes):
                m = pat.search(b)
                if m:
                    got.append(m)
                return m
        self.con.expect(Keep, timeout=timeout)
        return int(got[0][2]), got[0][1].decode(errors="replace").replace("\r\n", "\n")

    def ok(self, cmd: str, timeout: float = 120) -> str:
        rc, out = self.run(cmd, timeout)
        if rc:
            raise RuntimeError(f"{cmd!r}: status {rc}: {out[-1500:]}")
        return out

    def qmp(self, command: str, **arguments: object) -> object:
        """One QMP command's answer."""
        with socket.socket(socket.AF_UNIX) as c:
            c.settimeout(30)
            c.connect(self.qmp_path)
            f = c.makefile("rw")
            f.readline()
            for m in ({"execute": "qmp_capabilities"}, {"execute": command, "arguments": arguments}):
                f.write(json.dumps(m) + "\n")
                f.flush()
                while "event" in (a := json.loads(f.readline())):
                    pass
            if "error" in a:
                raise RuntimeError(f"{command}: {a['error']}")
            return a["return"]

    def writes(self) -> dict[str, int]:
        """What the guest wrote to each disk of EXTRA since QEMU started:
        writes and discards, in number."""
        out = {}
        for d in self.qmp("query-blockstats"):  # type: ignore[attr-defined]
            if re.fullmatch(r"x\d+", d.get("device", "")):
                st = d["stats"]
                out[d["device"]] = sum(st.get(k, 0) for k in ("wr_operations", "unmap_operations", "failed_wr_operations",
                                                              "wr_bytes", "unmap_bytes"))
        return out

    def cut(self) -> None:
        """The power cut: QEMU killed at once.  Every write it had told the
        guest was done is in the file (the host's page cache)."""
        self.proc.kill()
        self.proc.wait()
        self.log.close()

    def poweroff(self, timeout: float = 90) -> None:
        """Shut down, reading the console all the while: QEMU stops the guest
        when the pipe is full, and Linux gives a user with many pipes ones of
        4 KiB only."""
        self.con.send("shutdown -p now\n")
        assert self.proc.stdout is not None
        end, heard = time.monotonic() + timeout, b""
        while (left := end - time.monotonic()) > 0:
            if select.select([self.proc.stdout], [], [], min(left, 1))[0]:
                c = os.read(self.proc.stdout.fileno(), 65536)
                if not c:
                    self.proc.wait(30)
                    self.log.close()
                    return
                self.log.write(c)
                heard = (heard + c)[-2000:]
        self.log.write(b"[power off: not done in %d s]" % timeout)
        self.cut()
        raise RuntimeError(f"the guest didn't power off; last heard: {heard[-300:]!r}")

    def __enter__(self) -> "Vm":
        return self

    def __exit__(self, *a) -> None:
        if self.proc.poll() is None:
            self.cut()
