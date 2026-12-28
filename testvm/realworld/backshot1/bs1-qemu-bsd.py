#!/usr/bin/env python3
"""Rehearse BackShot1's FreeBSD lane in QEMU: the whole cycle the A100 will run.

Usage: bs1-qemu-bsd.py [--layouts L[,L...]|all] [--rounds N|0] [--port N]
                       [--tool-root DIR] [--no-bootstrap] [--release R]
                       TEST_IMG MEDIA_DIR WORK_DIR

docs/design/freebsd-bs1.md, "The rehearsal" and F7.  TEST_IMG is a FreeBSD
rescue image from "make-img-bsd.sh --test freebsd", MEDIA_DIR the memstick and
its signed announcement, as for freebsd-bootstrap-qemu.sh, which runs first
(for the first layout) and leaves in WORK_DIR BackShot1's keys, the conf, the
stick's copy, the NVMe disk (BKOBSDNVME01) with that layout installed, the
lane drive (BKOBSDLANE01) formatted and staged with the memstick's
repository, the stand-in mybig512 (012345678921: GPT, XFS, its GUID in
NEVER_PARTUUIDS), and OVMF's variables with the install's FreeBSD entry.
--no-bootstrap: WORK_DIR holds that already.  --release R: the FreeBSD
release the FreeBSD layouts install, 15.2 (the default since 2026-12-19)
or 15.1: freebsd-bootstrap-qemu.sh's FREEBSD_RELEASE (MEDIA_DIR holds that
release's memstick and its checksums; 15.2's repository goes to the
drive's backshot1/freebsd/media-15.2, 15.1's to backshot1/freebsd/media),
and every FreeBSD layout's bootstrap here gets --release R and that media;
each source is checked to be that release (freebsd-version -u), with the
fixed ed25519 host key its only one (15.2's rc.d/sshd makes a
mldsa44-ed25519 one too unless it is off), and its run named
freebsd-R-.  The stick stays the 15.1-based image.

Then one QEMU, the A100 in small: the NVMe, the stick and the lane drive on
EHCI all plugged in, no bootindex, so OVMF boots by its NVRAM alone (with a
bootindex it deletes the entries QEMU's boot order doesn't name, as F6 saw),
and every boot from here on is the firmware's choice: BootOrder's FreeBSD
entry, or BootNext.  The driver (backshot1, BS1_CONF=WORK_DIR/bs1.conf) runs
here as on the Mac: ssh through WORK_DIR/bin/ssh (the forwarded port), and
`find-rescue` with an arp that answers 127.0.0.1 for the A100's MAC.  For
each layout (zfs, ufs, zfs-geli in turn, by default; each but the first
installed over the last from the stick, which `to-stick` boots, by
freebsd-bootstrap.sh, whose deletion of the last install's FreeBSD entry
then meets real NVRAM):

  source    adopt; the tool root for the stick (D5): `backshot1 tools`,
            which builds it on the installed system the first time
            (bs1-tools: pkg --rootdir's bash and python3, trimmed to what
            they load; --tool-root sends one built before) and finds it
            current after; stage, whose own `bs1-tools ensure` finds it
            current; preflight; with the stand-in plugged in (QEMU's
            monitor, hot), adopt, stage, tools, preflight, phase1, unlock,
            list, to-stick and cycle are each refused naming it, and
            nothing changes (NVRAM, runs/); phase1
  round 1   to-stick: BootNext honoured once (BootCurrent "BKO rescue", no
            BootNext, BootOrder as before); on the stick, a tool root with
            a file moved aside stops list, naming bs1-tools-check; plan,
            phase2 and list refused with the stand-in; a wrong
            --erase-serial refused; plan changes nothing on the NVMe;
            phase2; reboot; wait-host: the restored ESP's entry booted,
            BootOrder as before, no BootNext; verify refused with the
            stand-in, then verify PASS
  rounds    2..N: `cycle RUN N-1` (zfs-geli: the same steps one by one, as
            cycle refuses an attended run, which is checked); after each,
            BootOrder as after round 1 and no more boot entries

GELI (zfs-geli): the loader's prompts are typed by testvm/console-boot.py
and counted on the console: one at the source's boot, two a round (the
stick's loader probes the NVMe too, then the restored system's), none for
the other layouts.

Family F (zfs-bootpool-geli, F11; named, not in `all`): the boot pool
layout, whose loader.lua asks "GELI Passphrase:" (typed, counted) until
adopt's family F step (bs1-luks) writes /boot/lua/local.lua, the record
/etc/backshot1/geli-unlock and the drive's keys/loader-mark; adopt again
changes nothing.  Then D7's boots of the installed system: without the lane
drive (unplugged by the monitor, the prompt comes and is typed, kenv
bs1.unlock=none), then with it (nothing typed, no prompt from the loader or
the kernel, bs1.unlock=drive:diskNpM), so the preflight says UNLOCK=drive.
A round's boots ask nothing: the stick's loader tastes only GELIBOOT
providers, and the restored system reads the drive (verify checks
bs1.unlock), so `cycle` runs rounds 2..N.  The lane's boots carry no
bootindex (a bootindex has OVMF delete the NVRAM entries QEMU's boot order
doesn't name, F6), so OVMF connects every device, the lane drive too: family
G's arrangement, "a boot with none connects everything", and on the A100 the
same holds only if its firmware shows the USB drive to loader.efi (F2's
lsdev).  --rounds 0 stops after phase 1 (the source's boots alone).  After each verify, what the manifests show changed is
sorted by bs1-manifest's FreeBSD churn list (churn.txt), to settle it.
The stand-in's image keeps its SHA-256 through all of it.

GhostBSD (ghostbsd-zfs, F13; named, not in `all`): installed by
ghostbsd-bootstrap.sh (pc-sysinstall from the ISO's live system, Install
Station's ZFS layout, the desktop kept), from GHOSTBSD_MEDIA (the ISO and
its .sha256, freebsd-bootstrap-qemu.sh), its entry "GhostBSD" on
\\EFI\\ghostbsd\\BOOTX64.EFI; the boot checks read that label for it, and the
bootstrap of the next layout deletes it as it does FreeBSD's.  The VM has
8 GiB of RAM (the bootstrap's live system) and freebsd-bootstrap-qemu.sh
makes the NVMe and the lane drive 32 GiB (WITH_GHOSTBSD=1).  GhostBSD has no
FreeBSD-ports repository, so the stick's tool root comes from a FreeBSD
layout before it (as on the A100, built at F8) or from --tool-root; a run
whose first layout is GhostBSD's needs --tool-root.  After its install
boots: os-release ghostbsd, the user tester, no Setup Station, lightdm up,
/boot/efi from fstab, and how long an SSH login takes (R5).  --stock-esp
installs it with the bootstrap's --stock-esp, as a stock install has its
ESP: no fstab line, not mounted (F13's R1), so the backup doesn't hold it,
bko-holt's dump keeps it as an image, adopt and the preflight say so, and
each verify checks it came back byte for byte; the boot checks then want
nda0p1 unmounted and in no fstab line.

MidnightBSD (midnightbsd-zfs, midnightbsd-ufs; docs/design/midnightbsd.md,
G7; named, not in `all`): installed by midnightbsd-bootstrap.sh from
MIDNIGHTBSD_MEDIA (testvm/midnightbsd/make-dist.sh's sets), its entry
"MidnightBSD" on \\efi\\midnightbsd\\loader.efi.  A run with one of them is the
X13 in small: its conf (x13-bsd.conf), its host name, an Intel network port
(e1000e, em(4)).  The installed system calls the NVMe disk nvd0, the stick
nda0.  MidnightBSD can neither build nor run the stick's tool root, so a run
whose first layout is one of these needs --tool-root, a root with its
BS1-TOOLS manifest.

Everything is written in WORK_DIR (the stage's temporary copy too).  On any
amd64 KVM host, under `cmp-run.sh --reserve 14 6` from /mnt/bko-ram with a
--port of its own: `all` with 3 rounds on Chopin, 2026-12-08, took 43 min
and left WORK_DIR at 12 GiB (the lane drive with three layouts' runs, the
NVMe, the stick's copy, the tool root); `zfs-geli` alone, 20 min, 7.4 GiB.
Exits 0 and prints PASS if all of that held.
"""

import argparse
import fnmatch
import importlib.machinery
import importlib.util
import os
import re
import shutil
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
RW = os.path.dirname(HERE)
CONSOLE_BOOT = os.path.join(RW, "..", "console-boot.py")
BOOTSTRAP_QEMU = os.path.join(RW, "freebsd-bootstrap-qemu.sh")
DRIVER = os.path.join(HERE, "backshot1")
OVMF = "/usr/share/OVMF"
# freebsd-bootstrap-qemu.sh's: the serials, the A100's MAC (one of the
# driver's MACS), the installer's label.
SERIAL, LANE, STICK, NEVER = "BKOBSDNVME01", "BKOBSDLANE01", "BKOBSDSTICK1", "012345678921"
MAC = "00:e0:4c:68:23:c3"
LAYOUTS = ("zfs", "ufs", "zfs-geli", "zfs-bootpool-geli", "ghostbsd-zfs", "midnightbsd-zfs", "midnightbsd-ufs")
ALL = ("zfs", "ufs", "zfs-geli")
B = "/mnt/bs1-backup/backshot1"
# freebsd-bootstrap.sh's --release: the releases it knows, and its default.
RELEASES, DEFAULT_RELEASE = ("15.1", "15.2"), "15.2"
RESCUE_LABEL, OS_LABEL = "BKO rescue", "FreeBSD"
# The installs' labels: FreeBSD's, GhostBSD's (ghostbsd-bootstrap.sh) and
# MidnightBSD's (midnightbsd-bootstrap.sh).
OS_LABELS = ("FreeBSD", "GhostBSD", "MidnightBSD")
MIDNIGHT = "midnightbsd-"
MIDNIGHT_VERSION = "4.1.0"
# GELIBOOT's loader ("GELI Passphrase for disk0p3:"), loader.lua's for
# geom_eli_passphrase_prompt ("GELI Passphrase:"), the kernel's ("Enter
# passphrase for nda0p4:").
PROMPT = re.compile(rb"GELI Passphrase(?: for|:)|Enter passphrase for", re.I)
KERNEL_PROMPT = re.compile(rb"Enter passphrase for", re.I)
LANE_DEV = "/dev/ufs/BS1BSD"
UMOUNT_LANE = f"m=$(mount -p | awk '$1 == \"{LANE_DEV}\" {{ print $2 }}'); [ -z \"$m\" ] || umount $m; sync"
ANSI = re.compile(rb"\x1b\[[0-9;?]*[A-Za-z]")
# FreeBSD's efibootmgr: "+Boot0004* FreeBSD HD(...)/File(...)" ("+" the
# current one, "*" active), then a line of the device's name.
ENTRY = re.compile(r"^([+ ]?)Boot([0-9A-Fa-f]{4})([* ]) (.*)$")
# The stick's DRIVE and tool root, as the driver's run_on_drive has them.
TOOLS = f"t={B}/freebsd/tools/usr/local; export LD_LIBRARY_PATH=$t/lib"
# The disk whose ident is %s (diskinfo -v, which needs root: %s is mdo or
# nothing), as freebsd-bootstrap-qemu.sh's print_disk: its first 8 MiB, its
# last 1 MiB and its partition table, hashed.
DISK_OF = r'''d=$(for x in $(sysctl -n kern.disks); do %(su)sdiskinfo -v $x 2>/dev/null | grep -q "^[[:space:]]*%(id)s[[:space:]]*# Disk ident" && echo $x; done)'''
FINGERPRINT = DISK_OF + r'''; [ -n "$d" ] || exit 1
s=$(%(su)sdiskinfo $d | awk '{ print $3 }'); { %(su)sdd if=/dev/$d bs=1m count=8 2>/dev/null; %(su)sdd if=/dev/$d bs=1m skip=$((s / 1048576 - 1)) count=1 2>/dev/null; %(su)sgpart backup $d 2>/dev/null; } | sha256'''
fails = []


def check(ok, what):
    print(f"  {'ok  ' if ok else 'FAIL'}  {what}", flush=True)
    if not ok:
        fails.append(what)
    return ok


def parse_efibootmgr(text):
    """FreeBSD's `efibootmgr -v`: {"current", "next" (numbers, upper case, or
    None), "order" (a list), "entries" ({number: (active, description)})}."""
    nv = {"current": None, "next": None, "order": [], "entries": {}}
    for line in text.splitlines():
        m = re.match(r"^(BootCurrent|BootNext|BootOrder)\s*:\s*(.*)$", line)
        if m:
            v = [x.strip().upper() for x in m.group(2).split(",") if x.strip()]
            if m.group(1) == "BootOrder":
                nv["order"] = v
            else:
                nv["current" if m.group(1) == "BootCurrent" else "next"] = v[0] if v else None
            continue
        m = ENTRY.match(line)
        if m:
            nv["entries"][m.group(2).upper()] = (m.group(3) == "*", m.group(4).strip())
    return nv


def label_of(description):
    """An entry's label: its description up to the device path ("FreeBSD
    HD(1,GPT,...)/File(...)" is FreeBSD's; "UEFI QEMU NVMe Ctrl 1 PciRoot(...)")."""
    m = re.match(r"^(.*?)(?:\s+[A-Za-z][A-Za-z0-9]*\(.*)?$", description)
    return m.group(1).strip() if m else description.strip()


def labelled(nv, label):
    """The entries labelled LABEL, sorted."""
    return sorted(n for n, (_, d) in nv["entries"].items() if label_of(d) == label)


def os_label(layout):
    """The boot entry's label LAYOUT's install makes."""
    return "GhostBSD" if layout.startswith("ghostbsd-") else "MidnightBSD" if layout.startswith(MIDNIGHT) else OS_LABEL


def os_entries(nv):
    """The entries labelled as one of the installs' (OS_LABELS), sorted."""
    return sorted(n for label in OS_LABELS for n in labelled(nv, label))


def media_for(release):
    """The drive's media directory for RELEASE's repository, and the
    bootstrap's option for it, always named (its default is 15.2 since
    2026-12-19).  15.1's is freebsd/media, from before --release; another
    release's freebsd/media-RELEASE."""
    media = f"{B}/freebsd/media" if release == "15.1" else f"{B}/freebsd/media-{release}"
    return media, f"--release {release} "


def midnight_facts(out):
    """`midnightbsd-version -ku; ls /etc/ssh/ssh_host_*_key; sysctl -n
    kern.disks` on a MidnightBSD source: (ok, what it says).  Ok if the
    kernel and the userland are 4.1.0's, the fixed ed25519 key is the only
    host key and the NVMe disk is nvd0."""
    lines = [ln.strip() for ln in out.splitlines() if ln.strip()]
    vers, keys = lines[:2], [ln.rsplit("/", 1)[-1] for ln in lines[2:-1]]
    disks = lines[-1].split() if len(lines) > 2 else []
    ok = vers == [MIDNIGHT_VERSION] * 2 and keys == ["ssh_host_ed25519_key"] and "nvd0" in disks
    return ok, f"kernel and userland {' '.join(vers) or '?'}; host keys {' '.join(keys) or 'none'}; disks {' '.join(disks) or '?'}"


def release_facts(out, release):
    """`freebsd-version -u; ls /etc/ssh/ssh_host_*_key` on a source: (ok,
    what it says).  Ok if the userland is RELEASE's (15.2-RELEASE, or a
    patch level of it) and the fixed ed25519 key is the only host key."""
    lines = [ln.strip() for ln in out.splitlines() if ln.strip()]
    ver = lines[0] if lines else "?"
    keys = [ln.rsplit("/", 1)[-1] for ln in lines[1:]]
    ok = re.fullmatch(re.escape(release) + r"-RELEASE(-p[0-9]+)?", ver) is not None and keys == ["ssh_host_ed25519_key"]
    return ok, f"{ver}; host keys {' '.join(keys) or 'none'}"


def bootstrap_for(layout, stock_esp=False, release=None, host="a100"):
    """How the stick installs LAYOUT: its command, its exit and output
    files, the line that says it ended well, its NVRAM line, and how long
    to wait (seconds).  STOCK_ESP: GhostBSD's ESP as a stock install has it
    (the bootstrap's --stock-esp).  RELEASE: FreeBSD's (DEFAULT_RELEASE
    unless named).  HOST: the conf's SOURCE_HOST."""
    if layout.startswith(MIDNIGHT):
        return {"cmd": f"mdo sh {B}/midnightbsd/midnightbsd-bootstrap.sh {SERIAL} {layout[len(MIDNIGHT):]} {B}/midnightbsd/media {B}/keys {host}",
                "run": "/var/run/backotter/midnightbsd-install", "ok": "BKO-MIDNIGHTBSD-INSTALL-OK", "label": "MidnightBSD",
                "name": "midnightbsd-bootstrap.sh", "limit": 2400}
    if layout.startswith("ghostbsd-"):
        return {"cmd": f"mdo sh {B}/ghostbsd/ghostbsd-bootstrap.sh {SERIAL} {layout[len('ghostbsd-'):]} {B}/ghostbsd/media {B}/keys {host}"
                       + (" --stock-esp" if stock_esp else ""),
                "run": "/var/run/backotter/ghostbsd-install", "ok": "BKO-GHOSTBSD-INSTALL-OK", "label": "GhostBSD",
                "name": "ghostbsd-bootstrap.sh", "limit": 3600}
    media, opt = media_for(release or DEFAULT_RELEASE)
    return {"cmd": f"mdo sh {B}/freebsd/freebsd-bootstrap.sh {opt}{SERIAL} {layout} {media} {B}/keys {host}",
            "run": "/var/run/backotter/freebsd-install", "ok": "BKO-FREEBSD-INSTALL-OK", "label": "FreeBSD",
            "name": "freebsd-bootstrap.sh", "limit": 2400}


def deleted_entries(log):
    """The entries a bootstrap's log says it deleted (the last install's,
    any of OS_LABELS)."""
    return re.findall(rf"deleting Boot([0-9A-F]{{4}}), the last install's (?:{'|'.join(OS_LABELS)}) entry on nda0", log)


# GhostBSD's install, as the boot after it shows it: (what, its pattern in
# GHOST_FACTS's output).
GHOST_FACTS = ("sed 's/^/OSREL /' /etc/os-release; sed 's/^/FSTAB /' /etc/fstab; mount -p; ls /etc/rc.conf.d | sed 's/^/RCCONFD /'; "
               "ps -axo comm | sed 's/^/PROC /'; id tester 2>&1 | sed 's/^/TESTER /'; sysrc -a | sed 's/^/RC /'; "
               "grep '^autologin' /usr/local/etc/lightdm/lightdm.conf 2>/dev/null | sed 's/^/LIGHTDM /'; true")


def ghostbsd_checks(facts, stock_esp=False):
    """[(ok, what)] for GHOST_FACTS's output on a fresh GhostBSD install;
    STOCK_ESP: its ESP as a stock install has it, in no fstab line and not
    mounted."""
    has = lambda rx: re.search(rx, facts, re.M) is not None   # noqa: E731
    if stock_esp:
        esp = (not has(r"^FSTAB [^#\n]*\s/boot/efi\s") and not has(r"^/dev/nda0p1\s"),
               "the ESP (nda0p1) in no fstab line and not mounted, as a stock install (--stock-esp)")
    else:
        esp = (has(r"^FSTAB /dev/nda0p1\s+/boot/efi\s+msdosfs\s") and has(r"^/dev/nda0p1\s+/boot/efi\s+msdosfs\s"),
               "/boot/efi is nda0p1, from fstab, mounted")
    return [
        (has(r'^OSREL ID="?ghostbsd"?$'), "os-release ID=ghostbsd"),
        (has(r"^zroot/ROOT/default\s+/\s+zfs\s"), "/ is zroot/ROOT/default"),
        esp,
        (has(r"^TESTER uid=") and not has(r"^RCCONFD initial_setup$"), "the user tester, and Setup Station off"),
        (has(r"^PROC lightdm$") and not has(r"^LIGHTDM autologin-user=\S"), "lightdm running, nobody logged in by it"),
        (has(r"^RC firewall_myservices: .*\b22/tcp\b") and has(r"^RC ifconfig_vtnet0: DHCP$"), "22/tcp through ipfw, vtnet0 by DHCP"),
    ]


def prompts(log, start, end=None):
    """The GELI passphrase prompts on the console between two offsets."""
    return len(PROMPT.findall(ANSI.sub(b"", log[start:end])))


def names_standin(out, never, guid):
    """A refusal names the stand-in three ways (bs1-lane's guard): its ident,
    its partition's XFS and its GUID."""
    return (f"ident {never} is mybig512's" in out and "holds XFS" in out
            and f"guid {guid.lower()} is mybig512's" in out.lower())


def conf_value(conf_text, key):
    """KEY's value in a plain-assignment conf (bs1.conf), unquoted."""
    val = None
    for line in conf_text.splitlines():
        m = re.match(rf"^{key}=(.*)$", line.strip())
        if m:
            val = m.group(1).strip().strip("\"'")
    return val


def cycle_entries(out):
    """`backshot1 cycle`'s per-round count of the firmware's boot entries:
    {round: count}."""
    return {int(m.group(1)): int(m.group(2))
            for m in re.finditer(r"^=== round ([0-9]+) of [0-9]+: ([0-9]+) firmware boot entries", out, re.M)}


def manifest_module(path=None):
    """bs1-manifest, beside this script, as a module."""
    path = path or os.path.join(HERE, "bs1-manifest")
    loader = importlib.machinery.SourceFileLoader("bs1_manifest", path)
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


def churn(mf, old, new):
    """What differs between two manifests' rows (bs1-manifest's read()),
    sorted the way the comparison sees it: {key: [paths]}, KEY a pattern of
    FREEBSD_EXPECTED or "remade:" one of FREEBSD_REMADE (the mtime alone),
    "general" (the general lists: EXPECTED, ADDED, GONE, META_EXPECTED), or
    "unexpected" (a mode or owner that moved too: no path excuses it)."""
    out = {}
    bsd, remade = mf.freebsd_lists(old)

    def put(key, p):
        out.setdefault(key, []).append(p)

    def diff(p):
        if p not in old or p not in new:
            return True
        return not mf.same(p, old[p], new[p], None, None, None, remade)

    for p in sorted(set(old) | set(new)):
        if not diff(p):
            r = next((f"remade:{pat}" for pat in remade if p in old and p in new
                      and old[p] != new[p] and fnmatch.fnmatch(p, pat)), None)
            if r:
                put(r, p)
            continue
        moved = mf.meta_moved("changed", old[p], new[p]) if p in old and p in new else {}
        if moved:
            put("general" if mf.meta_expected(p, old[p], new[p], moved) else "unexpected", p)
            continue
        pat = next((pat for pat in bsd if fnmatch.fnmatch(p, pat)), None)
        if pat:
            put(pat, p)
        elif mf.expected(p, None, None, p not in old, missing=p not in new):
            put("general", p)
        else:
            put("unexpected", p)
    return out


def churn_lines(seen, mf):
    """The churn report: each FREEBSD_EXPECTED pattern (the boot-pool
    layout's FREEBSD_BOOTPOOL_EXPECTED too) with how many
    paths it took in how many verifies, those it never took, and the rest."""
    lines = []
    for pat in (list(mf.FREEBSD_EXPECTED) + list(mf.FREEBSD_BOOTPOOL_EXPECTED) + [f"remade:{p}" for p in mf.FREEBSD_REMADE]
                + ["general", "unexpected"]):
        hits = seen.get(pat, [])
        paths = sorted({p for _, ps in hits for p in ps})
        n = sum(1 for _, ps in hits if ps)
        shown = " ".join(paths[:8]) + (f" ... {len(paths) - 8} more" if len(paths) > 8 else "")
        lines.append(f"{pat}\t{n} verifies\t{len(paths)} paths\t{shown or '-'}")
    return lines


class Ssh:
    def __init__(self, keys, port):
        self.base = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=30",
                     "-i", os.path.join(keys, "id_ed25519"), "-o", "IdentitiesOnly=yes", "-o", "HostKeyAlias=bs1-thinkpad",
                     "-o", f"UserKnownHostsFile={os.path.join(keys, 'known_hosts')}", "-o", "StrictHostKeyChecking=yes",
                     "-p", str(port)]

    def run(self, user, command, timeout=600, input=None, binary=False):
        """(rc, stdout+stderr), or (rc, stdout bytes) with BINARY."""
        r = subprocess.run(["timeout", str(timeout), *self.base, f"{user}@127.0.0.1", command],
                           input=input, capture_output=True, stdin=None if input is not None else subprocess.DEVNULL)
        if binary:
            return r.returncode, r.stdout
        return r.returncode, (r.stdout + r.stderr).decode(errors="replace")


class Monitor:
    """QEMU's human monitor on a unix socket."""

    def __init__(self, path):
        self.path = path

    def cmd(self, line, timeout=30):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(timeout)
        s.connect(self.path)
        try:
            buf = b""

            def prompt():
                nonlocal buf
                while not ANSI.sub(b"", buf).rstrip().endswith(b"(qemu)"):
                    c = s.recv(4096)
                    if not c:
                        break
                    buf += c
            prompt()
            buf = b""
            s.sendall(line.encode() + b"\n")
            prompt()
            return ANSI.sub(b"", buf).decode(errors="replace")
        finally:
            s.close()


class Rehearsal:
    def __init__(self, a):
        self.a = a
        self.ghost = any(x.startswith("ghostbsd-") for x in a.layouts)
        # As freebsd-bootstrap-qemu.sh's: x13-bsd.conf and an Intel port.
        self.midnight = any(x.startswith(MIDNIGHT) for x in a.layouts)
        self.host = "x13" if self.midnight else "a100"
        self.w = os.path.abspath(a.work)
        self.k = os.path.join(self.w, "keys")
        self.pw = os.path.join(self.k, "disk-passphrase")
        self.ssh = Ssh(self.k, a.port)
        self.log_path = os.path.join(self.w, "console-lane.log")
        self.mon = Monitor(os.path.join(self.w, "mon.sock"))
        self.vm = None
        self.standin_n = 0
        self.lane_n = 0
        self.mf = manifest_module()
        self.churn_seen = {}
        self.churned = set()
        os.makedirs(os.path.join(self.w, "tmp"), exist_ok=True)
        self.env = dict(os.environ, BS1_CONF=os.path.join(self.w, "bs1.conf"), BS1_KEYS=self.k,
                        BS1_STATE=os.path.join(self.w, "state"), BS1_HOST="127.0.0.1", BS1_PREFIX="127.0.0",
                        BS1_LOCK_DIR=os.path.join(self.w, "lock"),    # rehearsals share one serial
                        # The testbed's claim here too, never on Chopin.
                        FARM_CLAIM_HOST="local", FARM_CLAIM_ID="qemu", TESTBED_CLAIM_DIR=os.path.join(self.w, "claims"),
                        TMPDIR=os.path.join(self.w, "tmp"), PATH=f"{self.w}/bin:{os.environ['PATH']}")

    # ---- the driver, ssh, the console
    def drv(self, *args, timeout=1800, quiet=False):
        r = subprocess.run(["timeout", str(timeout), "bash", DRIVER, *args], env=self.env, stdin=subprocess.DEVNULL,
                           capture_output=True)
        out = (r.stdout + r.stderr).decode(errors="replace")
        with open(os.path.join(self.w, "driver.log"), "a") as f:
            f.write(f"##### backshot1 {' '.join(args)}  (exit {r.returncode}, {time.strftime('%H:%M:%S')})\n{out}\n")
        if not quiet:
            tail = [ln for ln in out.splitlines() if ln.strip()][-3:]
            print(f"  backshot1 {' '.join(args)}: exit {r.returncode}" + "".join(f"\n      | {ln[:200]}" for ln in tail), flush=True)
        return r.returncode, out

    def on(self, user, command, timeout=600, **kw):
        return self.ssh.run(user, command, timeout, **kw)

    def console(self):
        try:
            with open(self.log_path, "rb") as f:
                return f.read()
        except OSError:
            return b""

    def offset(self):
        return len(self.console())

    def prompts_since(self, at):
        return prompts(self.console(), at)

    def wait_user(self, user, timeout=600):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.vm is not None and self.vm.poll() is not None:
                return False
            if self.on(user, "true", 30)[0] == 0:
                return True
            time.sleep(5)
        return False

    def nv(self, user):
        su = "mdo " if user == "backotter" else ""
        rc, out = self.on(user, f"{su}efibootmgr -v", 60)
        return parse_efibootmgr(out) if rc == 0 else None

    # ---- the lane VM: every device plugged in, no bootindex
    def start(self):
        internal = os.path.join(os.environ.get("DISK_DIR") or self.w, "internal.qcow2")
        sock = os.path.join(self.w, "mon.sock")
        if os.path.exists(sock):
            os.remove(sock)
        # (GhostBSD's bootstrap holds its live system in an md: 8 GiB.)
        mem = "8192" if self.ghost else "4096"
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", mem, "-display", "none",
               "-machine", "q35", "-monitor", f"unix:{sock},server=on,wait=off",
               "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF}/OVMF_CODE_4M.fd",
               "-drive", f"if=pflash,format=raw,unit=1,file={self.w}/vars.fd",
               "-device", "usb-ehci,id=ehci", "-device", "virtio-rng-pci",
               "-drive", f"if=none,id=internal,format=qcow2,file={internal},discard=unmap",
               "-device", f"nvme,drive=internal,serial={SERIAL}",
               "-drive", f"if=none,id=stick,format=qcow2,file={self.w}/stick.qcow2",
               "-device", f"usb-storage,bus=ehci.0,drive=stick,serial={STICK}",
               "-drive", f"if=none,id=lane,format=raw,file={self.w}/lane.raw,discard=unmap",
               "-device", f"usb-storage,bus=ehci.0,drive=lane,serial={LANE},id=lanedev0",
               "-nic", f"user,model={'e1000e' if self.midnight else 'virtio-net-pci'},mac={MAC},hostfwd=tcp:127.0.0.1:{self.a.port}-:22",
               "-serial", "stdio"]
        self.qlog = open(os.path.join(self.w, "qemu-lane.log"), "ab")
        self.vm = subprocess.Popen(["python3", CONSOLE_BOOT, self.log_path, self.pw, "--", *cmd],
                                   stdin=subprocess.DEVNULL, stdout=self.qlog, stderr=subprocess.STDOUT)
        for _ in range(30):
            if os.path.exists(sock):
                break
            time.sleep(1)

    def stop(self):
        if self.vm is None:
            return
        for user, c in (("root", "shutdown -p now"), ("backotter", "mdo shutdown -p now")):
            self.on(user, c, 30)
        try:
            self.vm.wait(timeout=120)
        except subprocess.TimeoutExpired:
            # TERM: console-boot.py passes it on to its QEMU.
            self.vm.terminate()
            try:
                self.vm.wait(timeout=90)
            except subprocess.TimeoutExpired:
                self.vm.kill()
                self.vm.wait()
        self.vm = None
        self.qlog.close()

    # ---- the stand-in mybig512, plugged in and out through the monitor
    def standin_count(self, user):
        su = "mdo " if user == "backotter" else ""
        rc, out = self.on(user, f"for x in $(sysctl -n kern.disks); do {su}diskinfo -v $x 2>/dev/null; done | "
                                f"grep -c '^[[:space:]]*{NEVER}[[:space:]]*# Disk ident' || true", 60)
        return int(out.split()[-1]) if rc == 0 and out.split() and out.split()[-1].isdigit() else -1

    def standin(self, user, plug):
        if plug:
            self.standin_n += 1
            n = self.standin_n
            self.mon.cmd(f"drive_add 0 if=none,id=never{n},format=raw,file={self.w}/never.raw")
            self.mon.cmd(f"device_add usb-storage,bus=ehci.0,drive=never{n},serial={NEVER},id=neverdev{n}")
        else:
            self.mon.cmd(f"device_del neverdev{self.standin_n}")
        want = 1 if plug else 0
        for _ in range(30):
            if self.standin_count(user) == want:
                time.sleep(3)       # GPT and the XFS tasted too
                return check(True, f"the stand-in mybig512 {'plugged in' if plug else 'unplugged'} ({user}'s side)")
            time.sleep(2)
        return check(False, f"the stand-in mybig512 {'plugged in' if plug else 'unplugged'} ({user}'s side): the system doesn't see it so")

    # ---- the lane drive, out and in again (family F's boots)
    def lane_present(self, user):
        su = "mdo " if user == "backotter" else ""
        rc, out = self.on(user, f"{su}test -e {LANE_DEV} && echo yes || echo no", 60)
        return out.strip().split()[-1:] == ["yes"] if rc == 0 else None

    def lane_drive(self, user, plug):
        if plug:
            self.lane_n += 1
            n = self.lane_n
            self.mon.cmd(f"drive_add 0 if=none,id=lane{n},format=raw,file={self.w}/lane.raw,discard=unmap")
            self.mon.cmd(f"device_add usb-storage,bus=ehci.0,drive=lane{n},serial={LANE},id=lanedev{n}")
        else:
            self.mon.cmd(f"device_del lanedev{self.lane_n}")
        for _ in range(30):
            if self.lane_present(user) is plug:
                return check(True, f"the lane drive {'plugged in' if plug else 'unplugged'} ({user}'s side)")
            time.sleep(2)
        return check(False, f"the lane drive {'plugged in' if plug else 'unplugged'} ({user}'s side): the system doesn't see it so")

    def wait_down(self, user, timeout=180):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.on(user, "true", 10)[0] != 0:
                return True
            time.sleep(2)
        return False

    def unlock_boot(self, layout, drive):
        """Family F: the installed system restarted with the lane drive
        (nothing typed: no prompt from the loader or the kernel, bs1.unlock
        drive:DEV) or without it (loader.lua's prompt, typed by
        console-boot.py, once; bs1.unlock none)."""
        what = "with the lane drive" if drive else "without the lane drive"
        self.on("root", UMOUNT_LANE, 120)
        if not drive and not self.lane_drive("root", False):
            return False
        at = self.offset()
        self.on("root", "shutdown -r now", 30)
        if not check(self.wait_down("root") and self.wait_user("root", 900), f"{layout}: the installed system restarts {what} and answers root's SSH"):
            return False
        log = ANSI.sub(b"", self.console()[at:])
        n, k = len(PROMPT.findall(log)), len(KERNEL_PROMPT.findall(log))
        _, kv = self.on("root", "kenv -q bs1.unlock", 60)
        kv = kv.strip()
        said = re.findall(rb"BackShot1: [^\r\n]*", log)
        said = said[-1].decode(errors="replace") if said else "nothing from local.lua"
        if drive:
            check(n == 0 and re.fullmatch(r"drive:disk[0-9]+p[0-9]+", kv) is not None,
                  f"{layout}: {what}, nothing typed: {n} prompt(s) (want 0), bs1.unlock={kv or '?'}; the loader: {said}")
        else:
            check(n == 1 and k == 0 and kv == "none",
                  f"{layout}: {what}: {n} prompt(s) typed (want 1, loader.lua's), {k} from the kernel (want 0), bs1.unlock={kv or '?'}; the loader: {said}")
            if not self.lane_drive("root", True):
                return False
        return True

    def family_f(self, layout, out):
        """After adopt: family F's files, a second adopt that changes
        nothing, and D7's two boots of the installed system."""
        rc, facts = self.on("root", f"grep -x 'family=F' /etc/backshot1/luks-unlock && test -s /boot/lua/local.lua && "
                                    f"head -n 1 /boot/lua/local.lua && grep -E '^(providers|keyfiles)=' /etc/backshot1/geli-unlock && "
                                    f"m=$(mount -p | awk '$1 == \"{LANE_DEV}\" {{ print $2 }}'); [ -n \"$m\" ] || {{ m=/mnt/bs1-backup; mount -t ufs {LANE_DEV} $m; }}; "
                                    f"head -n 1 $m/backshot1/keys/loader-mark", 60)
        check(rc == 0 and "luks: F:" in out and "BS1-LOADER-MARK BS1BSD " in facts and "keyfiles='/boot/encryption.key'" in facts,
              f"{layout}: adopt's family F: local.lua, the record and the drive's loader-mark ({' | '.join(facts.split(chr(10))[1:5])[:200]})")
        with open(self.pw, "rb") as f:
            pw = f.read()
        rc, hits = self.on("root", "cat >/tmp/bko-pw; grep -rlaF -f /tmp/bko-pw /etc/ /boot/ /root/ 2>/dev/null; rm -f /tmp/bko-pw", 120, input=pw)
        check(not hits.strip(), f"{layout}: the passphrase is in no file of the installed /etc, /boot or /root: {hits.strip()[:200] or 'none'}")
        rc, out2 = self.drv("adopt", timeout=2400)
        check(rc == 0 and "luks: wrote" not in out2 and "luks: F:" in out2, f"{layout}: adopt again changes nothing (family F)")
        return self.unlock_boot(layout, False) and self.unlock_boot(layout, True)

    def refused(self, what, *args):
        rc, out = self.drv(*args, timeout=900, quiet=True)
        return check(rc != 0 and names_standin(out, NEVER, self.never_uuid),
                     f"{what}: refused (exit {rc}), naming the stand-in's ident, XFS and GUID")

    # ---- the pieces of a layout
    def bootstrap_from_stick(self, layout):
        """On the stick (to-stick'ed from the last layout's system): install
        LAYOUT over it, then boot it by the bootstrap's BootNext."""
        bs = bootstrap_for(layout, self.a.stock_esp, self.a.release, self.host)
        label = bs["label"]
        before = self.nv("backotter")
        old = os_entries(before) if before else []
        rc, _ = self.drv("list")
        check(rc == 0, f"{layout}: the stick mounts the lane drive (list)")
        t0 = time.monotonic()
        rc, out = self.on("backotter", bs["cmd"], 300)
        with open(os.path.join(self.w, f"bootstrap-{layout}.start"), "w") as f:
            f.write(out)
        if not check(rc == 0, f"{layout}: {bs['name']} started, detached"):
            return False
        st, misses = "", 0
        while not st and time.monotonic() - t0 < bs["limit"]:
            time.sleep(15)
            rc, out = self.on("backotter", f"mdo cat {bs['run']}.exit 2>/dev/null; true", 30)
            if rc == 0:
                st, misses = out.strip(), 0
            else:
                misses += 1
                if misses >= 20:
                    break
        _, log = self.on("backotter", f"mdo cat {bs['run']}.out", 60)
        log = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", log.replace("\r", ""))
        with open(os.path.join(self.w, f"bootstrap-{layout}.log"), "w") as f:
            f.write(log)
        if layout.startswith("ghostbsd-"):
            _, pclog = self.on("backotter", "mdo cat /var/run/backotter/ghostbsd-pc-sysinstall.log", 60)
            with open(os.path.join(self.w, f"pc-sysinstall-{layout}.log"), "w") as f:
                f.write(pclog)
        print(f"  {bs['name']}: exit {st or 'none'} after {int(time.monotonic() - t0)} s (bootstrap-{layout}.log)", flush=True)
        if not check(st == "0" and re.search(rf"^{bs['ok']}$", log, re.M) is not None,
                     f"{layout}: the install ran to the end (exit 0, {bs['ok']})"):
            return False
        m = re.search(rf"^NVRAM: Boot([0-9A-F]{{4}}) {label}, BootNext$", log, re.M)
        entry = m.group(1) if m else None
        deleted = deleted_entries(log)
        check(bool(old) and sorted(deleted) == old,
              f"{layout}: the bootstrap deleted the last install's entry, in real NVRAM: had {old or 'none'}, deleted {deleted or 'none'}")
        after = self.nv("backotter")
        check(after is not None and entry is not None and os_entries(after) == [entry] and labelled(after, label) == [entry]
              and after["next"] == entry,
              f"{layout}: one {label} entry now (no other install's), Boot{entry}, BootNext: {os_entries(after) if after else '?'}, "
              f"BootNext {after['next'] if after else '?'}")
        at = self.offset()
        self.drv("reboot")
        time.sleep(20)
        if not check(self.wait_user("root", 900), f"{layout}: the new install boots by its BootNext and answers root's SSH"):
            return False
        nv = self.nv("root")
        check(nv is not None and nv["current"] == entry and nv["next"] is None,
              f"{layout}: BootCurrent the bootstrap's Boot{entry}, no BootNext left: {nv['current'] if nv else '?'}, {nv['next'] if nv else '?'}")
        want = 1 if layout.endswith("-geli") else 0
        n = self.prompts_since(at)
        check(n == want, f"{layout}: {n} GELI prompt(s) at the new install's boot (want {want})")
        self.ghostbsd_facts(layout)
        return True

    def ghostbsd_facts(self, layout):
        """GhostBSD's install as its first boot shows it, and how long an
        SSH login takes (R5: mDNS lookups behind ipfw)."""
        if not layout.startswith("ghostbsd-"):
            return
        rc, facts = self.on("root", GHOST_FACTS, 120)
        with open(os.path.join(self.w, f"{layout}-facts.txt"), "w") as f:
            f.write(facts)
        for ok, what in ghostbsd_checks(facts, self.a.stock_esp):
            check(rc == 0 and ok, f"{layout}: {what}")
        t0 = time.monotonic()
        self.on("root", "true", 60)
        print(f"  ({layout}: an SSH login took {time.monotonic() - t0:.1f} s)", flush=True)

    def tool_root(self, first):
        """WORK_DIR/stage-tools for stage (bko-holt, rustic-bko), and the
        stick's tool root on the lane drive by `backshot1 tools` (D5,
        bs1-tools): built on the installed system, or sent from --tool-root,
        the first time; after that the drive's is current."""
        st = os.path.join(self.w, "stage-tools")
        shutil.rmtree(os.path.join(st, "freebsd"), ignore_errors=True)   # an F7 run's ad hoc root
        os.makedirs(st, exist_ok=True)
        for b in ("bko-holt", "rustic-bko"):
            shutil.copy2(os.path.join(self.w, "tools", b), os.path.join(st, b))
        args = ("tools", "--from", os.path.abspath(self.a.tool_root)) if first and self.a.tool_root else ("tools",)
        t0 = time.monotonic()
        rc, out = self.drv(*args, timeout=2400)
        mb = re.findall(r"^TOOLS_MB=([0-9]+)$", out, re.M)
        built = re.search(r"^bs1-tools: building the tool root", out, re.M) is not None
        kept = re.findall(r"^bs1-tools: ([0-9]+ MB kept of [0-9]+ MB.*)$", out, re.M)
        if not check(rc == 0 and bool(mb), f"backshot1 {' '.join(args[:2])}: the tool root, {mb[-1] if mb else '?'} MB, "
                                           f"{'built' if built else 'current'}, {int(time.monotonic() - t0)} s"
                                           + (f" ({kept[-1][:160]})" if kept else "")):
            return False
        if not first:
            check(not built, "the drive's tool root, built for an earlier layout, is current (not built again)")
        keep = os.path.join(self.w, "tool-root")
        if built and not os.path.exists(keep):
            # A copy, for a later run's --tool-root.
            rc, data = self.on("root", f"tar -cf - -C {B}/freebsd/tools .", 600, binary=True)
            if rc == 0:
                os.makedirs(keep)
                subprocess.run(["tar", "-xf", "-", "-C", keep], input=data, capture_output=True)
        return True

    def source(self, layout, first):
        """adopt, the tool root, stage, preflight, the stand-in's refusals,
        phase1.  The run's name, or None."""
        if layout.startswith(MIDNIGHT):
            rc, out = self.on("root", "midnightbsd-version -ku; ls /etc/ssh/ssh_host_*_key; sysctl -n kern.disks", 60)
            ok, why = midnight_facts(out)
            if not check(rc == 0 and ok, f"{layout}: MidnightBSD {MIDNIGHT_VERSION}, the fixed host key the only one, the disk nvd0 ({why})"):
                return None
        elif not layout.startswith("ghostbsd-"):
            rc, out = self.on("root", "freebsd-version -u; ls /etc/ssh/ssh_host_*_key", 60)
            ok, why = release_facts(out, self.a.release)
            if not check(rc == 0 and ok, f"{layout}: FreeBSD {self.a.release}, the fixed host key the only one ({why})"):
                return None
        rc, out = self.drv("adopt", timeout=2400)
        if not check(rc == 0, f"{layout}: adopt"):
            return None
        if layout == "zfs-bootpool-geli" and not self.family_f(layout, out):
            return None
        if not self.tool_root(first):
            return None
        rc, out = self.drv("stage", os.path.join(self.w, "stage-tools"), timeout=1200)
        if not check(rc == 0 and "bko-holt" in out and "is current" in out,
                     f"{layout}: stage, and its bs1-tools ensure finds the tool root current"):
            return None
        rc, out = self.drv("preflight", timeout=1800)
        unlock = re.findall(r"^UNLOCK=(\S+)", out, re.M)
        want = {"zfs-geli": "attended", "zfs-bootpool-geli": "drive"}.get(layout, "none")
        if not check(rc == 0 and unlock[-1:] == [want], f"{layout}: preflight passes, UNLOCK={unlock[-1] if unlock else '?'} (want {want})"):
            return None

        # The stand-in, plugged in: every step refuses, and nothing changes.
        nv0 = self.nv("root")
        _, runs0 = self.on("root", f"ls {B}/runs", 60)
        if self.standin("root", True):
            for what, args in (("adopt", ("adopt",)), ("stage", ("stage", os.path.join(self.w, "stage-tools"))), ("tools", ("tools",)),
                               ("preflight", ("preflight",)), ("phase1", ("phase1",)), ("unlock", ("unlock",)),
                               ("list", ("list",)), ("to-stick", ("to-stick",)),
                               ("cycle", ("cycle", "freebsd", "1", "--erase-serial", SERIAL))):
                self.refused(f"{layout}: {what}", *args)
            time.sleep(5)
            check(self.wait_user("root", 60), f"{layout}: the installed system is still up (to-stick didn't reboot it)")
            self.standin("root", False)
        nv1 = self.nv("root")
        _, runs1 = self.on("root", f"ls {B}/runs", 60)
        check(nv0 is not None and nv0 == nv1, f"{layout}: the NVRAM is as it was after the refusals (no BootNext, no new entry)")
        check(runs0 == runs1, f"{layout}: no new run on the lane drive after the refusals")

        rc, out = self.drv("phase1", timeout=3600)
        m = re.findall(r"^RUN=(\S+)$", out, re.M)
        if not check(rc == 0 and bool(m), f"{layout}: phase1, {m[-1] if m else 'no RUN='}"):
            return None
        if layout.startswith(MIDNIGHT):
            check(m[-1].startswith(f"midnightbsd-{MIDNIGHT_VERSION}-"), f"{layout}: the run is named for MidnightBSD {MIDNIGHT_VERSION} ({m[-1]})")
        elif not layout.startswith("ghostbsd-"):
            check(m[-1].startswith(f"freebsd-{self.a.release}-"), f"{layout}: the run is named for FreeBSD {self.a.release} ({m[-1]})")
        return m[-1]

    def fingerprint(self):
        rc, out = self.on("backotter", FINGERPRINT % {"su": "mdo ", "id": SERIAL}, 600)
        return out.strip() if rc == 0 else f"? ({rc})"

    def churn_of(self, layout, run):
        """Each verified restore of RUN not sorted yet: its manifest against
        the baseline's, sorted by the churn list (WORK_DIR/manifests/)."""
        r = f"{B}/runs/{run}"
        _, out = self.on("root", f"for a in {r}/restores/*[0-9]; do [ -s $a/manifest-after.tsv ] && basename $a; done; true", 60)
        attempts = [x for x in out.split() if re.fullmatch(r"[0-9]{8}-[0-9]{6}", x) and (run, x) not in self.churned]
        if not attempts:
            print(f"  (no new verified restore of {run} to sort)", flush=True)
            return
        d = os.path.join(self.w, "manifests", run)
        os.makedirs(d, exist_ok=True)
        before = os.path.join(d, "baseline.tsv")
        if not os.path.exists(before):
            rc, data = self.on("root", f"cat {r}/baseline/manifest.tsv", 300, binary=True)
            if rc:
                print(f"  (can't read {run}'s baseline manifest)", flush=True)
                return
            with open(before, "wb") as f:
                f.write(data)
        o, _ = self.mf.read(before)
        for x in attempts:
            rc, data = self.on("root", f"cat {r}/restores/{x}/manifest-after.tsv", 300, binary=True)
            if rc:
                continue
            after = os.path.join(d, f"{x}.tsv")
            with open(after, "wb") as f:
                f.write(data)
            n, _ = self.mf.read(after)
            got = churn(self.mf, o, n)
            self.churned.add((run, x))
            for k, ps in got.items():
                self.churn_seen.setdefault(k, []).append((f"{layout}-{x}", ps))
            print(f"  churn ({layout}, restore {x}): " + ", ".join(f"{k} {len(v)}" for k, v in sorted(got.items())), flush=True)

    def step_round(self, layout, run, i, detailed):
        """One round step by step: to-stick, (the checks), plan, phase2,
        reboot, wait-host, verify.  The restored system's NVRAM, or None."""
        geli = layout == "zfs-geli"
        nv0 = self.nv("root")
        if not check(nv0 is not None, f"{layout} round {i}: efibootmgr -v on the installed system"):
            return None
        at = self.offset()
        rc, out = self.drv("to-stick", timeout=900)
        if not check(rc == 0 and "RESCUE=127.0.0.1" in out, f"{layout} round {i}: to-stick, the stick found"):
            return None
        nv = self.nv("backotter")
        rescue = labelled(nv, RESCUE_LABEL) if nv else []
        check(nv is not None and len(rescue) == 1 and nv["current"] == rescue[0] and nv["next"] is None
              and rescue[0] not in nv["order"] and nv["order"] == nv0["order"],
              f"{layout} round {i}: BootNext honoured once: BootCurrent {nv['current'] if nv else '?'} ({RESCUE_LABEL} {rescue}), "
              f"BootNext {nv['next'] if nv else '?'}, BootOrder as before ({','.join(nv['order']) if nv else '?'})")
        n = self.prompts_since(at)
        check(n == (1 if geli else 0), f"{layout} round {i}: {n} GELI prompt(s) at the stick's boot (want {1 if geli else 0})")
        at = self.offset()
        if detailed:
            fp0 = self.fingerprint()
            if self.standin("backotter", True):
                for what in ("plan", "phase2"):
                    self.refused(f"{layout} round {i}: {what} on the stick", what, run)
                self.refused(f"{layout} round {i}: list on the stick", "list")
                self.standin("backotter", False)
            rc, out = self.drv("list")
            check(rc == 0 and run in out, f"{layout} round {i}: list on the stick shows {run}")
            rc, out = self.on("backotter", f"mdo sh -c '{TOOLS}; $t/bin/python3 -B -c \"import json, ctypes, subprocess, sys; print(sys.prefix)\"'", 120)
            check(rc == 0 and f"{B}/freebsd/tools/usr/local" in out,
                  f"{layout} round {i}: the relocated python3 finds its standard library ({out.strip()[-80:]})")
            # A tool root cut short: every step on the stick stops, naming
            # bs1-tools-check and `backshot1 tools`, and goes on once whole.
            j = f"{B}/freebsd/tools/usr/local/lib/python3.*/json/__init__.py"
            rc0, _ = self.on("backotter", f"mdo sh -c 'for f in {j}; do mv $f $f.aside; done'", 60)
            rc, out = self.drv("list")
            check(rc0 == 0 and rc != 0 and "bs1-tools-check" in out and "incomplete" in out and "backshot1 tools" in out,
                  f"{layout} round {i}: a tool root missing a file stops list on the stick, naming it")
            rc0, _ = self.on("backotter", f"mdo sh -c 'for f in {j}.aside; do mv $f ${{f%.aside}}; done'", 60)
            rc, out = self.drv("list")
            check(rc0 == 0 and rc == 0 and run in out, f"{layout} round {i}: list on the stick again, the file back")
            rc, out = self.on("backotter", f"mdo sh -c '{TOOLS}; exec $t/bin/bash {B}/bs1-restore --erase-serial WRONGSERIAL01 {run}'", 300)
            check(rc != 0 and "--erase-serial isn't this machine's internal disk" in out, f"{layout} round {i}: a wrong --erase-serial is refused")
            rc, out = self.drv("plan", run, timeout=1800)
            check(rc == 0, f"{layout} round {i}: plan")
            fp1 = self.fingerprint()
            check(fp0 == fp1 and not fp0.startswith("?"), f"{layout} round {i}: the refusals and plan changed nothing on the NVMe (its ends and table)")
        else:
            rc, out = self.drv("plan", run, timeout=1800)
            check(rc == 0, f"{layout} round {i}: plan")
        rc, out = self.drv("phase2", run, timeout=4 * 3600)
        if not check(rc == 0 and "RESULT: PASS" in out, f"{layout} round {i}: phase2"):
            return None
        self.drv("reboot")
        rc, out = self.drv("wait-host", timeout=900)
        if not check(rc == 0, f"{layout} round {i}: wait-host: the restored system answers"):
            return None
        nv = self.nv("root")
        ours = labelled(nv, os_label(layout)) if nv else []
        check(nv is not None and nv["current"] in ours and nv["next"] is None and nv["order"] == nv0["order"]
              and nv["current"] == nv0["current"],
              f"{layout} round {i}: the restored ESP's entry booted (Boot{nv['current'] if nv else '?'}, as the source's "
              f"Boot{nv0['current']}), no BootNext left, BootOrder as before")
        n = self.prompts_since(at)
        check(n == (1 if geli else 0), f"{layout} round {i}: {n} GELI prompt(s) at the restored system's boot (want {1 if geli else 0})")
        if detailed and self.standin("root", True):
            self.refused(f"{layout} round {i}: verify", "verify", run)
            self.standin("root", False)
        rc, out = self.drv("verify", run, timeout=1800)
        if not check(rc == 0 and "RESULT: PASS" in out, f"{layout} round {i}: verify"):
            return None
        self.churn_of(layout, run)
        return nv

    def layout(self, layout, first):
        print(f"== {layout}", flush=True)
        geli = layout == "zfs-geli"
        if first:
            at = 0
            if not check(self.wait_user("root", 900), f"{layout}: the install boots by BootOrder (no bootindex) and answers root's SSH"):
                return False
            nv = self.nv("root")
            check(nv is not None and nv["order"][:1] == labelled(nv, os_label(layout))[:1] and nv["current"] == nv["order"][0],
                  f"{layout}: BootCurrent Boot{nv['current'] if nv else '?'}, BootOrder's first, {os_label(layout)}'s")
            want = 1 if layout.endswith("-geli") else 0
            n = self.prompts_since(at)
            check(n == want, f"{layout}: {n} GELI prompt(s) at its boot (want {want})")
            self.ghostbsd_facts(layout)
        else:
            rc, out = self.drv("to-stick", timeout=900)
            if not check(rc == 0 and "RESCUE=127.0.0.1" in out, f"{layout}: to-stick from the last layout's system, to install over it"):
                return False
            if not self.bootstrap_from_stick(layout):
                return False
        run = self.source(layout, first)
        if run is None:
            return False
        if self.a.rounds == 0:
            return True
        if geli:
            rc, out = self.drv("cycle", run, "1", "--erase-serial", SERIAL, timeout=300)
            check(rc != 0 and "is attended" in out, f"{layout}: cycle refuses an attended run, before anything changes")
        base = self.step_round(layout, run, 1, detailed=True)
        if base is None:
            return False
        count = len(base["entries"])
        print(f"  {count} boot entries after round 1: BootOrder {','.join(base['order'])}", flush=True)
        if self.a.rounds > 1 and not geli:
            at = self.offset()
            rc, out = self.drv("cycle", run, str(self.a.rounds - 1), "--erase-serial", SERIAL, timeout=(self.a.rounds - 1) * 4 * 3600)
            passed = re.findall(r"^=== round ([0-9]+) of [0-9]+: PASS", out, re.M)
            check(rc == 0 and len(passed) == self.a.rounds - 1, f"{layout}: cycle {run} {self.a.rounds - 1}: rounds 2-{self.a.rounds} PASS")
            got = cycle_entries(out)
            check(bool(got) and all(v == count for v in got.values()),
                  f"{layout}: cycle's count of boot entries each round: {got} (round 1: {count})")
            n = self.prompts_since(at)
            check(n == 0, f"{layout}: {n} GELI prompt(s) in the cycle (want 0)")
            nv = self.nv("root")
            check(nv is not None and nv["order"] == base["order"] and len(nv["entries"]) == count and nv["next"] is None
                  and nv["current"] == base["current"],
                  f"{layout}: after the cycle, BootOrder as after round 1, {len(nv['entries']) if nv else '?'} entries (round 1: {count}), "
                  f"Boot{nv['current'] if nv else '?'} booted")
            self.churn_of(layout, run)
        else:
            for i in range(2, self.a.rounds + 1):
                nv = self.step_round(layout, run, i, detailed=False)
                if nv is None:
                    return False
                check(nv["order"] == base["order"] and len(nv["entries"]) == count,
                      f"{layout} round {i}: BootOrder as after round 1, {len(nv['entries'])} entries (round 1: {count})")
        return True

    def main(self):
        a = self.a
        w = self.w
        os.makedirs(w, exist_ok=True)
        if not a.no_bootstrap:
            print(f"== freebsd-bootstrap-qemu.sh {a.layouts[0]}: the stick, the lane drive, the first install", flush=True)
            with open(os.path.join(w, "bootstrap-qemu.log"), "w") as f:
                # A GhostBSD layout later on: its media and sizes from the start.
                env = dict(os.environ, **({"WITH_GHOSTBSD": "1"} if self.ghost else {}), **({"WITH_MIDNIGHTBSD": "1"} if self.midnight else {}),
                           **({"GHOSTBSD_STOCK_ESP": "1"} if a.stock_esp else {}), FREEBSD_RELEASE=a.release)
                r = subprocess.run(["bash", BOOTSTRAP_QEMU, a.layouts[0], a.img, a.media, w, str(a.port)],
                                   stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT, env=env)
            with open(os.path.join(w, "bootstrap-qemu.log")) as f:
                lines = f.read().splitlines()
            print("\n".join(f"  | {ln}" for ln in lines if ln.startswith(("  FAIL", "FAILED", "PASS", "freebsd-bootstrap-qemu:"))), flush=True)
            if not check(r.returncode == 0, f"freebsd-bootstrap-qemu.sh {a.layouts[0]} PASS (bootstrap-qemu.log: "
                                            f"{sum(1 for ln in lines if ln.startswith('  ok'))} checks ok)"):
                return 1
        with open(os.path.join(w, "bs1.conf")) as f:
            conf = f.read()
        self.never_uuid = conf_value(conf, "NEVER_PARTUUIDS") or ""
        for p in ("bs1.conf", "keys/id_ed25519", "keys/known_hosts", "keys/disk-passphrase", "stick.qcow2", "lane.raw", "never.raw", "vars.fd", "tools/bko-holt", "bin/ssh"):
            if not os.path.exists(os.path.join(w, p)):
                sys.exit(f"bs1-qemu-bsd: no {w}/{p} (freebsd-bootstrap-qemu.sh's)")
        # find-rescue, as the Mac runs it: a ping sweep and the ARP cache; here
        # the stick is the forwarded port's.
        with open(os.path.join(w, "bin", "arp"), "w") as f:
            f.write(f"#!/bin/sh\necho '? (127.0.0.1) at {MAC} on lo0 ifscope [ethernet]'\n")
        with open(os.path.join(w, "bin", "ping"), "w") as f:
            f.write("#!/bin/sh\nexit 0\n")
        for b in ("arp", "ping"):
            os.chmod(os.path.join(w, "bin", b), 0o755)
        never0 = subprocess.run(["sha256sum", os.path.join(w, "never.raw")], capture_output=True, text=True).stdout.split()[0]
        open(os.path.join(w, "driver.log"), "a").close()
        if os.path.exists(self.log_path):
            os.remove(self.log_path)
        print("== the lane: the NVMe, the stick and the lane drive, booted by NVRAM alone", flush=True)
        self.start()
        try:
            for i, layout in enumerate(a.layouts):
                if not self.layout(layout, i == 0):
                    break
        finally:
            self.stop()
        never1 = subprocess.run(["sha256sum", os.path.join(w, "never.raw")], capture_output=True, text=True).stdout.split()[0]
        check(never0 == never1, "the stand-in's image is unchanged")
        total = self.prompts_since(0)
        print(f"  {total} GELI prompt(s) on the lane's console in all", flush=True)
        lines = churn_lines(self.churn_seen, self.mf)
        with open(os.path.join(w, "churn.txt"), "w") as f:
            f.write("".join(ln + "\n" for ln in lines))
        print("== the FreeBSD churn list, by what the verifies saw (churn.txt)", flush=True)
        for ln in lines:
            print(f"  {ln[:220]}", flush=True)
        check(not any(ps for _, ps in self.churn_seen.get("unexpected", [])), "no change outside the churn lists")
        if fails:
            print(f"FAILED: {len(fails)}: " + "; ".join(fails))
            return 1
        print("PASS")
        return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("img")
    ap.add_argument("media")
    ap.add_argument("work")
    ap.add_argument("--layouts", default="all", help="zfs, ufs, zfs-geli, zfs-bootpool-geli, ghostbsd-zfs, midnightbsd-zfs, midnightbsd-ufs, a comma list, or all (zfs,ufs,zfs-geli)")
    ap.add_argument("--rounds", type=int, default=3, help="restore rounds per layout; 0: the source's steps alone, through phase 1")
    ap.add_argument("--port", type=int, default=22890)
    ap.add_argument("--tool-root", help="a tool root built before (an earlier run's WORK_DIR/tool-root), sent by `backshot1 tools --from`, "
                    "which trims and checks it as it would pkg's, not built anew")
    ap.add_argument("--no-bootstrap", action="store_true", help="WORK_DIR holds freebsd-bootstrap-qemu.sh's output for the first layout")
    ap.add_argument("--release", default=DEFAULT_RELEASE, choices=RELEASES,
                    help="the FreeBSD release the FreeBSD layouts install (freebsd-bootstrap.sh --release; 15.2 the default)")
    ap.add_argument("--stock-esp", action="store_true", help="GhostBSD's layouts with a stock install's ESP: no fstab line, not mounted "
                    "(ghostbsd-bootstrap.sh --stock-esp; bko-holt keeps it as an image)")
    a = ap.parse_args()
    a.layouts = list(ALL) if a.layouts == "all" else a.layouts.split(",")
    for lay in a.layouts:
        if lay not in LAYOUTS:
            sys.exit(f"bs1-qemu-bsd: no layout \"{lay}\" ({', '.join(LAYOUTS)})")
    if a.rounds < 0:
        sys.exit("bs1-qemu-bsd: --rounds is 0 or more")
    if a.stock_esp and not any(x.startswith("ghostbsd-") for x in a.layouts):
        sys.exit("bs1-qemu-bsd: --stock-esp is for GhostBSD's layouts (ghostbsd-zfs)")
    if a.layouts[0].startswith("ghostbsd-") and not a.tool_root:
        sys.exit("bs1-qemu-bsd: GhostBSD has no FreeBSD-ports repository to build the stick's tool root from: "
                 "put a FreeBSD layout first (zfs,ghostbsd-zfs), or give --tool-root (an earlier run's WORK_DIR/tool-root)")
    if a.layouts[0].startswith(MIDNIGHT) and not a.tool_root:
        sys.exit("bs1-qemu-bsd: MidnightBSD can't build the stick's tool root: "
                 "put a FreeBSD layout first (zfs,midnightbsd-zfs), or give --tool-root (an earlier run's WORK_DIR/tool-root)")
    a.img, a.media = os.path.abspath(a.img), os.path.abspath(a.media)
    return Rehearsal(a).main()


if __name__ == "__main__":
    sys.exit(main())
