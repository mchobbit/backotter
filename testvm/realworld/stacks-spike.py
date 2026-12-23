#!/usr/bin/env python3
"""Step S1 of docs/design/stick-stacks.md: run a script on the Linux stick, booted in QEMU
with a test guest's disks as its internal disks, and prove the disks unchanged (sha256).

Usage (on a KVM test host, as m, under a reservation; see "Where to run it"):
  stacks-spike.py --guest G --script FILE [--drop-disk N] [--keep] [--save-on-fail|--no-save]
                  [--img IMG] [--holt BKO_HOLT] [--guest-dir DIR] [--work DIR] [--logs DIR]
                  [--script-timeout S] [--tag TAG] [--bus nvme|virtio] [--bios]
  stacks-spike.py --guest G --plan        the disks, their data and the --reserve to ask for

What it does, in order:
  1. The guest's disks, from ~/backotter-work/vms/G (or --guest-dir): the one *.qcow2 the
     builder made first, then vm-run-options' --disk ones, in that order (disk 0, 1, ...).
     Each is copied whole into WORK as a sparse raw file (qemu-img convert, which reads
     the qcow2's backing chain too): never the guest's own images.  The copy is what the
     stick's QEMU sees, so the sha256 of the raw file is the hash of the full
     guest-visible content of that disk.
  2. sha256 of every copy (in parallel).
  3. The newest Linux stick image (~/backotter-work/images/linux/test/
     backotter-live-linux-*-amd64.img, make-img.sh --test: its serial entry boots by
     itself; or --img), copied to WORK with an SSH key of the run's own
     (stick/add-ssh-key.sh), booted under OVMF on USB (boot index 1), the copies attached
     as NVMe disks with serials BKOS1D<N> (N: the disk's number).  --drop-disk N
     leaves disk N out of the VM (a degraded array or pool); it is still hashed.
     --bus virtio attaches them as virtio-blk instead (same serials, in the order
     vm-run gives the guest's own disks: vda, vdb, ...), so that the stick sees the
     names the guest itself sees when booted with vm-run --disk-serials BKOS1D0,...
     (stick-stacks S3: stacks-running.sh).  --bios boots the stick under SeaBIOS
     (q35, no OVMF), as a BIOS guest's own machine would be booted.
  4. Over SSH (backotter@, sudo): this checkout's bko-stick-lib, stacks-spike/lib.sh and
     FILE into /run/spike; the guest's passphrase files into /run/spike-keys (see
     "Passphrases"); --holt's bko-holt in /usr/local/bin.  What the stick opened by
     itself at boot goes to LOGS/boot-state.txt.
  5. FILE as root: SPIKE_LIB=/run/spike/lib.sh SPIKE_KEYS=/run/spike-keys
     SPIKE_GUEST=G SPIKE_DROPPED=N (or "") bash /run/spike/script.  Its output (stdout
     and stderr) goes to LOGS/script.out, its exit status into the result.  What is
     still open after it: LOGS/after-state.txt (a script should close what it opened).
     The JSON files the script left in /run/bko-spike (source.sh: open.json,
     layout.json, close.json) are copied to LOGS/files/.
  6. systemctl poweroff, and QEMU's exit waited for (killed after 180 s: then
     "clean_poweroff": false).
  7. sha256 of every copy again.
  8. One JSON line on stdout (everything else goes to stderr):
       {"guest", "host", "image", "disks": [{"n", "name", "attached", "before", "after",
        "same"}], "all_same", "script_rc", "booted", "clean_poweroff", "log", "work"}
     "log" is LOGS (script.out, boot-state.txt, after-state.txt, console-spike.log,
     ssh-spike.log, result.json).  Exit 0 when every disk is the same and the script
     exited 0; 1 otherwise; 2 on bad usage.

Scripts (testvm/realworld/stacks-spike/): lib.sh, sourced by a script ('. "$SPIKE_LIB"'),
sets bko-stick-lib up as bko-stick-backup does and closes what the script opened at its
exit (SPIKE_CLOSE); noop.sh looks (lsblk, blkid); dump-plain.sh runs a plain guest
through bko-stick-backup's own steps to `bko-holt dump --only-disk` in a chroot of the
read-only root; write-control.sh, the negative control, writes 1 MiB to disk 0 (run it
with --no-save: the result must say "same": false).

Afterwards: the copies are deleted when every disk hashed the same (--keep keeps WORK).
When a disk changed or the stick never answered, WORK (the copies and the stick) moves
to /bkoscratch/stickstacks/<run> (testvm/janitor-rules.tsv has it), unless --no-save.
A script that only exited non-zero keeps nothing but its logs: the copies are the
guest's, made again in a minute.

Passphrases: the guest's own files in its vms/ directory, as its builder wrote them
(compare.py and vm-lib.sh read the same ones): console-passphrase (a LUKS root asked on
the console: ubuntu26-luks, debian13-stack), zfs-passphrase (ubuntu26-zfsmirror's
keystore, void-zbm-enc's pool), luks-passphrase, luks-keyfile (make-bootstrap.sh's LUKS
guests: alpine324-luks; the exact bytes, used with --key-file).  Each one there is
copied into the stick's /run/spike-keys/NAME (mode 600, a tmpfs: RAM), the *-passphrase
ones without the final newline, through ssh's stdin: never on a command line, never in
a log, never printed.  A script reads them by file (cryptsetup --key-file, zfs
load-key -L file://...), and must not echo them.

Where to run it: a host with the guest, room in its RAM disk and memory, from a copy of
this checkout (never sync-hosts.sh; rsync to ~/backotter-work/stickstacks-wt):
  G=ubuntu26-raid; ssh m@HOST "python3 ~/backotter-work/stickstacks-wt/testvm/realworld/stacks-spike.py --guest $G --plan"
  H=$(testvm/pick-host --reserve D M --guest $G)       # D M from --plan
  rsync -a --delete --exclude .git testvm stick $H:backotter-work/stickstacks-wt/
  ssh $H "cd ~/backotter-work && WEAR_TAG=stickstacks:s1:$G ./cmp-run.sh --reserve D M \\
     python3 stickstacks-wt/testvm/realworld/stacks-spike.py --guest $G \\
     --script stickstacks-wt/testvm/realworld/stacks-spike/noop.sh"
D is the copies' data plus the stick (1.2 GiB) and a margin; M is the VM's 6 GiB and
QEMU's own (--plan works them out).  WORK defaults to /mnt/bko-ram/stickstacks-<run>.

Every QEMU, ssh and scp this starts is its own child; nothing else on the host is
signalled.  Ctrl-C or TERM kills its own QEMU and cleans up as a failed run.
"""

from __future__ import annotations

import argparse
import base64
import concurrent.futures
import glob
import importlib.util
import json
import math
import os
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
SPIKE_DIR = os.path.join(HERE, "stacks-spike")
STICK_LIB = os.path.join(REPO, "stick", "layer", "usr", "local", "bin", "bko-stick-lib")
HOME = os.path.expanduser("~")
VMS = os.path.join(HOME, "backotter-work", "vms")
IMAGES = os.path.join(HOME, "backotter-work", "images", "linux", "test")
LOGS = os.path.join(HOME, "backotter-work", "stickstacks")
SAVE = "/bkoscratch/stickstacks"
# The passphrase files a guest's builder may leave (compare.py's order).
KEY_FILES = ("console-passphrase", "zfs-passphrase", "luks-passphrase", "luks-keyfile")
STICK_GIB = 1.3     # the test image's copy (1.2 GiB, sparse)
VM_MEM_GIB = 6      # stick-backup-qemu.py's VM: -m 6144
STATE = r"""
echo '# lsblk'; lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,MOUNTPOINTS
echo '# /proc/mdstat'; cat /proc/mdstat 2>&1
echo '# dmsetup'; dmsetup ls 2>&1
echo '# lvs'; lvs --devicesfile "" -o vg_name,lv_name,lv_attr 2>&1
echo '# zpool'; zpool list -v 2>&1
echo '# mounts off the stick'; findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS | grep -E '^/mnt/|/dev/(nvme|md|dm-|mapper|zd)' || true
"""


def log(msg: str) -> None:
    print(time.strftime("%H:%M:%S ") + msg, file=sys.stderr, flush=True)


def load_sbq():
    """stick-backup-qemu.py's VM (boot, serial log, ssh, poweroff), its log on stderr."""
    spec = importlib.util.spec_from_file_location("stick_backup_qemu", os.path.join(HERE, "stick-backup-qemu.py"))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    m.log = log
    return m


def guest_disks(gdir: str, guest: str) -> list[str]:
    """The guest's disks in order: its first disk (the one *.qcow2 vm-run-options doesn't
    name with --disk), then the --disk ones as listed."""
    extra: list[str] = []
    opts = os.path.join(gdir, "vm-run-options")
    if os.path.exists(opts):
        words = shlex.split(open(opts).read())
        extra = [os.path.join(gdir, words[i + 1]) for i, w in enumerate(words) if w == "--disk" and i + 1 < len(words)]
    names = {os.path.basename(e) for e in extra}
    first = [p for p in sorted(glob.glob(os.path.join(gdir, "*.qcow2")))
             if os.path.basename(p) not in names and "overlay" not in os.path.basename(p)]
    if len(first) != 1:
        own = [p for p in first if os.path.basename(p) == f"{guest}.qcow2"]
        if len(own) != 1:
            raise SystemExit(f"stacks-spike: want one first disk in {gdir}, found {[os.path.basename(p) for p in first]}")
        first = own
    for e in extra:
        if not os.path.exists(e):
            raise SystemExit(f"stacks-spike: vm-run-options names {e}, which isn't there")
    return first + extra


def data_bytes(path: str) -> tuple[int, int]:
    """(virtual size, bytes of data through the backing chain)."""
    info = json.loads(subprocess.run(["qemu-img", "info", "--output=json", path], capture_output=True,
                                     text=True, check=True).stdout)
    m = json.loads(subprocess.run(["qemu-img", "map", "--output=json", path], capture_output=True,
                                  text=True, check=True).stdout)
    return info["virtual-size"], sum(e["length"] for e in m if e.get("data"))


def reserve(data: int) -> tuple[int, int]:
    """cmp-run.sh --reserve D M for copies holding DATA bytes."""
    return math.ceil(data / 2**30 * 1.05 + STICK_GIB + 0.7), VM_MEM_GIB + 1


def newest_image() -> str:
    imgs = [p for p in glob.glob(os.path.join(IMAGES, "backotter-live-linux-*-amd64.img"))]
    if not imgs:
        raise SystemExit(f"stacks-spike: no Linux test image in {IMAGES}; give --img")
    return max(imgs, key=os.path.getmtime)


def sha256(path: str) -> str:
    return subprocess.run(["sha256sum", path], capture_output=True, text=True, check=True).stdout.split()[0]


def hash_all(paths: list[str]) -> list[str]:
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
        return list(ex.map(sha256, paths))


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def ssh_put(vm, key: str, data: bytes, dest: str) -> None:
    """DATA into the stick's DEST (mode 600) through ssh's stdin: never on a command line."""
    r = subprocess.run(["timeout", "30", "ssh", *SSH_OPTS, "-i", key, "-p", str(vm.port), "backotter@127.0.0.1",
                        f"sudo sh -c 'umask 077; mkdir -p {os.path.dirname(dest)}; cat >{dest}'"],
                       input=data, capture_output=True)
    if r.returncode != 0:
        raise RuntimeError(f"can't put {dest} on the stick: exit {r.returncode}")


SSH_OPTS: list[str] = []


def fetch_files(vm, dest: str) -> None:
    """The *.json the script left in the stick's /run/bko-spike, into DEST (a tar through
    ssh's stdout: they are root's)."""
    r = vm.ssh("sudo sh -c 'cd /run/bko-spike 2>/dev/null && ls *.json >/dev/null 2>&1 && tar -cf - *.json | base64 -w0'", 120)
    if r.returncode != 0 or not r.stdout.strip():
        return
    os.makedirs(dest, exist_ok=True)
    subprocess.run(["tar", "-xf", "-", "-C", dest], input=base64.b64decode(r.stdout.strip()), check=False)


class Interrupted(Exception):
    pass


def on_signal(signum, frame):
    raise Interrupted(f"signal {signum}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--guest", required=True)
    ap.add_argument("--script")
    ap.add_argument("--drop-disk", type=int, action="append", default=[],
                    help="leave disk N (0: the first) out of the VM; repeatable")
    ap.add_argument("--keep", action="store_true", help="keep WORK (the copies, the stick) whatever happens")
    ap.add_argument("--no-save", action="store_true", help="on a changed disk, delete WORK instead of moving it to /bkoscratch")
    ap.add_argument("--plan", action="store_true", help="print the disks and the --reserve to ask for, and stop")
    ap.add_argument("--img")
    ap.add_argument("--holt", help="a bko-holt for the stick's /usr/local/bin, in place of the image's")
    ap.add_argument("--guest-dir")
    ap.add_argument("--work")
    ap.add_argument("--logs")
    ap.add_argument("--tag", default="", help="added to the run's name")
    ap.add_argument("--script-timeout", type=int, default=1800)
    ap.add_argument("--bus", choices=("nvme", "virtio"), default="nvme",
                    help="how the guest's disks are attached (virtio: the names vm-run gives the guest)")
    ap.add_argument("--bios", action="store_true", help="boot the stick under SeaBIOS, not OVMF")
    a = ap.parse_args()
    gdir = os.path.abspath(a.guest_dir or os.path.join(VMS, a.guest))
    if not os.path.isdir(gdir):
        ap.error(f"no guest directory {gdir}")
    disks = guest_disks(gdir, a.guest)
    for n in a.drop_disk:
        if not 0 <= n < len(disks):
            ap.error(f"--drop-disk {n}: the guest has disks 0-{len(disks) - 1}")
    sizes = [data_bytes(d) for d in disks]
    D, M = reserve(sum(s[1] for s in sizes))
    if a.plan:
        print(json.dumps({"guest": a.guest, "disks": [
            {"n": i, "name": os.path.basename(d), "virtual_gib": round(v / 2**30, 1), "data_gib": round(b / 2**30, 2)}
            for i, (d, (v, b)) in enumerate(zip(disks, sizes))],
            "keys": [k for k in KEY_FILES if os.path.exists(os.path.join(gdir, k))],
            "reserve": [D, M]}))
        return 0
    if not a.script:
        ap.error("--script FILE is needed (or --plan)")
    script = os.path.abspath(a.script)
    if not os.path.isfile(script):
        ap.error(f"no script {script}")
    img = os.path.abspath(a.img or newest_image())
    holt = os.path.abspath(a.holt) if a.holt else None

    run = f"{a.guest}{'-' + a.tag if a.tag else ''}-{time.strftime('%Y%m%d-%H%M%S')}-{os.getpid()}"
    work = os.path.abspath(a.work or f"/mnt/bko-ram/stickstacks-{run}")
    logs = os.path.abspath(a.logs or os.path.join(LOGS, run))
    if os.path.exists(work) and os.listdir(work):
        ap.error(f"{work} isn't empty")
    os.makedirs(work, exist_ok=True)
    os.makedirs(logs, exist_ok=True)
    log(f"run {run}: {len(disks)} disks, image {os.path.basename(img)}, work {work}, logs {logs}")

    sbq = load_sbq()
    global SSH_OPTS
    SSH_OPTS = sbq.SSH_OPTS
    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGHUP, on_signal)

    result = {"guest": a.guest, "host": socket.gethostname(), "image": os.path.basename(img),
              "script": os.path.basename(script), "dropped": a.drop_disk, "disks": [], "all_same": False,
              "script_rc": None, "booted": False, "clean_poweroff": False, "log": logs, "work": work}
    copies = [os.path.join(work, f"disk{i}.raw") for i in range(len(disks))]
    vm = None
    crashed = None
    before: list[str] = []
    try:
        # ---- 1-2. The copies and their hashes -------------------------------------------
        t = time.monotonic()
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as ex:
            list(ex.map(lambda p: subprocess.run(["qemu-img", "convert", "-O", "raw", p[0], p[1]], check=True,
                                                 capture_output=True), zip(disks, copies)))
        before = hash_all(copies)
        log(f"copied and hashed {len(copies)} disks in {time.monotonic() - t:.0f} s")

        # ---- 3. The stick -------------------------------------------------------------------
        key = os.path.join(work, "stick_key")
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
        stick = os.path.join(work, "stick.raw")
        subprocess.run(["cp", "--sparse=always", img, stick], check=True)
        subprocess.run([sbq.ADD_KEY, stick, key + ".pub"], check=True, capture_output=True)
        vars_fd = os.path.join(work, "vars.fd")
        shutil.copy(f"{sbq.OVMF}/{sbq.VARS}", vars_fd)
        devs = [["-drive", f"if=none,id=stick,format=raw,file={stick}",
                 "-device", "usb-storage,bus=usb.0,drive=stick,serial=BKOSTICK,bootindex=1"]]
        for i, c in enumerate(copies):
            if i not in a.drop_disk:
                dev = "virtio-blk-pci" if a.bus == "virtio" else "nvme"
                devs.append(["-drive", f"if=none,id=d{i},format=raw,file={c}",
                             "-device", f"{dev},drive=d{i},serial=BKOS1D{i}"])
        ns = argparse.Namespace(port=free_port(), work=logs, vars=vars_fd, key=key, holt=None)
        vm = sbq.VM(ns, "spike", devs, uefi=not a.bios)
        if not vm.wait_ssh(600):
            raise RuntimeError("the stick never answered over SSH (console-spike.log)")
        result["booted"] = True

        # ---- 4. Files and keys onto the stick --------------------------------------------------
        files = [(STICK_LIB, "bko-stick-lib"), (os.path.join(SPIKE_DIR, "lib.sh"), "lib.sh"), (script, "script")]
        for src, name in files:
            ssh_put(vm, key, open(src, "rb").read(), f"/run/spike/{name}")
        if holt:
            subprocess.run(["timeout", "120", "scp", *SSH_OPTS, "-i", key, "-P", str(vm.port), holt,
                            "backotter@127.0.0.1:/tmp/bko-holt"], check=True, capture_output=True)
            vm.root("install -m 755 /tmp/bko-holt /usr/local/bin/bko-holt && rm /tmp/bko-holt", check=True)
        for k in KEY_FILES:
            p = os.path.join(gdir, k)
            if os.path.exists(p):
                data = open(p, "rb").read()
                ssh_put(vm, key, data if k == "luks-keyfile" else data.rstrip(b"\n"), f"/run/spike-keys/{k}")
                log(f"key file {k} put in /run/spike-keys")
        with open(os.path.join(logs, "boot-state.txt"), "w") as f:
            r = vm.root(STATE, 120)
            f.write(r.stdout + r.stderr)

        # ---- 5. The script ------------------------------------------------------------------
        dropped = ",".join(map(str, a.drop_disk))
        t = time.monotonic()
        r = vm.root(f"SPIKE_LIB=/run/spike/lib.sh SPIKE_DIR=/run/spike SPIKE_KEYS=/run/spike-keys "
                    f"SPIKE_GUEST={shlex.quote(a.guest)} SPIKE_DROPPED={shlex.quote(dropped)} "
                    f"bash /run/spike/script 2>&1; echo spike-rc=$?", a.script_timeout + 30)
        out = r.stdout + r.stderr
        with open(os.path.join(logs, "script.out"), "w") as f:
            f.write(out)
        rc = [ln for ln in out.splitlines() if ln.startswith("spike-rc=")]
        result["script_rc"] = int(rc[-1].split("=")[1]) if rc else -1
        log(f"script exited {result['script_rc']} after {time.monotonic() - t:.0f} s")
        with open(os.path.join(logs, "after-state.txt"), "w") as f:
            r = vm.root(STATE, 120)
            f.write(r.stdout + r.stderr)
        fetch_files(vm, os.path.join(logs, "files"))
    except (Exception, Interrupted, KeyboardInterrupt) as e:
        crashed = f"{type(e).__name__}: {e}"
        log(f"FAILED: {crashed}")
    finally:
        # ---- 6. Power off ------------------------------------------------------------------
        if vm is not None:
            if crashed and crashed.startswith(("Interrupted", "KeyboardInterrupt")):
                vm.kill()
                vm.console.close()
            else:
                vm.stop(180)
            result["clean_poweroff"] = vm.proc.returncode == 0
    if crashed:
        result["error"] = crashed

    # ---- 7. The hashes again ------------------------------------------------------------------
    if len(before) == len(copies) and all(os.path.exists(c) for c in copies):
        after = hash_all(copies)
        for i, d in enumerate(disks):
            result["disks"].append({"n": i, "name": os.path.basename(d), "attached": i not in a.drop_disk,
                                    "before": before[i], "after": after[i], "same": before[i] == after[i]})
        result["all_same"] = all(x["same"] for x in result["disks"])
    ok = result["all_same"] and result["script_rc"] == 0 and not crashed

    # ---- Cleanup ----------------------------------------------------------------------------
    changed = result["disks"] and not result["all_same"]
    if a.keep:
        log(f"--keep: {work} kept")
    elif (changed or not result["booted"]) and not a.no_save and os.path.isdir("/bkoscratch") and before:
        dest = os.path.join(SAVE, os.path.basename(work))
        os.makedirs(dest, exist_ok=True)
        for f in os.listdir(work):
            subprocess.run(["cp", "--sparse=always", "-a", os.path.join(work, f), dest], check=False)
        shutil.rmtree(work, ignore_errors=True)
        result["work"] = dest
        log(f"state saved to {dest}")
    else:
        shutil.rmtree(work, ignore_errors=True)
        result["work"] = None
    with open(os.path.join(logs, "result.json"), "w") as f:
        json.dump(result, f, indent=1)
    print(json.dumps(result), flush=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
