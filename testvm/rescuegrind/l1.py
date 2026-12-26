#!/usr/bin/env python3
"""l1.py: RescueGrind1's L1, the wider boot matrix (docs/design/rescuegrind1.md §4.1; build step RG1-3).

`rg l1 P` runs this under its reservation (`cmp-run.sh --reserve D M`); it is not for hands.

    l1.py run  --platform P --img TEST_IMG --ram DIR --tree T [--sha256 H] [--parts PARTS]
               [--release-img IMG --release-sha256 H] [--profiles all|NAME,NAME] [--all-rows]
               [--floor-mib N] [--width W] [--mem G] [--timeout S]
    l1.py boot --platform P --img IMG --harness DIR --log FILE --result FILE --firmware F
               --ram-mib N --cpus N --machine M --bus B --extra E --vga V [--zoo DIR] [--timeout S]
    l1.py rejudge RECORDS --tree T [--profiles-tsv F]   (a run's records judged again by this
               judge, its FAILs that profiles.tsv now calls unsupported UNSUPPORTED; by hand)

The hardware options live here, not in stick/boot-test.py: boot-test.py is an ImgTest2 key
input (testvm/test2/img/spec.json) and a HoltTest2 `+img` input, and an edit to it re-keys
those cells farm-wide.  So `boot` loads the tree's boot-test.py as a module, from a harness dir
of links to the tree's stick/ in which PLATFORM/checks.sh is the platform's own with L1's lines
after it (nothing of stick/ is written), and wraps its qemu_command(): the command it builds is
changed only as the profile says.  Every other part of the boot (the menu, the checks, the
zoo guard, the power-off) is boot-test.py's own.

A profile (profiles.tsv): firmware bios|uefi; ram floor|floor+N|MiB (the floor: ram-floors.tsv,
or --floor-mib, or the floor part of this run); cpus; machine default|q35|pc; the stick's bus
default|xhci|ehci (USB, the controller swapped)|sata (AHCI)|nvme|virtio (virtio-blk); extra
disks none|blank (a 2 TiB sparse qcow2 on its own AHCI, serial BKOBLANK)|failing (a 1 GiB disk
on virtio-blk whose every read and write fails with EIO, by QEMU's blkdebug, serial BKOFAIL);
vga std (QEMU's default card, no display: today's)|none (no graphics card at all, `-vga
none`).  The USB controller stays whatever the stick's bus: the zoo's USB stick is on it.

Oracle, per boot: boot-test.py's verdict (the menu, the platform's checks and config checks,
the zoo unchanged), L1's lines (`l1-hw`: the guest's CPU count must be the profile's;
`l1-kernel-log`: no oops, panic or hung task in the kernel's log), no such line on the serial
console either, and the blank disk unwritten.  A FAIL has one line saying why.

Parts of `run`:
  floor     the RAM floor: the lowest MiB (32 MiB steps) at which the test image boots and
            passes its checks with the platform's default hardware, bisected under uefi
            (64 assumed too small, 2048 or else 4096 tried first), confirmed by a second boot,
            then checked under bios (bisected up from it if bios needs more)
  profiles  each profile row (expect pass: PASS; expect fail: must FAIL, shown XFAIL), an
            unsupported one (profiles.tsv's `unsupported` rows) skipped unless --all-rows
  release   the release image (its default entry: the screen) under uefi and bios, see
            release_boot
  modes     Linux: stick/boot-modes.sh's 18 modes (the tree's, as ImgTest2 runs it)
Records in DIR/out/: results.json, a dir per boot (serial.log, boot.out, result.json, the
screendumps).
"""

import argparse
import importlib.machinery
import importlib.util
import json
import os
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROFILES_TSV = os.path.join(HERE, "profiles.tsv")
FLOORS_TSV = os.path.join(HERE, "ram-floors.tsv")
PLATS = ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")
FIRMWARE = ("bios", "uefi")
CPUS = (1, 2, 4, 8, 16)
MACHINES = ("default", "q35", "pc")
BUSES = ("default", "xhci", "ehci", "sata", "nvme", "virtio")
EXTRAS = ("none", "blank", "failing")
VGAS = ("std", "none")
EXPECTS = ("pass", "fail")
PROFILE_COLS = ("kind", "name", "firmware", "ram", "cpus", "machine", "bus", "extra", "vga", "expect", "platforms",
                "note")
FACTOR_KEYS = ("firmware", "ram", "cpus", "machine", "bus", "extra", "vga")
NAME_RE = re.compile(r"[a-z0-9][a-z0-9-]{0,31}\Z")
RAM_RE = re.compile(r"(?:floor(?:\+(\d+))?|(\d+))\Z")
BLANK_SIZE = "2T"
FAIL_MIB = 1024
FLOOR_STEP = 32
FLOOR_LO = 64
FLOOR_TIMEOUT = 240
GIB = 1 << 30

# The kernel's log lines that fail a boot (§4.1's oracle: "no kernel oops, panic or hung-task
# line on the console"), Linux's and the BSDs'.  Checked on the serial log by the host (lines
# that are not BKO-CHECK results), and in the guest by l1-kernel-log.
OOPS = re.compile(rb"Oops:|BUG: |blocked for more than \d+ seconds|soft lockup - CPU|Call Trace:|Fatal trap \d|"
                  rb"(?:^|\] )panic: |uvm_fault\(|kernel page fault|PANIC: ", re.M)
CHECK_LINE = re.compile(rb"BKO-CHECK (\S+) (ok|FAIL) ?(.*?)\r?\n")
# The platforms' checks of the console and the root shells on the screen's virtual terminals:
# with vga none there is no screen, so their FAIL is noted, not counted (every other check is).
# Linux's (tty1-console, tty2-root-shell) are not among them: its virtual terminals run with no
# graphics card too.
SCREEN_CHECKS = {"console-screen"}
SCREEN_CHECKS_OF = {"freebsd": {"console-screen", "ttyv1-root-shell"}, "netbsd": {"console-screen", "ttyE1-root-shell"},
                    "dragonfly": {"console-screen", "root-shells"}, "illumos": {"console-screen", "root-shells"},
                    "linux": set()}

# The guest's CPU count and memory, and its kernel log, per platform (typed in the root shell
# by boot-test.py's `check NAME 'CMD'`: CMD runs under sh -c, so no single quote in it).
CPU_CMD = {
    "linux": "nproc",
    "freebsd": "sysctl -n hw.ncpu", "dragonfly": "sysctl -n hw.ncpu", "netbsd": "sysctl -n hw.ncpu",
    "openbsd": "sysctl -n hw.ncpu",
    "illumos": "psrinfo | wc -l | tr -d \" \"",
    "haiku": "sysinfo -cpu | grep -c \"^CPU #\"",
}
MEM_CMD = {
    "linux": "sed -n \"s/^MemTotal: *\\([0-9]*\\) kB/\\1/p\" /proc/meminfo | awk \"{ print int(\\$1 / 1024) }\"",
    "freebsd": "echo $(( $(sysctl -n hw.physmem) >> 20 ))", "dragonfly": "echo $(( $(sysctl -n hw.physmem) >> 20 ))",
    "netbsd": "echo $(( $(sysctl -n hw.physmem64) >> 20 ))", "openbsd": "echo $(( $(sysctl -n hw.physmem) >> 20 ))",
    "illumos": "prtconf 2>/dev/null | sed -n \"s/^Memory size: \\([0-9]*\\) Megabytes/\\1/p\"",
    "haiku": "sysinfo -mem | head -n 1 | tr -s \" \"",
}
KLOG_CMD = {
    "linux": "dmesg",
    "freebsd": "dmesg", "dragonfly": "dmesg", "netbsd": "dmesg", "openbsd": "dmesg",
    "illumos": "dmesg 2>/dev/null || cat /var/adm/messages",
    "haiku": "cat /var/log/syslog",
}
# (Each word with a bracket, so that the typed line, which some consoles echo (NetBSD's), never
# matches OOPS itself.)
KLOG_PATTERN = "Oop[s]:|BU[G]: |blocked for mor[e] than|soft locku[p] - CPU|Call Trac[e]:|Fatal tra[p]|pani[c]: |uvm_faul[t]"

# The release boot: the device of the first serial port, which the shell on the screen writes
# its marker to (the screen has no text a host can read).
SERIAL_DEV = {"linux": "/dev/ttyS0", "freebsd": "/dev/ttyu0", "netbsd": "/dev/tty00", "openbsd": "/dev/tty00",
              "dragonfly": "/dev/ttyd0", "illumos": "/dev/term/a",
              # (Haiku's first serial port is the serial console's alone, "Device/File/Resource
              # busy" to anyone else, and the release kernel's /dev/dprintf reaches no port: the
              # release boot gives Haiku a second port, COM2, for the mark)
              "haiku": "/dev/ports/pc_serial1"}
SECOND_SERIAL = {"haiku"}
# Images with key access (stick/add-ssh-key.sh): Linux and FreeBSD.
KEY_ACCESS = ("linux", "freebsd")
# The US keyboard's QEMU qcodes for what the release boot types.
QCODE = {" ": ["spc"], "\n": ["ret"], "-": ["minus"], "_": ["shift", "minus"], ">": ["shift", "dot"], ".": ["dot"],
         "/": ["slash"], "=": ["equal"], "|": ["shift", "backslash"], "\t": ["tab"]}
for _c in "abcdefghijklmnopqrstuvwxyz":
    QCODE[_c] = [_c]
    QCODE[_c.upper()] = ["shift", _c]
for _c in "0123456789":
    QCODE[_c] = [_c]


class ProfileError(ValueError):
    """profiles.tsv or ram-floors.tsv is wrong, or a row can't be resolved."""


# --- the tables ------------------------------------------------------------------------------

def read_profiles(path=PROFILES_TSV):
    """(profiles, unsupported) of profiles.tsv.  A profile: a dict of PROFILE_COLS (platforms a
    tuple, or ("all",)).  An unsupported row: {"platform", "match": {factor: value}, "cause"}."""
    profiles, unsup, names = [], [], set()
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            if not line.strip() or line.startswith("#"):
                continue
            col = line.rstrip("\n").split("\t")
            where = f"{path}:{n}"
            if col[0] == "profile":
                if len(col) < len(PROFILE_COLS) - 1:
                    raise ProfileError(f"{where}: a profile row has {len(PROFILE_COLS) - 1} or more columns")
                p = dict(zip(PROFILE_COLS, col + [""] * (len(PROFILE_COLS) - len(col))))
                check_profile(p, where)
                if p["name"] in names:
                    raise ProfileError(f"{where}: profile {p['name']} again")
                names.add(p["name"])
                p["platforms"] = tuple(p["platforms"].split(","))
                p["cpus"] = int(p["cpus"])
                profiles.append(p)
            elif col[0] == "unsupported":
                if len(col) < 4 or (col[1] not in PLATS and col[1] != "all"):
                    raise ProfileError(f"{where}: unsupported PLATFORM MATCH CAUSE")
                match = {}
                for kv in col[2].split(","):
                    k, _, v = kv.partition("=")
                    if k not in FACTOR_KEYS or not v:
                        raise ProfileError(f"{where}: match {kv!r}: FACTOR=VALUE, FACTOR one of {FACTOR_KEYS}")
                    match[k] = v
                unsup.append({"platform": col[1], "match": match, "cause": col[3]})
            else:
                raise ProfileError(f"{where}: a row is `profile ...` or `unsupported ...`, not {col[0]!r}")
    return profiles, unsup


def check_profile(p, where):
    bad = []
    if not NAME_RE.match(p["name"]):
        bad.append(f"name {p['name']!r}")
    if p["firmware"] not in FIRMWARE:
        bad.append(f"firmware {p['firmware']!r}")
    if not RAM_RE.match(p["ram"]):
        bad.append(f"ram {p['ram']!r} (floor, floor+N or MiB)")
    if not p["cpus"].isdigit() or int(p["cpus"]) not in CPUS:
        bad.append(f"cpus {p['cpus']!r}")
    for k, vals in (("machine", MACHINES), ("bus", BUSES), ("extra", EXTRAS), ("vga", VGAS), ("expect", EXPECTS)):
        if p[k] not in vals:
            bad.append(f"{k} {p[k]!r} (one of {', '.join(vals)})")
    plats = p["platforms"].split(",")
    if plats != ["all"] and any(x not in PLATS for x in plats):
        bad.append(f"platforms {p['platforms']!r}")
    if bad:
        raise ProfileError(f"{where}: " + "; ".join(bad))


def read_floors(path=FLOORS_TSV):
    """{platform: MiB} of ram-floors.tsv (platform, floor_mib, ...); {} when there is none."""
    out = {}
    try:
        f = open(path, encoding="utf-8")
    except FileNotFoundError:
        return out
    with f:
        for n, line in enumerate(f, 1):
            if not line.strip() or line.startswith("#"):
                continue
            col = line.rstrip("\n").split("\t")
            if col[0] == "platform":
                continue   # the header
            if len(col) < 2 or col[0] not in PLATS or not col[1].isdigit():
                raise ProfileError(f"{path}:{n}: PLATFORM FLOOR_MIB ...")
            out[col[0]] = int(col[1])
    return out


def for_platform(profiles, plat):
    return [p for p in profiles if p["platforms"] == ("all",) or plat in p["platforms"]]


def ram_mib(text, floor):
    m = RAM_RE.match(text)
    if not m:
        raise ProfileError(f"ram {text!r}")
    if m[2]:
        return int(m[2])
    if floor is None:
        raise ProfileError("no RAM floor for this platform yet (ram-floors.tsv, --floor-mib, or the floor part)")
    return floor + int(m[1] or 0)


def platform_defaults(bt, plat):
    """(machine, bus) boot-test.py gives PLAT (its MACHINE and USB_CONTROLLER)."""
    machine = bt.MACHINE.get(plat, "q35")
    bus = {"usb-ehci": "ehci", "qemu-xhci": "xhci"}[bt.USB_CONTROLLER.get(plat, "qemu-xhci")]
    return machine, bus


def resolve(p, plat, floor, defaults):
    """The hardware of profile P on PLAT: every factor's value, defaults made concrete."""
    machine, bus = defaults
    return {"name": p["name"], "firmware": p["firmware"], "ram_mib": ram_mib(p["ram"], floor), "ram": p["ram"],
            "cpus": p["cpus"], "machine": machine if p["machine"] == "default" else p["machine"],
            "bus": bus if p["bus"] == "default" else p["bus"], "extra": p["extra"], "vga": p["vga"],
            "expect": p["expect"]}


def unsupported_cause(hw, plat, unsup):
    """The cause of the first unsupported row whose every FACTOR=VALUE is HW's on PLAT, or None."""
    for u in unsup:
        if u["platform"] not in (plat, "all"):
            continue
        if all(str(hw.get(k)) == v for k, v in u["match"].items()):
            return u["cause"]
    return None


def describe(hw):
    return (f"{hw['firmware']}, {hw['ram_mib']} MiB, {hw['cpus']} cpu{'s' if hw['cpus'] != 1 else ''}, "
            f"{hw['machine']}, stick on {hw['bus']}, extra {hw['extra']}, vga {hw['vga']}")


def pairs_missing(profiles):
    """The factor-value pairs (FACTOR_KEYS) no profile with expect pass covers: [] for a
    pairwise set."""
    rows = [p for p in profiles if p["expect"] == "pass"]
    vals = {k: sorted({str(p[k]) for p in rows}) for k in FACTOR_KEYS}
    missing = []
    for i, a in enumerate(FACTOR_KEYS):
        for b in FACTOR_KEYS[i + 1:]:
            have = {(str(p[a]), str(p[b])) for p in rows}
            missing += [(a, x, b, y) for x in vals[a] for y in vals[b] if (x, y) not in have]
    return missing


# --- the QEMU command ------------------------------------------------------------------------

def _set(cmd, flag, value):
    i = cmd.index(flag)
    cmd[i + 1] = value


def apply_profile(cmd, hw, disks):
    """CMD (boot-test.py's qemu_command, amd64, the image as a USB stick) changed as HW says.
    DISKS: {"blank": qcow2 path, "failing": raw path} (make_disks')."""
    cmd = list(cmd)
    _set(cmd, "-smp", str(hw["cpus"]))
    _set(cmd, "-m", str(hw["ram_mib"]))
    i = cmd.index("-machine")
    parts = cmd[i + 1].split(",")
    parts[0] = hw["machine"]
    cmd[i + 1] = ",".join(parts)
    ctrl = [j for j in range(1, len(cmd)) if cmd[j - 1] == "-device" and re.match(r"(qemu-xhci|usb-ehci),id=usb\b", cmd[j])]
    stick = [j for j in range(1, len(cmd)) if cmd[j - 1] == "-device" and cmd[j].startswith("usb-storage,bus=usb.0,drive=stick,")]
    if len(ctrl) != 1 or len(stick) != 1:
        raise ProfileError("boot-test.py's command has no single USB controller and stick: "
                           "has qemu_command changed?")
    c, s = ctrl[0], stick[0]
    m = re.search(r"bootindex=(\d+)", cmd[s])
    boot = f",bootindex={m[1]}" if m else ""
    if hw["bus"] in ("xhci", "ehci"):
        cmd[c] = re.sub(r"^(qemu-xhci|usb-ehci)", {"xhci": "qemu-xhci", "ehci": "usb-ehci"}[hw["bus"]], cmd[c])
    elif hw["bus"] == "sata":
        cmd[s] = f"ide-hd,bus=bkoahci.0,drive=stick,serial=BKOSTICK{boot}"
        cmd[s - 1:s - 1] = ["-device", "ahci,id=bkoahci"]
    elif hw["bus"] == "nvme":
        cmd[s] = f"nvme,drive=stick,serial=BKOSTICK{boot}"
    elif hw["bus"] == "virtio":
        cmd[s] = f"virtio-blk-pci,drive=stick,serial=BKOSTICK{boot}"
    else:
        raise ProfileError(f"bus {hw['bus']!r}")
    if hw["extra"] == "blank":
        cmd += ["-device", "ahci,id=bkoahcix",
                "-drive", f"if=none,id=blank,format=qcow2,file={disks['blank']}",
                "-device", "ide-hd,bus=bkoahcix.0,drive=blank,serial=BKOBLANK"]
    elif hw["extra"] == "failing":
        node = {"driver": "raw", "node-name": "faildisk",
                "file": {"driver": "blkdebug", "inject-error": [{"event": "read_aio", "errno": 5}],
                         "image": {"driver": "file", "filename": disks["failing"]}}}
        cmd += ["-blockdev", json.dumps(node, separators=(",", ":")),
                "-device", "virtio-blk-pci,drive=faildisk,serial=BKOFAIL"]
    if hw["vga"] == "none":
        cmd += ["-vga", "none"]
    return cmd


def make_disks(hw, d, run=subprocess.run):
    """The extra disks HW wants, in D: {"blank": path} or {"failing": path}."""
    out = {}
    if hw["extra"] == "blank":
        out["blank"] = os.path.join(d, "blank.qcow2")
        run(["qemu-img", "create", "-q", "-f", "qcow2", out["blank"], BLANK_SIZE], check=True, capture_output=True)
    elif hw["extra"] == "failing":
        out["failing"] = os.path.join(d, "failing.raw")
        with open(out["failing"], "wb") as f:
            f.truncate(FAIL_MIB << 20)
    return out


def written_bytes(qcow, run=subprocess.run):
    """Bytes the guest wrote to the blank qcow2 QCOW (its allocated data extents)."""
    r = run(["qemu-img", "map", "-U", "--output=json", qcow], check=True, capture_output=True, text=True)
    return sum(e["length"] for e in json.loads(r.stdout) if e.get("data"))


# --- the harness -----------------------------------------------------------------------------

def guest_lines(plat):
    """L1's lines, typed after PLAT/checks.sh: l1-hw (CPUs and MiB, judged on the host against
    the profile) and l1-kernel-log (no oops, panic or hung task)."""
    return (f"check l1-hw 'echo \"$({CPU_CMD[plat]}) cpus, $({MEM_CMD[plat]}) MiB\"'\n"
            f"check l1-kernel-log 'o=$( ({KLOG_CMD[plat]}) | grep -E \"{KLOG_PATTERN}\" | head -n 3); "
            "if test -n \"$o\"; then echo \"$o\"; exit 1; fi; echo clean'\n")


def make_harness(stick, plat, dest):
    """DEST: the tree's boot harness as boot-test.py finds it beside itself (links to stick/'s
    files), with DEST/PLAT/ linking stick/PLAT/'s entries but checks.sh: the tree's, then L1's
    lines (rg l6's way).  Nothing of stick/ is written.  DEST/boot-test.py."""
    pd = os.path.join(stick, plat)
    if not os.path.isfile(os.path.join(stick, "boot-test.py")) or not os.path.isfile(os.path.join(pd, "checks.sh")):
        raise ProfileError(f"no {stick}/boot-test.py or {plat}/checks.sh")
    os.makedirs(os.path.join(dest, plat))
    for n in sorted(os.listdir(stick)):
        s = os.path.join(stick, n)
        if os.path.isfile(s):
            os.symlink(s, os.path.join(dest, n))
    for n in sorted(os.listdir(pd)):
        if n != "checks.sh":
            os.symlink(os.path.join(pd, n), os.path.join(dest, plat, n))
    with open(os.path.join(pd, "checks.sh"), encoding="utf-8") as f:
        text = f.read()
    with open(os.path.join(dest, plat, "checks.sh"), "w", encoding="utf-8") as f:
        f.write(text.rstrip("\n") + "\n" + guest_lines(plat))
    return os.path.join(dest, "boot-test.py")


def load_boot_test(path):
    """boot-test.py at PATH as a module (its HERE: PATH's dir, where it finds the checks)."""
    loader = importlib.machinery.SourceFileLoader("rg_l1_boot_test", path)
    spec = importlib.util.spec_from_loader("rg_l1_boot_test", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


# --- judging one boot ------------------------------------------------------------------------

def oops_lines(log):
    """The serial log's kernel-trouble lines (OOPS), BKO-CHECK results left out."""
    out = []
    for line in log.splitlines():
        if b"BKO-CHECK" in line or b"check l1-" in line:
            continue
        if OOPS.search(line):
            out.append(line.decode(errors="replace").strip()[:200])
    return out


def failure_line(log, failure):
    """The serial log's line that holds boot-test.py's FAILURE match, or None."""
    m = failure.search(log)
    if not m:
        return None
    a = log.rfind(b"\n", 0, m.start()) + 1
    b = log.find(b"\n", m.end())
    return log[a:b if b >= 0 else len(log)].decode(errors="replace").strip()[:200]


def judge(hw, plat, ok, boot_out, log, blank_written, failure, notes=None):
    """(verdict, why, checks) of one profile boot.  verdict PASS or FAIL (the expected
    verdict is the caller's); WHY: one line, the first cause.  Under vga none the screen's
    checks (SCREEN_CHECKS) that fail go to NOTES (a list), not WHY."""
    checks = {n.decode(errors="replace"): (r == b"ok", d.decode(errors="replace").strip())
              for n, r, d in CHECK_LINE.findall(log)}
    excused = SCREEN_CHECKS_OF.get(plat, SCREEN_CHECKS) if hw.get("vga") == "none" else set()
    notes = [] if notes is None else notes
    why = []
    for line in boot_out.splitlines():
        if line.startswith("ro-boot-zoo: FAIL"):
            why.append(line.strip())
    if blank_written:
        why.append(f"the blank disk was written: {blank_written} bytes")
    fl = failure_line(log, failure)
    if fl:
        why.append(f"boot FAILED: {fl}")
    oops = oops_lines(log)
    for line in boot_out.splitlines():
        m = re.match(r"(bios|uefi): (.*?)(?: \(see [^)]*\))?$", line)
        if m and not m[2].startswith("low memory"):
            if m[2].startswith("no match for") and oops:
                why.append(f"console: {oops[0]} (then the timeout)")
            elif m[2].startswith("no match for"):
                tail = [x for x in log.decode(errors="replace").splitlines() if x.strip()]
                why.append("timed out waiting on the console (the menu, a prompt or a check's line); its last line: "
                           + (repr(tail[-1].strip()[:120]) if tail else "(none)"))
            else:
                why.append(m[2])
    hwc = checks.get("l1-hw")
    if hwc is not None:
        m = re.match(r"(\d+) cpus", hwc[1])
        if not m:
            why.append(f"l1-hw: no CPU count ({hwc[1][:80]})")
        elif int(m[1]) != hw["cpus"]:
            why.append(f"l1-hw: the guest has {m[1]} CPUs, the profile {hw['cpus']}")
    elif checks:
        why.append("l1-hw: not typed (the checks stopped early)")
    for n, (good, d) in checks.items():
        if not good and n in excused:
            notes.append(f"check {n} FAIL under vga none (no screen): not counted")
        elif not good:
            why.append(f"check {n} FAIL: {d[:160]}")
    for line in oops:
        why.append(f"console: {line}")
    if not checks and not why:
        why.append("no checks ran")
    if not why and (ok or notes):
        # (boot-test.py's own verdict counts every check: a FAIL it gave for an excused check
        # alone, with the checks all typed, the zoo and the console clean, is a PASS here)
        return "PASS", "", checks
    if not why:
        why.append("boot-test.py said FAIL")
    return "FAIL", why[0], checks


# --- one boot (the boot subcommand) ----------------------------------------------------------

def on_stop(children=()):
    """TERM and HUP unwind this process once (its finally blocks kill its QEMU), after TERM to
    CHILDREN (l1.py boot processes, which do the same); a signal ignored on entry stays so."""
    def stop(n, _f):
        for s in (signal.SIGTERM, signal.SIGHUP):
            signal.signal(s, signal.SIG_IGN)
        for c in list(children):
            if c.poll() is None:
                c.terminate()
        for c in list(children):
            try:
                c.wait(timeout=90)
            except subprocess.TimeoutExpired:
                c.kill()
        sys.exit(128 + n)
    for s in (signal.SIGTERM, signal.SIGHUP):
        if signal.getsignal(s) is not signal.SIG_IGN:
            signal.signal(s, stop)


def boot_main(a):
    """One profile boot, in this process: boot-test.py's run() with its qemu_command wrapped."""
    on_stop()
    bt = load_boot_test(os.path.join(a.harness, "boot-test.py"))
    hw = {"name": a.name, "firmware": a.firmware, "ram_mib": a.ram_mib, "cpus": a.cpus, "machine": a.machine,
          "bus": a.bus, "extra": a.extra, "vga": a.vga}
    res = {"hw": hw, "platform": a.platform}
    with tempfile.TemporaryDirectory() as d:
        disks = make_disks(hw, d)
        orig = bt.qemu_command

        def qc(img, platform, mode, media, tmp, arch="amd64", other=None, patches=()):
            return apply_profile(orig(img, platform, mode, media, tmp, arch, other, patches), hw, disks)
        bt.qemu_command = qc
        t0 = time.monotonic()
        ok = bt.run(a.img, a.platform, a.firmware, "usb", a.log, a.timeout, bt.LIVE_USER, None, "amd64",
                    zoo=a.zoo or None)
        sys.stdout.flush()
        res["seconds"] = round(time.monotonic() - t0)
        res["ok"] = bool(ok)
        res["blank_written"] = written_bytes(disks["blank"]) if "blank" in disks else 0
    with open(a.result, "w", encoding="utf-8") as f:
        json.dump(res, f, indent=1, sort_keys=True)
        f.write("\n")
    return 0 if ok else 1


# --- the run (under the reservation) ---------------------------------------------------------

def sha256_file(path):
    import hashlib
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def zoo_dir(tree, out_err):
    """vm-store ensure ro-boot-zoo@VID (stick/ro-boot-zoo.pin), as stick/boot-modes.sh does:
    (dir, None) or (None, why)."""
    pin = os.path.join(tree, "stick", "ro-boot-zoo.pin")
    vid = None
    try:
        with open(pin, encoding="utf-8") as f:
            for line in f:
                p = line.split()
                if len(p) >= 2 and p[0] == "vid":
                    vid = p[1]
    except OSError as e:
        return None, f"no {pin}: {e}"
    if not vid or not re.match(r"i[0-9a-f]{16}\Z", vid):
        return None, f"no VID in {pin}"
    vs = os.path.join(tree, "testvm", "vm-store")
    with open(out_err, "w", encoding="utf-8") as err:
        r = subprocess.run([vs, "ensure", f"ro-boot-zoo@{vid}"], stdout=subprocess.PIPE, stderr=err, text=True)
    d = r.stdout.strip().splitlines()[-1] if r.stdout.strip() else ""
    if r.returncode != 0 or not d:
        return None, f"vm-store ensure ro-boot-zoo@{vid} failed (rc {r.returncode})"
    try:
        with open(os.path.join(d, ".vm-store.json"), encoding="utf-8") as f:
            ver = json.load(f).get("version")
    except (OSError, ValueError):
        ver = None
    if ver != vid or not all(os.path.isfile(os.path.join(d, n)) for n in ("zoo.qcow2", "usbzoo.qcow2")):
        return None, f"{d} is not ro-boot-zoo@{vid} with zoo.qcow2 and usbzoo.qcow2"
    return d, None


class Runner:
    """Boots profile rows as `l1.py boot` children, WIDTH at once within MEM GiB (each guest its
    MiB and 0.5 GiB more), and judges them."""

    def __init__(self, a, harness, zoo, out, bt):
        self.a, self.harness, self.zoo, self.out, self.bt = a, harness, zoo, out, bt
        self.children = []

    def argv(self, hw, d, img, timeout):
        return [sys.executable, "-B", os.path.abspath(__file__), "boot", "--platform", self.a.platform, "--img", img,
                "--harness", self.harness, "--log", os.path.join(d, "serial.log"),
                "--result", os.path.join(d, "result.json"), "--name", hw["name"], "--firmware", hw["firmware"],
                "--ram-mib", str(hw["ram_mib"]), "--cpus", str(hw["cpus"]), "--machine", hw["machine"],
                "--bus", hw["bus"], "--extra", hw["extra"], "--vga", hw["vga"], "--timeout", str(timeout)] + \
            (["--zoo", self.zoo] if self.zoo else [])

    def start(self, hw, key, img, timeout):
        d = os.path.join(self.out, key)
        os.makedirs(d)
        o = open(os.path.join(d, "boot.out"), "w", encoding="utf-8")
        p = subprocess.Popen(self.argv(hw, d, img, timeout), stdout=o, stderr=subprocess.STDOUT,
                             stdin=subprocess.DEVNULL, env=dict(os.environ, TMPDIR=os.path.join(self.a.ram, "tmp")))
        o.close()
        self.children.append(p)
        return p, d

    def finish(self, hw, d, rc):
        res = read_json(os.path.join(d, "result.json")) or {}
        try:
            with open(os.path.join(d, "serial.log"), "rb") as f:
                log = f.read()
        except OSError:
            log = b""
        bo = read_text(os.path.join(d, "boot.out"))
        notes = []
        if not res:
            v, why, checks = "FAIL", f"the boot step exited {rc} with no result: {last_line(bo)}", {}
        else:
            v, why, checks = judge(hw, self.a.platform, res.get("ok"), bo, log, res.get("blank_written"),
                                   self.bt.FAILURE, notes)
        hwc = checks.get("l1-hw")
        return {"verdict": v, "why": why, "seconds": res.get("seconds"), "rc": rc, "hw": hw, "notes": notes,
                "guest": hwc[1] if hwc else None, "dir": os.path.basename(d),
                "zoo": next((ln for ln in bo.splitlines() if ln.startswith("ro-boot-zoo:")), None)}

    def run_rows(self, rows, img, timeout, say):
        """ROWS: [(key, hw)]; their results {key: rec}, WIDTH at once within MEM GiB."""
        pending, running, done = list(rows), [], {}
        budget = self.a.mem
        while pending or running:
            used = sum(g for _, _, _, _, g in running)
            started = False
            for i, (key, hw) in enumerate(pending):
                g = hw["ram_mib"] / 1024 + 0.5
                if len(running) < self.a.width and used + g <= budget + 1e-9:
                    p, d = self.start(hw, key, img, timeout)
                    running.append((key, hw, p, d, g))
                    pending.pop(i)
                    started = True
                    break
                if g > budget + 1e-9:
                    done[key] = {"verdict": "HARNESS", "why": f"needs {g:g} GiB, the reservation holds {budget:g}",
                                 "hw": hw}
                    pending.pop(i)
                    started = True
                    break
            if started:
                continue
            time.sleep(1)
            for r in list(running):
                key, hw, p, d, g = r
                if p.poll() is not None:
                    running.remove(r)
                    self.children.remove(p)
                    done[key] = self.finish(hw, d, p.returncode)
                    say(line_of(self.a.platform, key, done[key]))
        return done


def read_json(p):
    try:
        with open(p, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def read_text(p, n=1 << 20):
    try:
        with open(p, encoding="utf-8", errors="replace") as f:
            return f.read(n)
    except OSError:
        return ""


def last_line(text):
    lines = [x for x in text.strip().splitlines() if x.strip()]
    return lines[-1][:200] if lines else "(nothing printed)"


def line_of(plat, key, rec):
    v = rec["verdict"]
    s = f"l1 {plat} {key} ({describe(rec['hw'])}): {v}"
    if rec.get("why"):
        s += f": {rec['why']}"
    if rec.get("seconds") is not None:
        s += f" [{rec['seconds']} s]"
    for n in rec.get("notes") or ():
        s += f"; note: {n}"
    return s


def bisect_floor(boot, lo, hi, step, confirm=True, hi_passed=False):
    """The lowest MiB (a multiple of STEP) at which BOOT(mib) passes, LO assumed to fail and HI
    to pass (tried first unless HI_PASSED; None when it fails).  The floor is booted a second
    time to confirm, and raised by STEP while that fails (up to 3 times).  (floor or None,
    [(mib, passed)])."""
    tried = []

    def go(m):
        r = bool(boot(m))
        tried.append((m, r))
        return r
    if not hi_passed and not go(hi):
        return None, tried
    while hi - lo > step:
        mid = (lo + hi) // 2 // step * step
        if mid <= lo:
            mid = lo + step
        if mid >= hi:
            break
        if go(mid):
            hi = mid
        else:
            lo = mid
    if confirm:
        for _ in range(3):
            if go(hi):
                break
            hi += step
        else:
            return None, tried
    return hi, tried


def floor_part(a, runner, img, defaults, say):
    """Part floor: bisect under uefi, confirm, then bios at that floor (bisected up if it
    fails).  {"floor_mib", "uefi", "bios", "boots"}."""
    machine, bus = defaults
    n = [0]
    recs = []

    def boot(fw):
        def b(mib):
            n[0] += 1
            hw = {"name": "floor", "firmware": fw, "ram_mib": mib, "cpus": 2, "machine": machine, "bus": bus,
                  "extra": "none", "vga": "std"}
            key = f"floor-{n[0]:02d}-{fw}-{mib}"
            r = runner.run_rows([(key, hw)], img, FLOOR_TIMEOUT, say)[key]
            recs.append(dict(r, key=key))
            return r["verdict"] == "PASS"
        return b
    hi, lo = 2048, FLOOR_LO
    if not boot("uefi")(hi):
        hi, lo = 4096, 2048
    fu, tu = bisect_floor(boot("uefi"), lo, hi, FLOOR_STEP, hi_passed=hi == 2048)
    res = {"uefi": fu, "uefi_tried": tu}
    if fu is None:
        res.update(floor_mib=None, why="no floor up to 4096 MiB under uefi")
        return res, recs
    if boot("bios")(fu):
        fb, tb = fu, [(fu, True)]
    else:
        fb, tb = bisect_floor(boot("bios"), fu, 4096, FLOOR_STEP)
        tb.insert(0, (fu, False))
    res.update(bios=fb, bios_tried=tb, floor_mib=None if fb is None else max(fu, fb))
    return res, recs


# --- the release image on the screen ---------------------------------------------------------

def read_ppm(path):
    """(width, height, rgb bytes) of a binary PPM (QEMU's screendump)."""
    with open(path, "rb") as f:
        data = f.read()
    m = re.match(rb"P6\s+(?:#[^\n]*\n\s*)*(\d+)\s+(\d+)\s+(\d+)\s", data)
    if not m:
        raise ValueError(f"{path}: not a binary PPM")
    w, h = int(m[1]), int(m[2])
    return w, h, data[m.end():m.end() + w * h * 3]


SETTLE_S = 90   # the release boot's wait for a still screen before it types


def screen_facts(w, h, rgb):
    """{"lit": the share of pixels that aren't the screen's commonest colour, "top_sha256": a
    hash of the top quarter (the menu's region: recorded), "sha256": the whole screen's, "size"}."""
    import hashlib
    from collections import Counter
    px = [rgb[i:i + 3] for i in range(0, len(rgb), 3 * 7)]   # every 7th pixel: enough to judge
    common = Counter(px).most_common(1)[0][1] if px else 0
    lit = (len(px) - common) / len(px) if px else 0.0
    top = rgb[:w * 3 * (h // 4)]
    return {"size": f"{w}x{h}", "lit": round(lit, 4), "top_sha256": hashlib.sha256(top).hexdigest(),
            "sha256": hashlib.sha256(rgb).hexdigest(), "px": px}


def read_bytes(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except OSError:
        return b""


def screen_moved(a, b):
    """The share of the sampled pixels that differ between two screen_facts (1.0 when the
    screen's size changed)."""
    if a["size"] != b["size"] or not a["px"]:
        return 1.0
    return sum(x != y for x, y in zip(a["px"], b["px"])) / len(a["px"])


def shell_keys(bt, text):
    """The keys that give a shell on the screen's console, from what TEXT (bytes: the serial
    line's log, or Linux's screen as /dev/vcs1 holds it) shows last of BT.MENU (boot-test.py's:
    the old menu, bko-rescue's first screen or plain mode's first question).  The old menu (an image
    from before RT13): item 1, Shell.  bko-rescue's first screen (rescue-tui.md, D7): its shell
    key, s, after a Tab when no list has the focus (a text field, such as Type a location's,
    takes the s as typed: Tab moves to a button), as boot-test.py's Console.to_menu; plain mode:
    s and Enter.  Nothing seen: Tab and s (a list's focus moves to the field, so the next try's
    Tab and s get the shell)."""
    last = None
    for last in bt.MENU.finditer(text):
        pass
    if last is None:
        return "\ts"
    if bt.OLD_MENU.fullmatch(last[0]):
        return "1\n"
    if last[1] is not None:
        return "s" if b"Arrows" in last[1] else "\ts"
    return "s\n"


# Linux's screen as text (its default entry has no serial console to read the first screen
# from), a row a line: /dev/vcs1 holds the rows unbroken.
VCS_TEXT = "sudo -n sh -c 'c=$(stty -F /dev/tty1 size) && fold -w \"${c#* }\" /dev/vcs1'"


def type_keys(qmp, sock, text):
    for ch in text:
        keys = QCODE.get(ch)
        if keys is None:
            raise ValueError(f"no key for {ch!r}")
        qmp(sock, "send-key", {"keys": [{"type": "qcode", "data": k} for k in keys]})
        time.sleep(0.05)


# Platforms whose screen is a desktop, the console a window on it (Haiku: a Terminal titled
# BackOtter) that has the keyboard only while it is the active window.  Haiku's first boot
# leaves no window active (its first-boot ssh-keygen window takes the focus from the console),
# so the keys went to the desktop (Tracker), whose type-ahead and Enter opened the Be Book in
# WebPositive (rescuegrind1.md §15.5).  The release boot clicks the console's text area, by a
# USB tablet's absolute pointer, and types only once the screen shows its tab active.
FOCUS_CLICK = {"haiku"}
FOCUS_TRIES = 3
ABS_MAX = 0x7fff   # QEMU's absolute pointer axis: 0 to 0x7fff across the screen
# Haiku's active window tab (the default decorator's yellow, a gradient from (255, 203, 0) to
# about (255, 221, 90)), a run of such pixels as bytes; an inactive tab is grey.
TAB_RUN = re.compile(rb"(?:[\xf0-\xff][\xaa-\xeb][\x00-\x78])+")


def release_pointer(plat):
    """The release boot's pointer: a USB tablet (absolute) on boot-test.py's controller (id
    usb) for FOCUS_CLICK platforms, nothing for the rest."""
    return ["-device", "usb-tablet,bus=usb.0"] if plat in FOCUS_CLICK else []


def console_area(w, h, rgb, cell=8):
    """The console window's text area: the biggest 4-connected region of all-white CELLxCELL
    cells (a Terminal's background; text breaks it into cells, not apart).  (x0, y0, x1, y1,
    cx, cy) in pixels, (cx, cy) the centre of the region's white cell nearest the bounding box's
    centre (a click there lands on the text area itself); None when no region is 4 cells wide
    and 4 high."""
    cw, ch = w // cell, h // cell
    run = b"\xff" * (cell * 3)
    white = bytearray(cw * ch)
    for j in range(ch):
        for i in range(cw):
            o = ((j * cell) * w + i * cell) * 3
            if all(rgb[o + k * w * 3:o + k * w * 3 + cell * 3] == run for k in range(cell)):
                white[j * cw + i] = 1
    seen = bytearray(cw * ch)
    best = []
    for s in range(cw * ch):
        if not white[s] or seen[s]:
            continue
        seen[s] = 1
        comp, stack = [], [s]
        while stack:
            c = stack.pop()
            comp.append(c)
            i, j = c % cw, c // cw
            for n, ok in ((c - 1, i > 0), (c + 1, i < cw - 1), (c - cw, j > 0), (c + cw, j < ch - 1)):
                if ok and white[n] and not seen[n]:
                    seen[n] = 1
                    stack.append(n)
        if len(comp) > len(best):
            best = comp
    if not best:
        return None
    xs, ys = [c % cw for c in best], [c // cw for c in best]
    x0, x1, y0, y1 = min(xs), max(xs) + 1, min(ys), max(ys) + 1
    if x1 - x0 < 4 or y1 - y0 < 4:
        return None
    mx, my = (x0 + x1) / 2, (y0 + y1) / 2
    c = min(best, key=lambda c: (c % cw + 0.5 - mx) ** 2 + (c // cw + 0.5 - my) ** 2)
    return (x0 * cell, y0 * cell, x1 * cell, y1 * cell, (c % cw) * cell + cell // 2, (c // cw) * cell + cell // 2)


def active_tab(w, h, rgb):
    """The active window's tab: the rows that hold a run of tab-yellow pixels at least
    max(40, w/32) wide (an icon's yellow is narrower), (x0, y0, x1, y1) around those runs, or
    None.  Haiku has one active window at most."""
    need = max(40, w // 32)
    box = None
    for y in range(h):
        row = rgb[y * w * 3:(y + 1) * w * 3]
        for m in TAB_RUN.finditer(row):
            if m.start() % 3 or (m.end() - m.start()) // 3 < need:
                continue
            a, b = m.start() // 3, m.end() // 3
            box = (a, y, b, y + 1) if box is None else (min(box[0], a), box[1], max(box[2], b), y + 1)
    return box


def console_focused(area, tab, h):
    """Whether the active tab is the console window's: over the same columns as its text area and
    just above it (a Terminal has only its frame and a menu bar between: 26 px under bios's
    1280x800, 44 under uefi's 2048x2048; a browser's tab bar and toolbars put its page 114 and
    164 px below its tab)."""
    if not area or not tab:
        return False
    x0, y0, x1 = area[0], area[1], area[2]
    return tab[0] < x1 and tab[2] > x0 and 0 <= y0 - tab[3] <= max(48, h // 20)


def click(qmp, sock, x, y, w, h):
    """A left click at screen pixel (x, y) of a WxH screen: the absolute pointer moved there,
    then the button pressed and released."""
    ax = round(x * ABS_MAX / max(1, w - 1))
    ay = round(y * ABS_MAX / max(1, h - 1))
    qmp(sock, "input-send-event", {"events": [{"type": "abs", "data": {"axis": "x", "value": ax}},
                                              {"type": "abs", "data": {"axis": "y", "value": ay}}]})
    time.sleep(0.2)
    for down in (True, False):
        qmp(sock, "input-send-event", {"events": [{"type": "btn", "data": {"down": down, "button": "left"}}]})
        time.sleep(0.1)


def focus_console(qmp, sock, shot, tries=FOCUS_TRIES, pause=2.0):
    """The console window made the active one: SHOT(name) a screendump (w, h, rgb); while the
    active tab isn't the console's, a click on its text area, up to TRIES clicks.  (ok, what
    the screen showed)."""
    for i in range(tries + 1):
        w, h, rgb = shot("focus")
        area = console_area(w, h, rgb)
        if area is None:
            return False, "no console window on the screen (no white text area)"
        tab = active_tab(w, h, rgb)
        if console_focused(area, tab, h):
            return True, "the console's window active" + (f" after {i} click(s)" if i else "")
        if i == tries:
            return False, (f"the console's window not active after {tries} click(s) at "
                           f"({area[4]}, {area[5]}) (active tab: {tab})")
        click(qmp, sock, area[4], area[5], w, h)
        time.sleep(pause)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def release_boot(a, bt, img, firmware, d, zoo, say):
    """The release image's default entry, on the screen (rescuegrind1.md §4.1, Open 6).  Its
    default hardware (boot-test.py's qemu_command), the serial port logged to a file, QMP.  Up:
    the console's menu on the serial port (every image but Linux's runs it there too), or, on
    Linux (whose default entry has no serial console), an SSH login by key (stick/add-ssh-key.sh
    on IMG, the caller's own copy in the RAM dir; the guest writes only to its overlay).  Then: a screendump must show something drawn (menu-screen); on a
    desktop (FOCUS_CLICK: Haiku) the console's window clicked until the screen shows it active
    (focus_console, by a USB tablet; nothing typed if it never is); a shell's keys typed on the
    keyboard (shell_keys: the old menu's "1" and Enter, or bko-rescue's s, since RT13), then
    `echo MARK >SERIAL_DEV` with a
    fresh MARK, which must come out of the serial port (keyboard-shell: the shell runs on the
    screen's console); a second screendump must differ from the first (shell-screen).  Linux and
    FreeBSD: an SSH login by key (key-login) and, on Linux, no console=ttyS0 on the kernel's
    command line (default-entry).  Then `poweroff` typed, and the zoo's verdict.  The
    screendumps are kept (PPM and PNG); the hash of the menu's region is recorded, not judged:
    the menu shows the guest's addresses and disks, which vary from boot to boot."""
    plat = a.platform
    os.makedirs(d)
    log = os.path.join(d, "serial.log")
    open(log, "wb").close()
    checks = {}
    tmp = tempfile.mkdtemp(dir=os.path.join(a.ram, "tmp"))
    st = {"proc": None, "ovl": None}
    try:
        release_steps(a, bt, img, firmware, d, zoo, log, tmp, checks, st)
    except (OSError, RuntimeError, ValueError, subprocess.CalledProcessError) as e:
        checks["harness"] = ["HARNESS", f"{type(e).__name__}: {e}"[:300]]
    finally:
        proc = st["proc"]
        if proc is not None and proc.poll() is None:
            proc.kill()
            proc.wait()
        if st["ovl"]:
            good, lines = bt.zoo_guard.verdict(st["ovl"])
            checks["zoo"] = ["PASS" if good else "FAIL", "; ".join(lines)[:300]]
        shutil.rmtree(tmp, ignore_errors=True)
    bad = [f"{k}: {v[1]}" for k, v in checks.items() if v[0] != "PASS"]
    v = "PASS" if not bad else "HARNESS" if "harness" in checks else "FAIL"
    return {"verdict": v, "why": bad[0] if bad else "", "checks": checks}


def release_nic(port, ssh):
    """The release boot's one NIC: slirp with restrict=on, so that nothing typed on its screen
    reaches the internet (Haiku's uefi desktop once took the keys into a web browser's search,
    §15.6); with SSH (key access), the key login's hostfwd.  Without SSH, the machine's default
    model, as QEMU's default NIC (which boot-test.py's command would get) has."""
    if ssh:
        return ["-nic", f"user,restrict=on,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:{port}-:22"]
    return ["-nic", "user,restrict=on"]


def release_steps(a, bt, img, firmware, d, zoo, log, tmp, checks, st):
    plat = a.platform
    port = free_port()
    ssh = None
    if plat in KEY_ACCESS:
        k = os.path.join(tmp, "keys")
        os.mkdir(k, 0o700)
        for name in ("id_ed25519", "ssh_host_ed25519_key"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", f"rg-l1-{name}",
                            "-f", os.path.join(k, name)], check=True)
        with open(os.path.join(k, "ssh_host_ed25519_key.pub"), encoding="utf-8") as f:
            hp = f.read().split()
        kh = os.path.join(k, "known_hosts")
        with open(kh, "w", encoding="utf-8") as f:
            f.write(f"rg-l1-release {hp[0]} {hp[1]}\n")
        subprocess.run([os.path.join(a.tree, "stick", "add-ssh-key.sh"), "--host-key",
                        os.path.join(k, "ssh_host_ed25519_key"), img, os.path.join(k, "id_ed25519.pub")],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        opts = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "HostKeyAlias=rg-l1-release",
                "-o", f"UserKnownHostsFile={kh}", "-o", "StrictHostKeyChecking=yes", "-o", "LogLevel=ERROR",
                "-o", "IdentitiesOnly=yes", "-i", os.path.join(k, "id_ed25519"), "-p", str(port)]

        def ssh(cmd, t=30):
            try:
                return subprocess.run(["ssh", *opts, "backotter@127.0.0.1", cmd], capture_output=True, text=True,
                                      timeout=t, stdin=subprocess.DEVNULL)
            except subprocess.TimeoutExpired:
                return None
    cmd = bt.qemu_command(img, plat, firmware, "usb", tmp)
    _set(cmd, "-serial", f"file:{log}")
    sock = os.path.join(tmp, "qmp.sock")
    cmd += ["-qmp", f"unix:{sock},server=on,wait=off"]
    marklog = log
    if plat in SECOND_SERIAL:
        marklog = os.path.join(d, "serial2.log")
        cmd += ["-serial", f"file:{marklog}"]
    cmd += release_nic(port, ssh is not None)
    cmd += release_pointer(plat)
    if zoo:
        extra, st["ovl"] = bt.zoo_guard.overlays(zoo, tmp)
        cmd += extra
    with open(os.path.join(d, "qemu.out"), "wb") as qo:
        st["proc"] = proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=qo, stderr=subprocess.STDOUT)
    t0 = time.monotonic()
    up = None
    while time.monotonic() - t0 < a.timeout and proc.poll() is None:
        with open(log, "rb") as f:
            text = f.read()
        fl = failure_line(text, bt.FAILURE)
        if fl:
            up = f"boot FAILED: {fl}"
            break
        if plat != "linux" and bt.MENU.search(text):
            up = True
            break
        if plat == "linux":
            r = ssh("id -un", 20)
            if r is not None and r.returncode == 0 and r.stdout.strip() == "backotter":
                up = True
                break
        time.sleep(3)
    secs = round(time.monotonic() - t0)
    if up is not True:
        checks["up"] = ["FAIL", up or (f"QEMU exited (rc {proc.returncode})" if proc.poll() is not None else
                                       f"not up within {a.timeout} s (no menu on the serial port"
                                       + (", no SSH login by key" if plat == "linux" else "") + ")")]
        return
    checks["up"] = ["PASS", f"in {secs} s ({'SSH by key' if plat == 'linux' else 'the menu on the serial port'})"]

    def dump(name, raw=False):
        p = os.path.join(d, name)
        bt.qmp(sock, "screendump", {"filename": p + ".ppm"})
        try:
            bt.qmp(sock, "screendump", {"filename": p + ".png", "format": "png"})
        except (OSError, RuntimeError, ValueError):
            pass
        px = read_ppm(p + ".ppm")
        return px if raw else screen_facts(*px)
    menu = None
    for _ in range(10):
        menu = dump("menu")
        if menu["lit"] >= 0.002:
            break
        time.sleep(3)
    # The screen settles before anything is typed: a desktop still drawing (Haiku's, under uefi)
    # sends the keys wherever its focus happens to be (once, a web browser's search box).
    settled = None
    t2 = time.monotonic()
    while menu["lit"] >= 0.002 and time.monotonic() - t2 < SETTLE_S:
        time.sleep(3)
        now = dump("menu")
        if now["lit"] >= 0.002 and screen_moved(menu, now) < 0.002:
            settled = round(time.monotonic() - t2)
            menu = now
            break
        menu = now
    checks["menu-screen"] = (["PASS", f"{menu['size']}, {menu['lit']:.1%} lit, top {menu['top_sha256'][:12]}, "
                              + (f"still after {settled} s" if settled is not None else
                                 f"still moving after {SETTLE_S} s (typed anyway)")]
                             if menu["lit"] >= 0.002 else ["FAIL", f"the screen is blank ({menu['size']})"])
    mark = f"BKO-VGA-{secrets.token_hex(4).upper()}"
    got = typed = False
    focus = None
    for _ in range(3):
        if plat in FOCUS_CLICK:
            # The console's window must be the active one, as the screen shows it (its tab), or
            # the keys go elsewhere (the desktop, which opens what they select): nothing typed.
            ok, focus = focus_console(bt.qmp, sock, lambda n: dump(n, raw=True))
            if not ok:
                break
        typed = True
        # What the screen's console shows: the serial line's console (the same first screen,
        # the same stick), or Linux's screen itself, read by SSH.
        seen_text = read_bytes(log)
        if plat == "linux" and ssh:
            r = ssh(VCS_TEXT, 20)
            seen_text = r.stdout.encode() if r is not None and r.returncode == 0 else b""
        type_keys(bt.qmp, sock, shell_keys(bt, seen_text))
        time.sleep(4)
        type_keys(bt.qmp, sock, f"echo {mark} >{SERIAL_DEV[plat]}\n")
        t1 = time.monotonic()
        while time.monotonic() - t1 < 20 and not got:
            got = mark.encode() in read_bytes(marklog)
            time.sleep(1)
        if got:
            break
    seen = f" ({focus})" if focus else ""
    checks["keyboard-shell"] = (["PASS", f"typed on the screen's console; {mark} came out of {SERIAL_DEV[plat]}{seen}"]
                                if got else ["FAIL", f"nothing typed: {focus}"] if not typed else
                                ["FAIL", f"{mark} never came out of the serial port "
                                         f"({SERIAL_DEV[plat]}): no shell on the screen{seen}"])
    shell = dump("shell")
    checks["shell-screen"] = (["PASS", f"changed: {shell['sha256'][:12]}, top {shell['top_sha256'][:12]}"]
                              if shell["sha256"] != menu["sha256"] else
                              ["FAIL", "the screen did not change after the keys"])
    if ssh:
        r = ssh("id -un; uname -sr; cat /proc/cmdline 2>/dev/null || sysctl -n kern.console", 30)
        ok = r is not None and r.returncode == 0 and r.stdout.startswith("backotter")
        checks["key-login"] = (["PASS", " | ".join(r.stdout.strip().splitlines()[1:])[:200]] if ok else
                               ["FAIL", (r.stderr.strip()[-200:] if r is not None else "no answer")])
        if plat == "linux":
            checks["default-entry"] = (["FAIL", "no command line read"] if not ok else
                                       ["FAIL", "console=ttyS0 on the command line: not the default entry"]
                                       if "console=ttyS0" in r.stdout else
                                       ["PASS", "no serial console on the kernel's command line"])
    if not typed:
        return   # (no keys for the desktop: release_boot kills QEMU)
    type_keys(bt.qmp, sock, bt.POWEROFF.get(plat, "shutdown -p now") + "\n")
    try:
        proc.wait(timeout=60)
    except subprocess.TimeoutExpired:
        pass


# --- run -------------------------------------------------------------------------------------

def run_main(a):
    out = os.path.join(a.ram, "out")
    os.makedirs(out, exist_ok=True)
    os.makedirs(os.path.join(a.ram, "tmp"), exist_ok=True)
    with open(os.path.join(out, "l1.log"), "a", encoding="utf-8") as say_f:
        return run_parts(a, out, say_f)


def run_parts(a, out, say_f):
    def say(s):
        print(s, flush=True)
        say_f.write(s + "\n")
        say_f.flush()
    parts = a.parts.split(",")
    res = {"platform": a.platform, "parts": parts, "started": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}

    def save():
        with open(os.path.join(out, "results.json"), "w", encoding="utf-8") as f:
            json.dump(res, f, indent=1, sort_keys=True)
            f.write("\n")
    img = os.path.join(a.ram, "test.img")
    shutil.copyfile(a.img, img)
    if a.sha256 and sha256_file(img) != a.sha256:
        res["error"] = f"the copy of {a.img} isn't {a.sha256[:12]} (SHA256SUMS)"
        save()
        say(f"l1 {a.platform}: HARNESS: {res['error']}")
        return 1
    harness = os.path.join(a.ram, "harness")
    bt_path = make_harness(os.path.join(a.tree, "stick"), a.platform, harness)
    bt = load_boot_test(bt_path)
    defaults = platform_defaults(bt, a.platform)
    zoo, zwhy = zoo_dir(a.tree, os.path.join(out, "zoo-ensure.err"))
    res["zoo"] = zoo or f"none: {zwhy}"
    if not zoo:
        say(f"l1 {a.platform}: zoo: FAIL: {zwhy}; the boots go on without it, and the run fails")
    runner = Runner(a, harness, zoo, out, bt)
    on_stop(runner.children)
    floor = a.floor_mib or read_floors(a.floors).get(a.platform)
    if "floor" in parts:
        fr, recs = floor_part(a, runner, img, defaults, say)
        res["floor"] = fr
        res["floor_boots"] = recs
        floor = fr.get("floor_mib") or floor
        say(f"l1 {a.platform} floor: {fr.get('floor_mib')} MiB (uefi {fr.get('uefi')}, bios {fr.get('bios')}; "
            f"{len(recs)} boots)")
        save()
    if "profiles" in parts:
        profiles, unsup = read_profiles(a.profiles_tsv)
        rows = for_platform(profiles, a.platform)
        if a.profiles != "all":
            want = a.profiles.split(",")
            unknown = [n for n in want if n not in {p["name"] for p in rows}]
            if unknown:
                raise ProfileError(f"no profile {', '.join(unknown)} for {a.platform}")
            rows = [p for p in rows if p["name"] in want]
        todo, recs = [], {}
        for p in rows:
            try:
                hw = resolve(p, a.platform, floor, defaults)
            except ProfileError as e:
                recs[p["name"]] = {"verdict": "HARNESS", "why": str(e), "hw": dict(p, ram_mib=None)}
                continue
            cause = unsupported_cause(hw, a.platform, unsup)
            if cause and not a.all_rows:
                recs[p["name"]] = {"verdict": "UNSUPPORTED", "why": cause, "hw": hw}
                say(line_of(a.platform, p["name"], recs[p["name"]]))
                continue
            todo.append((p["name"], hw))
        recs.update(runner.run_rows(todo, img, a.timeout, say))
        for name, r in recs.items():
            exp = r["hw"].get("expect", "pass")
            r["expect"] = exp
            if exp == "fail" and r["verdict"] == "FAIL":
                r["outcome"] = "XFAIL"
            elif exp == "fail" and r["verdict"] == "PASS":
                r["outcome"] = "XPASS"
            else:
                r["outcome"] = r["verdict"]
        res["profiles"] = recs
        res["floor_used"] = floor
        save()
    if "release" in parts:
        rel = os.path.join(a.ram, "release.img")
        shutil.copyfile(a.release_img, rel)
        if a.release_sha256 and sha256_file(rel) != a.release_sha256:
            res["release"] = {"error": f"the copy of {a.release_img} isn't {a.release_sha256[:12]}"}
        else:
            res["release"] = {}
            for fw in ("uefi", "bios"):
                r = release_boot(a, bt, rel, fw, os.path.join(out, f"release-{fw}"), zoo, say)
                res["release"][fw] = r
                say(f"l1 {a.platform} release {fw} (the screen): {r['verdict']}" + (f": {r['why']}" if r["why"] else ""))
                for k, v in r["checks"].items():
                    say(f"    {v[0]:5} {k:15} {v[1]}")
        os.unlink(rel)
        save()
    if "modes" in parts and a.platform == "linux":
        bm = os.path.join(a.tree, "stick", "boot-modes.sh")
        modes = MODES_LINUX
        md = os.path.join(out, "modes")
        r = subprocess.run([bm, "--width", str(a.width), "linux", img, md] + list(modes),
                           stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT,
                           env=dict(os.environ, TMPDIR=os.path.join(a.ram, "tmp")))
        mres = {}
        for m in modes:
            rc = read_text(os.path.join(md, f"boot-{m}.rc")).strip()
            bo = read_text(os.path.join(md, f"boot-{m}.out"))
            why = next((ln.strip() for ln in bo.splitlines() if " FAIL" in ln or ln.startswith(m + ":")), "")
            mres[m] = {"verdict": "PASS" if rc == "0" else "FAIL", "why": "" if rc == "0" else why[:200]}
            say(f"l1 linux mode {m}: {mres[m]['verdict']}" + (f": {mres[m]['why']}" if mres[m]["why"] else ""))
        res["modes"] = {"rc": r.returncode, "modes": mres}
        save()
    os.unlink(img)
    res["ended"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    res["verdict"] = verdict_of(res)
    save()
    say(f"l1 {a.platform}: {res['verdict']}")
    return 0 if res["verdict"] == "PASS" else 1


MODES_LINUX = ("bios", "uefi", "uefi-secureboot", "cdrom", "cdrom-uefi", "bios-2stick", "uefi-2stick",
               "uefi-secureboot-2stick", "uefi-2stick-oldmenu", "bios-toram", "uefi-toram", "uefi-secureboot-toram",
               "bios-toram-lowmem", "uefi-toram-lowmem", "uefi-secureboot-toram-lowmem", "bios-toram-repo",
               "uefi-toram-repo", "uefi-secureboot-toram-repo")


def verdict_of(res):
    """PASS when every part ran and passed (a profile's XFAIL and UNSUPPORTED pass; XPASS,
    FAIL and HARNESS don't), the zoo attached; else FAIL."""
    if res.get("error") or str(res.get("zoo", "")).startswith("none"):
        return "FAIL"
    if "floor" in res and not (res["floor"] or {}).get("floor_mib"):
        return "FAIL"
    for r in (res.get("profiles") or {}).values():
        if r.get("outcome") not in ("PASS", "XFAIL", "UNSUPPORTED"):
            return "FAIL"
    rel = res.get("release")
    if rel is not None and (rel.get("error") or any(v.get("verdict") != "PASS" for v in rel.values()
                                                    if isinstance(v, dict))):
        return "FAIL"
    for r in ((res.get("modes") or {}).get("modes") or {}).values():
        if r["verdict"] != "PASS":
            return "FAIL"
    return "PASS"


def rejudge_main(a):
    """The profile boots of a run's records (rg-L/out/l1/RUN/P) judged again by this l1.py (its
    judge, the tree's boot-test.py FAILURE): results.json rewritten, the old kept as
    results.orig.json.  Exit 0 when the run now passes."""
    d = a.records
    res = read_json(os.path.join(d, "results.json"))
    if not res:
        print(f"l1: no {d}/results.json", file=sys.stderr)
        return 2
    bt = load_boot_test(os.path.join(a.tree, "stick", "boot-test.py"))
    _, unsup = read_profiles(a.profiles_tsv)
    orig = os.path.join(d, "results.orig.json")
    if not os.path.exists(orig):
        shutil.copy(os.path.join(d, "results.json"), orig)
    for key, r in (res.get("profiles") or {}).items():
        bd = os.path.join(d, r.get("dir") or key)
        if not os.path.isfile(os.path.join(bd, "boot.out")) or r.get("verdict") in ("UNSUPPORTED", "HARNESS"):
            continue
        hw = r["hw"]
        runner = Runner(argparse.Namespace(platform=res["platform"]), "", "", d, bt)
        new = runner.finish(hw, bd, r.get("rc"))
        exp = hw.get("expect", "pass")
        new["expect"] = exp
        new["outcome"] = {("fail", "FAIL"): "XFAIL", ("fail", "PASS"): "XPASS"}.get((exp, new["verdict"]), new["verdict"])
        cause = unsupported_cause(hw, res["platform"], unsup)
        if cause and new["verdict"] == "FAIL":
            # (booted before profiles.tsv said so: its FAIL is what confirmed it)
            new["outcome"], new["unsupported"] = "UNSUPPORTED", cause
        if new["outcome"] != r.get("outcome"):
            print(f"{key}: {r.get('outcome')} -> {new['outcome']}")
        res["profiles"][key] = new
        print(line_of(res["platform"], key, new))
    res["verdict"] = verdict_of(res)
    res["rejudged"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    with open(os.path.join(d, "results.json"), "w", encoding="utf-8") as f:
        json.dump(res, f, indent=1, sort_keys=True)
        f.write("\n")
    print(f"l1 {res['platform']}: {res['verdict']} (rejudged)")
    return 0 if res["verdict"] == "PASS" else 1


def parser():
    ap = argparse.ArgumentParser(prog="l1.py", description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    rj = sub.add_parser("rejudge")
    rj.add_argument("records")
    rj.add_argument("--tree", required=True)
    rj.add_argument("--profiles-tsv", default=PROFILES_TSV)
    r = sub.add_parser("run")
    r.add_argument("--platform", choices=PLATS, required=True)
    r.add_argument("--img", required=True)
    r.add_argument("--sha256", default="")
    r.add_argument("--release-img", default="")
    r.add_argument("--release-sha256", default="")
    r.add_argument("--ram", required=True)
    r.add_argument("--tree", required=True)
    r.add_argument("--parts", default="profiles")
    r.add_argument("--profiles", default="all")
    r.add_argument("--profiles-tsv", default=PROFILES_TSV)
    r.add_argument("--floors", default=FLOORS_TSV)
    r.add_argument("--all-rows", action="store_true")
    r.add_argument("--floor-mib", type=int)
    r.add_argument("--width", type=int, default=2)
    r.add_argument("--mem", type=float, default=9.0)
    r.add_argument("--timeout", type=int, default=300)
    b = sub.add_parser("boot")
    b.add_argument("--platform", choices=PLATS, required=True)
    b.add_argument("--img", required=True)
    b.add_argument("--harness", required=True)
    b.add_argument("--log", required=True)
    b.add_argument("--result", required=True)
    b.add_argument("--name", default="")
    b.add_argument("--firmware", choices=FIRMWARE, required=True)
    b.add_argument("--ram-mib", type=int, required=True)
    b.add_argument("--cpus", type=int, required=True)
    b.add_argument("--machine", choices=("q35", "pc"), required=True)
    b.add_argument("--bus", choices=BUSES[1:], required=True)
    b.add_argument("--extra", choices=EXTRAS, required=True)
    b.add_argument("--vga", choices=VGAS, required=True)
    b.add_argument("--zoo", default="")
    b.add_argument("--timeout", type=int, default=300)
    return ap


def main(argv=None):
    a = parser().parse_args(argv)
    if a.cmd == "boot":
        return boot_main(a)
    if a.cmd == "rejudge":
        return rejudge_main(a)
    try:
        return run_main(a)
    except ProfileError as e:
        print(f"l1: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
