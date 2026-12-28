"""og2-fault-guest's body (ottergrind2.md §4.4, §11, §12; OG2-7): S4a's dumps in the fault guest and
P7's md/LVM half, as og2-host's handler for the `faultguest` class (targets dump.failing-disk,
dump.damaged-stack, prop.P7-mdlvm; replay.vm-fg replays committed cases in RMvm's sub-budget).

One job, one boot:
  pin       the vm-store object debian13-stack's cache image resolves to, recorded once a run on
            each host (OG2_HOST_ROOT/runs/RUN/faultguest-pin.json) and on every case; another
            object mid-run: HARNESS, a user item (no vm-update, no publish, §12)
  holt      S4a's plain bko-holt: a no-overlay copy of og2-wt's holt (OG2-OVERLAY lines and
            fuzz_api.rs gone; a plant copy keeps its OG2-PLANT) built offline into
            OG2_HOST_ROOT/warm/plain-HEAD7 (a plant's: inside its copy, deleted with it), its sha256 on each case
  scratch   SCRATCH_N sparse raw files in the job's RAM dir, given after `--` as virtio drives
            with snapshot=off, werror=report, rerror=report and a serial (og2sN)
  boot      console-boot.py (the LUKS passphrase from vms/debian13-stack/console-passphrase) over
            `vm-run --snapshot` with the guest's vm-run-options, TMPDIR the job's RAM dir, SSH on
            a port of 3600-3619 claimed by bs2lib's ports.claim (BS2_PORTS, BS2_PORT_DIR), QMP on a
            socket of the job's; KEEP/pids gains "PID qmp SOCK" so og2-host's stop quits it
  copy      bko-holt, the job's tools (by their absolute paths) and fsmeta.py by scp into
            /root/og2/, their sha256 checked there
  cases     drawn from the job's seed (faults.gen_case) until the wall less a margin; each: its
            layout or stack, the fault, the dumps (timeout 120 s), the oracle (dumporacle), then
            the cleanup script (only this job's dm devices, arrays and VGs) and its accounting;
            the fail-only case of the guest's own array runs last
  watch     every WATCH_S: du of the job's RAM dir plus QEMU's unlinked temp files, and the RAM
            disk's free bytes; past D (5 GiB) or under 1 GiB free: QMP quit, HARNESS
  end       the cleanup, QMP quit, the scratch files deleted, the port released;
            KEEP/faultguest.json says what ran, what was left (nothing, or HARNESS) and the peaks

Layer: the one place that boots, sshs, copies and samples (tests give a fake).  Exit: 0 ran
(findings or not), 3 HARNESS (why on stderr and in faultguest.json).
"""

import base64
import gzip
import hashlib
import json
import os
import shlex
import shutil
import subprocess
import sys
import threading
import time

from . import Og2Error, expand, file_sha256, host_root, read_json, utc_now, write_json
from . import dumporacle as DO
from . import faults as F
from . import local as LC

GUEST = "debian13-stack"
BOOT_S = 600
MARGIN_S = 300                  # the last case starts at least this long before the wall
CASE_TIMEOUT_S = 900
HEAD_BYTES = 1 << 20            # the device head kept for an in-process regression test
PIN_FILE = "faultguest-pin.json"


class Harness(Exception):
    """The rig failed (not bko-holt): the job ends HARNESS."""


# --- paths -----------------------------------------------------------------------------------------

def work_dir():
    return expand(os.environ.get("OG2_WORK") or "~/backotter-work")


def vms_dir():
    return expand(os.environ.get("OG2_VMS") or os.path.join(work_dir(), "vms"))


def guest_dir(guest=GUEST):
    return os.path.join(vms_dir(), guest)


def guest_options(gdir):
    """(vm-run options with each --disk made absolute, the passphrase file, the ssh key, the image)."""
    name = os.path.basename(gdir)
    opts = []
    try:
        with open(os.path.join(gdir, "vm-run-options"), encoding="utf-8") as f:
            raw = shlex.split(f.read())
    except OSError:
        raw = []
    while raw:
        o = raw.pop(0)
        if o in ("--disk", "--guest-vars", "--guest-tpm") and raw:
            p = raw.pop(0)
            opts += [o, p if os.path.isabs(p) else os.path.join(gdir, p)]
        else:
            opts.append(o)
    return (opts, os.path.join(gdir, "console-passphrase"), os.path.join(gdir, "id_ed25519"),
            os.path.join(gdir, f"{name}.qcow2"))


def pin_of(gdir):
    """{image, object, disks}: what the guest's cache image (and its --disk ones) resolve to."""
    opts, _, _, image = guest_options(gdir)
    disks = [opts[i + 1] for i, o in enumerate(opts[:-1]) if o == "--disk"]
    real = os.path.realpath(image)
    return {"image": image, "object": real, "object_name": os.path.basename(real),
            "in_store": "/objects/" in real, "disks": [os.path.realpath(d) for d in disks]}


def check_pin(run, gdir, want=None):
    """The run's pin on this host (made by its first fault-guest job); Harness when the guest now
    resolves to another object (a user item: the image changed mid-run)."""
    now = pin_of(gdir)
    p = os.path.join(host_root(), "runs", run, PIN_FILE)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    import fcntl
    with open(p + ".lock", "a") as lk:
        fcntl.flock(lk, fcntl.LOCK_EX)
        have = read_json(p)
        if not have:
            have = dict(now, t=utc_now())
            write_json(p, have)
    for ref in (have, want):
        if ref and (ref.get("object") != now["object"] or ref.get("disks", now["disks"]) != now["disks"]):
            raise Harness(f"user item: {GUEST}'s image resolves to {now['object_name']}, the run pinned "
                          f"{ref.get('object_name')}: the fault jobs stop (no vm-update, no publish)")
    return have


# --- S4a's plain bko-holt ------------------------------------------------------------------------------

def unoverlay(holt_dir):
    """Strips og2's overlay from a copy of holt: fuzz_api.rs and every OG2-OVERLAY line (a plant's
    OG2-PLANT lines stay).  [files changed]."""
    changed = []
    api = os.path.join(holt_dir, "src", "fuzz_api.rs")
    if os.path.exists(api):
        os.remove(api)
        changed.append(api)
    for dp, dns, fns in os.walk(holt_dir):
        dns[:] = [d for d in dns if d not in ("target", ".git")]
        for fn in fns:
            if not fn.endswith(".rs"):
                continue
            p = os.path.join(dp, fn)
            with open(p, encoding="utf-8", errors="surrogateescape") as f:
                text = f.read()
            if "OG2-OVERLAY" not in text:
                continue
            keep = [ln for ln in text.splitlines(True) if "OG2-OVERLAY" not in ln]
            with open(p, "w", encoding="utf-8", errors="surrogateescape") as f:
                f.write("".join(keep))
            changed.append(p)
    return changed


def tree_digest(holt_dir):
    h = hashlib.sha256()
    for dp, dns, fns in os.walk(holt_dir):
        dns[:] = sorted(d for d in dns if d not in ("target", ".git"))
        for fn in sorted(fns):
            p = os.path.join(dp, fn)
            h.update(os.path.relpath(p, holt_dir).encode() + b"\0")
            with open(p, "rb") as f:
                h.update(f.read())
    return h.hexdigest()


def plain_dir(tree, job):
    if job.get("plant"):
        return os.path.join(tree, ".og2-plain")      # inside the plant's copy: deleted with it
    rec = read_json(os.path.join(tree, ".og2-wt.json")) or {}
    head = (rec.get("commit") or "worktree")[:7]
    return os.path.join(host_root(), "warm", f"plain-{head}")


def plain_holt(tree, job, runner=None):
    """S4a's plain bko-holt (§4.4): (path, sha256).  Built once per head (a stamp of the copy's
    digest), under a lock, offline and --locked."""
    import fcntl
    runner = runner or LC.Runner()
    d = plain_dir(tree, job)
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, ".lock"), "a") as lk:
        fcntl.flock(lk, fcntl.LOCK_EX)
        src = os.path.join(d, "holt")
        shutil.rmtree(src, ignore_errors=True)
        shutil.copytree(os.path.join(tree, "holt"), src, ignore=shutil.ignore_patterns("target", ".git"))
        unoverlay(src)
        dig = tree_digest(src)
        out = os.path.join(d, "bko-holt")
        stamp = read_json(os.path.join(d, "stamp.json")) or {}
        if stamp.get("digest") == dig and os.path.isfile(out):
            return out, stamp["sha256"]
        lock = ["--locked"] if os.path.isfile(os.path.join(src, "Cargo.lock")) else []
        rc, log = runner.cmd(["cargo", "build", "--release", "--offline", *lock, "--manifest-path",
                              os.path.join(src, "Cargo.toml"), "--bin", "bko-holt"],
                             # (RUSTFLAGS: Rust issue 164297)
                             env={"CARGO_TARGET_DIR": os.path.join(d, "target"), "RUSTFLAGS": LC.UNROLL_FIX,
                                  **LC.stable_env()},
                             timeout=LC.BUILD_TIMEOUT_S)
        built = os.path.join(d, "target", "release", "bko-holt")
        if rc or not os.path.isfile(built):
            raise Harness(f"S4a's plain bko-holt did not build in {src}: {LC.tail(log, 8)}")
        shutil.copy2(built, out)
        sha = file_sha256(out)
        write_json(os.path.join(d, "stamp.json"), {"digest": dig, "sha256": sha, "t": utc_now(),
                                                   "plant": job.get("plant")})
        return out, sha


# --- the layer -----------------------------------------------------------------------------------------

class Layer:
    """The real thing: QEMU through vm-run, ssh and scp to 127.0.0.1:PORT as root, QMP, /proc."""

    def __init__(self, key=None, port=None):
        self.key, self.port = key, port
        self.runner = LC.Runner()

    def claim_port(self):
        """(port, release): bs2lib's ports.claim over og2's range (§4.3)."""
        os.environ["BS2_PORTS"] = f"{F.PORTS[0]}-{F.PORTS[1]}"
        os.environ["BS2_PORT_DIR"] = os.environ.get("OG2_PORT_DIR") or F.PORT_DIR
        here = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        sys.path.insert(0, os.path.join(here, "backshot2"))
        from bs2lib import ports
        c = ports.claim(say=lambda m: print(f"og2-fault-guest: {m}", file=sys.stderr))
        self.port = c.port
        return c.port, c.close

    def popen(self, argv, env, log):
        f = open(log, "ab")
        try:
            return subprocess.Popen(argv, env=dict(os.environ, **env), stdin=subprocess.DEVNULL, stdout=f,
                                    stderr=subprocess.STDOUT, start_new_session=True)
        finally:
            f.close()

    def _ssh_base(self):
        return ["-i", self.key, "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o",
                "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=10", "-o", "LogLevel=ERROR"]

    def ssh(self, cmd, stdin=None, timeout=600):
        argv = ["timeout", str(int(timeout) + 30), "ssh", *self._ssh_base(), "-p", str(self.port), "root@127.0.0.1",
                cmd]
        try:
            r = subprocess.run(argv, input=(stdin or "").encode(), capture_output=True, timeout=timeout + 60)
        except subprocess.TimeoutExpired:
            return 124, "", "ssh timed out"
        return r.returncode, r.stdout.decode(errors="replace"), r.stderr.decode(errors="replace")

    def scp(self, src, dst, timeout=300):
        argv = ["timeout", str(int(timeout)), "scp", "-q", *self._ssh_base(), "-P", str(self.port), src,
                f"root@127.0.0.1:{dst}"]
        return subprocess.run(argv, capture_output=True).returncode

    def qmp_quit(self, sock):
        from .hostrun import qmp_quit
        return qmp_quit(sock)

    def qemu_pid(self, sock):
        return F.qemu_pid_of(sock)

    def sample(self, ram, pid):
        return F.du_bytes(ram), (F.fd_temp_bytes(pid) if pid else 0), F.df_free(os.path.dirname(ram.rstrip("/")))


# --- the job -----------------------------------------------------------------------------------------

class Watch(threading.Thread):
    """§4.4's watch: samples every WATCH_S; trips (QMP quit) past D or under FREE_MIN free."""

    def __init__(self, layer, ram, sock, d_bytes, period=F.WATCH_S, sleep=time.sleep):
        super().__init__(daemon=True)
        self.layer, self.ram, self.sock, self.d, self.period, self.sleep = layer, ram, sock, d_bytes, period, sleep
        self.tripped = None
        self.peak = 0
        self.min_free = None
        self.samples = 0
        self._stop = threading.Event()

    def check_once(self):
        pid = self.layer.qemu_pid(self.sock)
        du, fd, free = self.layer.sample(self.ram, pid)
        self.samples += 1
        self.peak = max(self.peak, int(du or 0) + int(fd or 0))
        if free is not None:
            self.min_free = free if self.min_free is None else min(self.min_free, free)
        why = F.watch_decision(du, fd, free, self.d)
        if why and not self.tripped:
            self.tripped = why
            self.layer.qmp_quit(self.sock)
        return why

    def run(self):
        while not self._stop.is_set() and not self.tripped:
            self.check_once()
            self._stop.wait(self.period)

    def stop(self):
        self._stop.set()


class Runner:
    def __init__(self, job, keep, ram, tree, layer=None, clock=time.time, sleep=time.sleep, holt=None):
        self.job, self.keep, self.ram, self.tree = job, keep, ram, tree
        self.layer = layer or Layer()
        self.clock, self.sleep = clock, sleep
        self.holt = holt                      # (path, sha) given (tests, replay with --holt)
        self.p = dict(job.get("params") or {})
        self.summary = {"job": job.get("job"), "target": job.get("target"), "cases": [], "left": [],
                        "start": utc_now(), "harness": None}
        self.findings = 0
        self.findings_name = self.p.get("findings_file") or "findings.jsonl"   # a replay's: not findings
        self.ncase = 0
        self.proc = None
        self.up = False
        self.sock = None
        self.watch = None
        self.release = None
        self.scratch = []
        self.run_id, self.job_id = job["run"], job["job"]

    # --- small helpers
    def say(self, msg):
        print(f"og2-fault-guest: {msg}", flush=True)

    def ssh(self, cmd, stdin=None, timeout=600):
        return self.layer.ssh(cmd, stdin, timeout)

    def add_findings(self, rows, case_rel):
        if not rows:
            return
        with open(os.path.join(self.keep, self.findings_name), "a", encoding="utf-8") as f:
            for r in rows:
                r = dict(r, input=case_rel, replay=f"og2-fault-guest replay {case_rel}")
                f.write(json.dumps(r, sort_keys=True) + "\n")
                self.findings += 1

    def write_case(self, case):
        self.ncase += 1
        rel = f"artifacts/cases/{self.ncase}.case"
        p = os.path.join(self.keep, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        write_json(p, case)
        return rel

    # --- boot and end
    def boot(self):
        gdir = guest_dir(self.p.get("guest") or GUEST)
        opts, pw, key, image = guest_options(gdir)
        self.layer.key = key
        testvm = os.path.join(self.tree, "testvm")
        self.sock = os.path.join(self.ram, "qmp.sock")
        if len(self.sock) > 100:
            self.sock = os.path.join("/tmp", f"og2-{F.short(self.run_id, self.job_id)}.sock")
        if not self.scratch:                  # a second boot keeps them (host-check's fault-guest, OG2-1)
            self.scratch = F.make_scratch(self.ram, int(self.p.get("scratch_n", F.SCRATCH_N)),
                                          int(self.p.get("scratch_bytes", F.SCRATCH_BYTES)))
        port, self.release = self.layer.claim_port()
        os.makedirs(os.path.join(self.ram, "artifacts"), exist_ok=True)
        serial = os.path.join(self.ram, "artifacts", "serial.log")
        argv = [sys.executable, os.path.join(testvm, "console-boot.py"), serial, pw, "--",
                os.path.join(testvm, "vm-run"), "--snapshot", *opts, image, "--",
                "-qmp", f"unix:{self.sock},server=on,wait=off", *F.scratch_drives(self.scratch)]
        self.summary["boot"] = {"argv": argv, "port": port}
        self.proc = self.layer.popen(argv, {"TMPDIR": self.ram, "SSH_PORT": str(port)},
                                     os.path.join(self.ram, "artifacts", "boot.log"))
        from .hostrun import add_pid
        add_pid(self.keep, self.proc.pid, "proc")
        add_pid(self.keep, self.proc.pid, "qmp", self.sock)
        self.watch = Watch(self.layer, self.ram, self.sock, float(self.p.get("D_bytes", F.ROOM_D)),
                           period=float(self.p.get("watch_s", F.WATCH_S)), sleep=self.sleep)
        self.watch.start()
        end = self.clock() + float(self.p.get("boot_s", BOOT_S))
        while self.clock() < end:
            if self.watch.tripped:
                raise Harness(f"watch: {self.watch.tripped}")
            if self.proc.poll() is not None:
                raise Harness(f"QEMU (console-boot.py) exited {self.proc.returncode} before SSH answered")
            rc, _, _ = self.ssh("true", timeout=15)
            if rc == 0:
                self.up = True
                return
            self.sleep(2)
        raise Harness(f"{GUEST} deaf to ssh after {BOOT_S} s (serial log kept)")

    def copy_in(self):
        """bko-holt, the job's tools and fsmeta.py into /root/og2/, sha256 checked there."""
        files = {"bko-holt": self.holt[0]}
        for k, v in sorted((self.job.get("tools") or {}).items()):
            files[os.path.basename(v)] = v
        files["fsmeta.py"] = os.path.join(self.tree, "testvm", "compare", "fsmeta.py")
        self.ssh("mkdir -p /root/og2", timeout=60)
        want = {}
        for name, src in files.items():
            if not os.path.isfile(src):
                raise Harness(f"{src}: not there to copy in")
            if self.layer.scp(src, f"/root/og2/{name}"):
                raise Harness(f"scp {src} into the guest failed")
            want[name] = file_sha256(src)
        rc, out, _ = self.ssh("cd /root/og2 && chmod 755 bko-holt && sha256sum " +
                              " ".join(shlex.quote(n) for n in sorted(want)), timeout=120)
        got = {ln.split()[1]: ln.split()[0] for ln in out.splitlines() if len(ln.split()) == 2}
        bad = [n for n, s in want.items() if got.get(n) != s]
        if rc or bad:
            raise Harness(f"sha256 in the guest differs for {', '.join(bad) or 'everything'}")
        self.summary["copied"] = {f"/root/og2/{n}": s for n, s in sorted(want.items())}

    def probe_guest(self):
        rc, out, _ = self.ssh("modprobe -a dm-flakey dm-dust dm-delay 2>/dev/null; dmsetup targets; "
                              "for t in mkfs.ext4 mkfs.xfs mkfs.vfat sfdisk mdadm cryptsetup lvm python3; do "
                              "command -v $t >/dev/null && echo HAVE $t; done", timeout=120)
        have = {ln.split()[1] for ln in out.splitlines() if ln.startswith("HAVE ")}
        avail = F.available("\n".join(ln for ln in out.splitlines() if not ln.startswith("HAVE ")))
        kinds = F.usable_kinds(avail)
        fs = [k for k in F.FS_KINDS if F.MKFS[k].split()[0] in have]
        dropped = [k for k in F.FAULT_KINDS if k not in kinds]
        self.summary["guest"] = {"targets": sorted(avail), "kinds": kinds, "fs": fs, "dropped": dropped,
                                 "tools": sorted(have)}
        if dropped:
            self.say(f"dm targets missing in the guest, their cases dropped: {', '.join(dropped)}")
        if not fs:
            raise Harness("no mkfs in the guest")
        return kinds, fs

    def finish(self):
        """In-guest cleanup (its accounting), QMP quit, the scratch files, the port."""
        out = self.summary
        if self.up and self.proc.poll() is None and not (self.watch and self.watch.tripped):
            rc, text, _ = self.ssh("bash -s", stdin=F.cleanup_script(self.run_id, self.job_id), timeout=300)
            left = F.left_of(text)
            if left is None:
                out["left"].append(["cleanup", "did not finish"])
            else:
                out["left"] += [list(x) for x in left]
        if self.watch:
            self.watch.stop()
            out["watch"] = {"peak_bytes": self.watch.peak, "min_free": self.watch.min_free,
                            "samples": self.watch.samples, "tripped": self.watch.tripped}
        if self.proc is not None:
            if self.proc.poll() is None:
                self.layer.qmp_quit(self.sock)
            try:
                self.proc.wait(timeout=60)
            except subprocess.TimeoutExpired:
                self.proc.kill()                    # our own child (console-boot.py), never a name
                self.proc.wait(timeout=30)
        q = self.layer.qemu_pid(self.sock) if self.sock else None
        out["qemu_left"] = q
        out["scratch_left"] = F.remove_scratch(self.scratch)
        if self.release:
            self.release()
        out["end"] = utc_now()

    # --- the cases
    def _rc_dump(self, cmd):
        t0 = self.clock()
        rc, o, e = self.ssh(f"timeout -s KILL {F.DUMP_TIMEOUT_S} {cmd}", timeout=F.DUMP_TIMEOUT_S + 60)
        hung = rc in (124, 137) or (self.clock() - t0) >= F.DUMP_TIMEOUT_S
        return rc, o, e, hung, round(self.clock() - t0, 1)

    def case_failing_disk(self, case, rel):
        sectors = int(case["disk_bytes"]) // F.SECTOR
        rc, out, err = self.ssh("bash -s", stdin=F.layout_script(case, self.run_id, self.job_id), timeout=600)
        if "OG2-LAYOUT-OK" not in out:
            return {"verdict": "setup-failed", "why": LC.tail(err or out, 5)}
        nm, create, fault = F.arm_script(case, self.run_id, self.job_id, sectors)
        rc, out, err = self.ssh("bash -s", stdin=create, timeout=120)
        if "OG2-ARMED" not in out:
            return {"verdict": "setup-failed", "why": LC.tail(err or out, 5)}
        dev = f"/dev/mapper/{nm}"
        rc, clean_t, cerr, hung, secs = self._rc_dump(f"/root/og2/bko-holt dump --compact --disk {dev}")
        if rc or hung:
            v, fs = DO.judge_run(rc, cerr, hung, "dump.failing-disk", rel)
            self.add_findings(fs, rel)
            return {"verdict": f"clean-{v}", "exit": rc, "secs": secs}
        try:
            clean = json.loads(clean_t)
        except ValueError:
            return {"verdict": "clean-not-json"}
        fk = case["fault"]
        if fk["kind"] in ("error", "dust"):
            lo = fk.get("start", min(fk.get("blocks") or [0]))
            if lo * F.SECTOR < HEAD_BYTES:
                rc2, h, _ = self.ssh(f"head -c {HEAD_BYTES} {dev} | gzip -c | base64 -w0", timeout=120)
                if rc2 == 0 and h.strip():
                    case["head_gz"] = h.strip()
                    write_json(os.path.join(self.keep, rel), case)
        rc, out, err = self.ssh("bash -s", stdin=fault, timeout=120)
        if "OG2-FAULT-ON" not in out:
            return {"verdict": "arm-failed", "why": LC.tail(err or out, 5)}
        rc, ft, ferr, hung, secs = self._rc_dump(f"/root/og2/bko-holt dump --compact --disk {dev}")
        v, fs = DO.judge_dump(clean, ft, rc, ferr, hung, fk["kind"], dev, rel)
        self.add_findings(fs, rel)
        return {"verdict": v, "exit": rc, "secs": secs, "findings": len(fs)}

    def case_stack(self, case, rel):
        rc, out, err = self.ssh("bash -s", stdin=F.stack_script(case, self.run_id, self.job_id), timeout=600)
        if "OG2-STACK-OK" not in out:
            return {"verdict": "setup-failed", "why": LC.tail(err or out, 5)}
        rc, dt, derr, hung, secs = self._rc_dump("/root/og2/bko-holt dump --compact")
        what = case["target"]
        v, fs = DO.judge_run(rc, derr, hung, what, rel)
        if rc == 0 and not hung:
            qrc, qt, qerr = self.ssh("python3 -", stdin=F.QUERY_PY, timeout=120)
            try:
                query = json.loads(qt)
                dump = json.loads(dt)
            except ValueError:
                return {"verdict": "query-failed", "why": LC.tail(qerr or qt, 5)}
            sh = F.short(self.run_id, self.job_id)
            only_md = None if F.own_case(case) else {
                DO.hexid(d.get("MD_UUID")) for d in list((query.get("detail") or {}).values())
                + list((query.get("examine") or {}).values()) if f"og2{sh}" in str(d.get("MD_NAME") or "")}
            only_vg = {v.get("vg_name") for v in query.get("vgs") or ()
                       if str(v.get("vg_name") or "").startswith(f"og2vg{sh}")}
            fs += DO.check_stack(dump, query, what, rel, only_md=only_md, only_vg=only_vg)
            v = "differs" if fs else v
        self.add_findings(fs, rel)
        return {"verdict": v, "exit": rc, "secs": secs, "findings": len(fs)}

    def run_case(self, case):
        case = dict(case, run=self.run_id, job=self.job_id, holt_sha256=self.holt[1],
                    pin=self.summary.get("pin", {}).get("object_name"))
        rel = self.write_case(case)
        t0 = self.clock()
        try:
            if case["target"] == "dump.failing-disk":
                r = self.case_failing_disk(case, rel)
            else:
                r = self.case_stack(case, rel)
        finally:
            rc, text, _ = self.ssh("bash -s", stdin=F.cleanup_script(self.run_id, self.job_id), timeout=300)
            left = F.left_of(text)
        r.update(case=rel, seed=case.get("seed"), target=case["target"], wall_s=round(self.clock() - t0, 1),
                 left=[list(x) for x in (left or [])] if left is not None else [["cleanup", "did not finish"]])
        self.summary["cases"].append(r)
        if r["left"]:
            raise Harness(f"case {rel} left {r['left'][:3]} behind")
        return r

    def cases(self, kinds, fs):
        """The cases to run: given ones (params.cases: replay), else drawn from the seed."""
        if self.p.get("cases"):
            for c in self.p["cases"]:
                yield c
            return
        target = self.job["target"]
        seed = int(self.p.get("seed", self.job.get("seed") or int(hashlib.sha256(self.job_id.encode())
                                                                   .hexdigest()[:8], 16)))
        kinds = [k for k in kinds if k in (self.p.get("fault_kinds") or kinds)]    # a plant's narrowing
        for k in range(int(self.p.get("max_cases", 10 ** 6))):
            yield F.gen_case(target, seed + k, kinds_ok=kinds, fs_ok=fs)

    def run(self):
        wall = float(os.environ.get("OG2_WALL_S") or self.job.get("wall_s") or 3600)
        stop_at = self.clock() + wall - float(self.p.get("margin_s", MARGIN_S))
        try:
            self.summary["pin"] = check_pin(self.run_id, guest_dir(self.p.get("guest") or GUEST), self.p.get("pin"))
            if not self.holt:
                self.holt = plain_holt(self.tree, self.job)
            self.summary["holt"] = {"path": self.holt[0], "sha256": self.holt[1]}
            self.boot()
            self.copy_in()
            kinds, fs = self.probe_guest()
            own_pending = None
            for c in self.cases(kinds, fs):
                if self.watch.tripped:
                    raise Harness(f"watch: {self.watch.tripped}")
                if F.own_case(c) and not self.p.get("cases"):
                    own_pending = own_pending or c   # fail-only: its boot's last case
                    if self.clock() > stop_at:
                        break
                    continue
                if self.clock() > stop_at:
                    break
                self.run_case(c)
                if F.own_case(c):
                    break                           # the guest's own array is degraded now
            if own_pending and not self.watch.tripped and self.clock() <= stop_at + MARGIN_S / 2:
                self.run_case(own_pending)
            if self.watch.tripped:
                raise Harness(f"watch: {self.watch.tripped}")
        except Harness as e:
            self.summary["harness"] = str(e)
        except Og2Error as e:
            self.summary["harness"] = str(e)
        finally:
            try:
                self.finish()
            finally:
                write_json(os.path.join(self.keep, "faultguest.json"), self.summary)
        if not self.summary["harness"] and (self.summary["left"] or self.summary.get("qemu_left")
                                            or self.summary.get("scratch_left")):
            self.summary["harness"] = (f"cleanup left dm/md/vg {self.summary['left']}, QEMU "
                                       f"{self.summary.get('qemu_left')}, scratch {self.summary.get('scratch_left')}")
            write_json(os.path.join(self.keep, "faultguest.json"), self.summary)
        if self.summary["harness"]:
            print(f"HARNESS: {self.summary['harness']}", file=sys.stderr, flush=True)
            return 3
        self.say(f"{len(self.summary['cases'])} case(s), {self.findings} finding(s)")
        return 0


def head_of(case):
    """The faulted device's first MiB a case carries (bytes), or None."""
    h = case.get("head_gz")
    return gzip.decompress(base64.b64decode(h)) if h else None


def handler_main():
    """og2-host's handler for the faultguest class (hostrun's environment)."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    keep, ram, tree = os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ.get("OG2_TREE") or ""
    if job.get("target") == "replay.vm-fg":
        from . import faultcase
        return faultcase.host_vm_replay(job, keep, ram, tree)
    if job.get("target") not in F.TARGETS:
        print(f"HARNESS: faultguest: no target {job.get('target')!r} ({', '.join(F.TARGETS)}, replay.vm-fg)",
              file=sys.stderr)
        return 3
    return Runner(job, keep, ram, tree).run()
