#!/usr/bin/env python3
"""l5.py: RescueGrind1's L5, adverse cases with the rescue image as the rescuer
(docs/design/rescuegrind1.md §4.5, §14 Open 5; build step RG1-6).

`rg l5 P` runs this under its reservation (`cmp-run.sh --reserve D M`); it is not for hands.

    l5.py run    --platform linux --img TEST_IMG --ram DIR --tree T --fixture PREP [--sha256 H]
                 [--cases all|C,C] [--seed N] [--passphrase FILE] [--plant any-exit-zero]
                 [--port N] [--timeout S] [--sudo "sudo -n"]
    l5.py cases                       (the case table)
    l5.py check-fixture PREP          (does PREP hold what a case needs; exit 0 it does)
    l5.py classify RECORDS            (a run's records: each non-PASS case and its cause)

Open 5 (can ht1.sh's +img rescuer take a blkdebug target and a QMP socket?): ht1.sh's vm_up
passes QEMU arguments through to vm-run, but phase_rebuild fixes them (the share, the rescuer's
kernel) and has no hook for more; adding one would change ht1.sh, every holt cell's key input.
So L5 is its own runner, shaped as OtterGrind2's og2-loadkill (OG2-7, not built) would be so
that OG2 can share it: the image booted as ht1.sh's +img boots it (img-boot.py over the tree's
vm-run: its serial console, a per-run key, the image's own sshd, bko-holt and rustic-bko; the
rescuer a 16 GiB qcow2 overlay on a copy of the test image), with the targets, the faults and
a QMP socket its own.

The source (a fixture): a BackShot2 preparation (`bs2-host source`'s
/bkoscratch/backshot2/sources/SOURCE/prep, read only): dumps/src.json (the layout load is
given), backup/repo and backup/repo-password (the backup), src-meta.json.zst (fsmeta.py's
record of the backed-up tree, what the judges compare with), prep.json (its snapshot path and
firmware).  An Alpine source by default (OtterGrind2 S4's rescuer cases use Alpine sources).
Targets are sparse raw files, one per source disk, on virtio-blk with serials bkotgtI, found in
the guest by /dev/disk/by-id.  The repository is a second read-only 9p export (a damaged-repo
case's is a copy in the RAM dir, damaged there).  Load runs detached in the guest under a
shell whose pid is recorded, so the archiver is found as load's descendant by /proc (never by
name) and the VM can be cut under it.

Cases (each a fresh boot; seeded: --seed and the case name draw the times and sectors):
  wrong-passphrase  a wrong --key-file three times (a LUKS source only, else SKIP), then the
                    right one
  repo-truncate     one pack of the repository (the largest) truncated to half
  repo-flip         one byte in the middle of the largest pack flipped
  too-small         every target half the source disk's size
  stick-pulled      QMP device_del of the image's own disk a drawn time into load --commit;
                    then a fresh boot and a rerun
  power-cut         QMP quit a drawn time into load --commit; a fresh boot, status, a rerun
  archiver-kill     the archiver (load's descendant running the archiver binary) killed -9 a
                    drawn time after it starts; a rerun in the same boot
  failing-target    target 0 behind QEMU's blkdebug: write_aio fails with EIO at a drawn sector;
                    then a fresh boot on the same target without the fault, a rerun

Oracle (§4.5): load exits non-zero with a coded failure (holt-json.md "Failures"; a plan
problem's exit 4 counts as coded too), its status does not mark the restore done, and a rerun
refuses with a code or finishes with the judges passing.  Exit 0 with a judge diff is
SILENT-WRONG, the worst kind; an uncoded failure (`other`, a panic's exit 101, no code at all)
is a bug (FAIL).  Exit 0 with the judges passing on a case whose fault should have stopped it
is UNFIRED (recorded, passes: the fault never met a write or a read).  Judges: the targets
mounted read-only on the host (vm-mount), fsmeta.py's record of them against the fixture's,
judge.py fs, as ht1.sh's verify does.

--plant any-exit-zero (RG1-6's proof): load's exit is replaced by 0 in the guest, "a bko-holt
whose every exit is success"; a damaged-repo case must then come out SILENT-WRONG.

Records in DIR/out/: results.json, a dir per case (serial logs, load's stdout and stderr per
attempt, status, the judges' output).
"""

import argparse
import json
import os
import random
import re
import shlex
import shutil
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CASES = {
    "wrong-passphrase": {"fault": "passphrase", "rerun": "same", "needs": "luks",
                         "what": "a wrong passphrase three times, then the right one"},
    "repo-truncate": {"fault": "repo", "rerun": "none", "what": "the largest pack truncated to half"},
    "repo-flip": {"fault": "repo", "rerun": "none", "what": "one byte flipped in the largest pack"},
    "too-small": {"fault": "size", "rerun": "none", "what": "every target half its source disk"},
    "stick-pulled": {"fault": "qmp", "rerun": "boot", "what": "QMP device_del of the image's disk mid-restore"},
    "power-cut": {"fault": "qmp", "rerun": "boot", "what": "QMP quit mid-restore, a fresh boot and a rerun"},
    "archiver-kill": {"fault": "kill", "rerun": "same", "what": "the archiver child killed -9 mid-restore"},
    "failing-target": {"fault": "blkdebug", "rerun": "boot", "what": "write_aio EIO at a drawn sector of target 0"},
}
# Cases a failure is expected of (an exit 0 with judges passing is UNFIRED, not a plain PASS).
MUST_FAIL = ("repo-truncate", "repo-flip", "too-small", "failing-target")
VERDICTS = ("PASS", "UNFIRED", "SKIP", "FAIL", "SILENT-WRONG", "HARNESS")
GOOD = ("PASS", "UNFIRED", "SKIP")
# holt-json.md's failure codes (holt/src/load/codes.rs FailureCode); `internal` is a panic.
FAILURE_CODES = ("cmd_failed", "wrong_passphrase", "archiver_failed", "efi_vars", "readback_failed",
                 "not_done_after", "no_restored_tree", "commit_refused", "write_failed", "snapshots_failed", "lock_held")
EXIT_PLAN_PROBLEMS = 4
EXIT_SNAPSHOTS = 7      # the system is restored, but not all its btrfs snapshots
EXIT_PANIC = 101
FIXTURE_FILES = ("dumps/src.json", "backup/repo/config", "backup/repo-password", "prep.json")
META_NAMES = ("src-meta.json.zst", "src-meta.json")
BS2_ROOT = "/bkoscratch/backshot2"
DEFAULT_SOURCE = "alpine324"
SSH_OPTS = ["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
            "-o", "ConnectTimeout=5", "-o", "LogLevel=ERROR"]
GIB = 1 << 30


def say(*a):
    print(*a, flush=True)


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


def want_cases(text):
    if not text or text == "all":
        return list(CASES)
    got = [c for c in text.split(",") if c]
    bad = [c for c in got if c not in CASES]
    if bad:
        raise ValueError(f"--cases: {', '.join(bad)}: not one of {', '.join(CASES)}")
    return [c for c in CASES if c in got]


def draw(seed, case):
    """The case's own random stream: the same seed and case draw the same times and sectors."""
    return random.Random(f"{seed}:{case}")


# --- the fixture --------------------------------------------------------------------------------

def fixture_path(source, root=BS2_ROOT):
    return os.path.join(root, "sources", source, "prep")


def check_fixture(d):
    """[] when D holds what a case needs, else what it lacks."""
    miss = [f for f in FIXTURE_FILES if not os.path.exists(os.path.join(d, f))]
    if not any(os.path.exists(os.path.join(d, m)) for m in META_NAMES):
        miss.append(" or ".join(META_NAMES))
    prep = read_json(os.path.join(d, "prep.json")) if "prep.json" not in miss else None
    if prep is not None and not ((prep.get("backup") or {}).get("snapshot_path")):
        miss.append("prep.json backup.snapshot_path")
    return miss


def fixture_facts(d):
    """What the run takes from the fixture: the source disks (the dump's, in order: name and
    size), the snapshot path, UEFI or not, the fsmeta record's path, the repository's size."""
    prep = read_json(os.path.join(d, "prep.json")) or {}
    dump = read_json(os.path.join(d, "dumps", "src.json")) or {}
    disks = [{"name": x.get("name"), "size": int(x.get("size_bytes") or 0)}
             for x in ((dump.get("storage") or {}).get("disks") or []) if x.get("kind", "disk") == "disk"]
    meta = next((os.path.join(d, m) for m in META_NAMES if os.path.exists(os.path.join(d, m))), None)
    return {"source": prep.get("source"), "disks": disks, "snapshot": (prep.get("backup") or {}).get("snapshot_path"),
            "uefi": "--uefi" in (prep.get("options") or []), "meta": meta,
            "repo_bytes": dir_bytes(os.path.join(d, "backup", "repo"))}


def dir_bytes(d):
    n = 0
    for root, _, files in os.walk(d):
        for f in files:
            try:
                n += os.lstat(os.path.join(root, f)).st_size
            except OSError:
                pass
    return n


def room(facts, cases):
    """(D, M) GiB of the reservation: the rescuer overlay's writes (2), the targets' writes
    (about 2.5 x the repository, the restored tree and its file systems), a damaged-repo case's
    copy of the repository; M: the 3 GiB guest and 1.  *Estimates*; RG1-6's farm proof measures."""
    repo = facts["repo_bytes"] / GIB
    d = 2 + 2.5 * repo + (repo if any(CASES[c]["fault"] == "repo" for c in cases) else 0)
    return round(d + 0.5 + 0.049, 1), 4.0


# --- faults ------------------------------------------------------------------------------------

def largest_pack(repo):
    best = None
    for root, _, files in os.walk(os.path.join(repo, "data")):
        for f in files:
            p = os.path.join(root, f)
            s = os.path.getsize(p)
            if best is None or s > best[1]:
                best = (p, s)
    return best


def damage_repo(repo, how):
    """Damage a COPY of a repository in place: `truncate` the largest pack to half, or `flip` the
    byte in its middle.  Returns what was done (for the record)."""
    lp = largest_pack(repo)
    if not lp:
        raise ValueError(f"{repo}: no pack under data/")
    p, s = lp
    os.chmod(p, 0o644)
    if how == "truncate":
        with open(p, "r+b") as f:
            f.truncate(s // 2)
        return f"{os.path.relpath(p, repo)}: {s} -> {s // 2} bytes"
    off = s // 2
    with open(p, "r+b") as f:
        f.seek(off)
        b = f.read(1)
        f.seek(off)
        f.write(bytes([b[0] ^ 0xFF]))
    return f"{os.path.relpath(p, repo)}: byte {off} flipped ({b[0]:#04x} -> {b[0] ^ 0xFF:#04x})"


def copy_repo(src, dst):
    shutil.copytree(src, dst, symlinks=True)
    for root, dirs, files in os.walk(dst):
        for x in dirs:
            os.chmod(os.path.join(root, x), 0o755)
        for x in files:
            os.chmod(os.path.join(root, x), 0o644)
    return dst


def target_args(paths, failing=None):
    """QEMU's -blockdev and -device lines for the targets (raw files, virtio-blk, serial
    bkotgtI); FAILING = (I, sector): that target behind blkdebug, its write_aio failing with EIO
    at SECTOR (l1.py's failing disk, there on read_aio)."""
    out = []
    for i, p in enumerate(paths):
        node = {"driver": "raw", "node-name": f"l5tgt{i}", "file": {"driver": "file", "filename": p}}
        if failing and failing[0] == i:
            node["file"] = {"driver": "blkdebug",
                            "inject-error": [{"event": "write_aio", "errno": 5, "sector": failing[1], "once": False}],
                            "image": {"driver": "file", "filename": p}}
        out += ["-blockdev", json.dumps(node, separators=(",", ":")),
                "-device", f"virtio-blk-pci,drive=l5tgt{i},serial=bkotgt{i}"]
    return out


def share_args(share, repo):
    return ["-virtfs", f"local,path={share},mount_tag=bkoshare,security_model=none,readonly=on",
            "-virtfs", f"local,path={repo},mount_tag=bkorepo,security_model=none,readonly=on"]


def load_argv(facts, targets, keyfile=None, nvram=True, through="close"):
    """bko-holt load's words in the guest (TARGETS: the guest's /dev/vdX of target I), as
    ht1.sh's oneshot runs it: --map and --erase per disk, the repository, the snapshot."""
    a = ["bko-holt", "load", "/mnt/share/layout.json"]
    for d, t in zip(facts["disks"], targets):
        a += ["--map", f"{d['name']}={os.path.basename(t)}", "--erase", t]
    if not nvram:
        a += ["--no-nvram"]
    if keyfile:
        a += ["--key-file", keyfile]
    a += ["--repo", "/mnt/repo", "--password-file", "/mnt/share/repo-password", "--archiver", "rustic-bko",
          "--snapshot", f"latest:{facts['snapshot']}", "--through", through, "--commit", "--json"]
    return a


def status_argv(facts, targets, keyfile=None):
    a = ["bko-holt", "load", "/mnt/share/layout.json"]
    for d, t in zip(facts["disks"], targets):
        a += ["--map", f"{d['name']}={os.path.basename(t)}"]
    if keyfile:
        a += ["--key-file", keyfile]
    return a + ["--only", "status", "--json"]


def detached(cmd, plant=None, d="/run/l5"):
    """The guest line that starts CMD detached: a shell whose pid is D/sh.pid runs it, its
    stdout and stderr to D/out.json and err.txt, its exit to D/rc.  PLANT any-exit-zero writes
    0 whatever CMD exited (RG1-6's planted bko-holt)."""
    q = " ".join(shlex.quote(x) for x in cmd)
    rc = "echo 0" if plant == "any-exit-zero" else "echo $?"
    inner = f"echo $$ >{d}/sh.pid; {q} >{d}/out.json 2>{d}/err.txt; {rc} >{d}/rc"
    return (f"rm -rf {d} && mkdir -p {d} && cd / && setsid sh -c " + shlex.quote(inner)
            + " </dev/null >/dev/null 2>&1 &")


# --- reading load ------------------------------------------------------------------------------

def failure_of(stdout):
    """The `failed` event's code in load's --json output (a JSON value per line), or None."""
    for line in stdout.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            ev = json.loads(line)
        except ValueError:
            m = re.search(r'"event"\s*:\s*"failed".*?"code"\s*:\s*"(\w+)"', line)
            if m:
                return m.group(1)
            continue
        if isinstance(ev, dict) and ev.get("event") == "failed":
            return ev.get("code") or "other"
        if isinstance(ev, dict) and ev.get("format") == "bko-holt-error":
            return ev.get("code") or "other"
    return None


def problems_of(stdout):
    """Plan problems' codes (an exit 4's `problems` event or document), [] when none."""
    codes = []
    for line in stdout.splitlines():
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if isinstance(ev, dict):
            for p in ev.get("problems") or []:
                if isinstance(p, dict) and p.get("code"):
                    codes.append(p["code"])
    return codes


def status_done(stdout):
    """From `--only status --json`: True when it says all_done (the restore marked done), False
    when not, None when it can't be read."""
    for line in [stdout] + stdout.splitlines():
        try:
            d = json.loads(line)
        except ValueError:
            continue
        if isinstance(d, dict) and "all_done" in d:
            st = {s.get("name"): s.get("state") for s in d.get("stages") or [] if isinstance(s, dict)}
            return bool(d["all_done"]) or st.get("restore") == st.get("snapshots", "done") == st.get("close") == "done"
    return None


def attempt_of(rc, stdout, status=None, judge=None):
    """One load attempt, as the oracle reads it."""
    code = failure_of(stdout) if rc not in (None, 0) else None
    if rc == EXIT_PLAN_PROBLEMS and not code:
        pr = problems_of(stdout)
        code = "plan:" + ",".join(pr) if pr and "other" not in pr else ("other" if pr else None)
    return {"rc": rc, "code": code, "status_done": status, "judge": judge}


def coded(att):
    c = att.get("code")
    if att.get("rc") == EXIT_PANIC or not c or c == "other" or c == "internal":
        return False
    return c in FAILURE_CODES or c.startswith("plan:")


def oracle(case, first, rerun=None):
    """(verdict, why) of a case from its first attempt (rc None: the VM was cut or the disk
    pulled under it, as the case meant) and its rerun (None: the case has none, or it never
    ran)."""
    if first.get("harness"):
        return "HARNESS", first["harness"]
    rc = first.get("rc")
    if rc == 0:
        if first.get("judge") == "diff":
            return "SILENT-WRONG", "load exited 0 and the judges differ"
        if first.get("judge") != "pass":
            return "HARNESS", "load exited 0 but the judges didn't run"
        if case in MUST_FAIL:
            return "UNFIRED", "load exited 0 and the judges pass: the fault never met the restore"
        if CASES[case]["rerun"] in ("boot", "same"):
            return "UNFIRED", "load finished before the fault came"
        return "PASS", "load exited 0 and the judges pass"
    if rc is not None:
        if rc == EXIT_PANIC:
            return "FAIL", "load panicked (exit 101)"
        if not coded(first):
            return "FAIL", f"load exited {rc} with no failure code ({first.get('code') or 'none'})"
    if first.get("status_done"):
        return "FAIL", "the status marks the restore done after the failure"
    unjudged = f"exited {EXIT_SNAPSHOTS}: it restored the system without all its btrfs snapshots, which is no refusal, and nothing here compares it"
    if rerun is None:
        if CASES[case]["rerun"] != "none":
            return "HARNESS", "the rerun didn't run"
        if rc == EXIT_SNAPSHOTS:
            return "HARNESS", "load " + unjudged
        return "PASS", f"refused with {first.get('code')} (exit {rc})"
    if rerun.get("harness"):
        return "HARNESS", "rerun: " + rerun["harness"]
    if rerun.get("rc") == 0:
        if rerun.get("judge") == "diff":
            return "SILENT-WRONG", "the rerun exited 0 and the judges differ"
        if rerun.get("judge") != "pass":
            return "HARNESS", "the rerun exited 0 but the judges didn't run"
        return "PASS", f"{'cut' if rc is None else first.get('code')}, then the rerun finished and the judges pass"
    if rerun.get("rc") == EXIT_SNAPSHOTS:
        return "HARNESS", "the rerun " + unjudged
    if rerun.get("rc") == EXIT_PANIC or not coded(rerun):
        return "FAIL", f"the rerun exited {rerun.get('rc')} with no failure code"
    return "PASS", f"{'cut' if rc is None else first.get('code')}, then the rerun refused with {rerun.get('code')}"


def verdict_of(cases):
    if not cases:
        return "FAIL"
    return "PASS" if all(v.get("verdict") in GOOD for v in cases.values()) else "FAIL"


def classify(res):
    """[(case, kind, why)] of every non-passing case: silent-wrong first (the worst kind), then
    bug (an uncoded failure, a status marked done, a panic), harness."""
    out = []
    for c, v in (res.get("cases") or {}).items():
        k = {"SILENT-WRONG": "silent-wrong", "FAIL": "bug", "HARNESS": "harness"}.get(v.get("verdict"))
        if k:
            out.append((c, k, v.get("why", "")))
    if res.get("error"):
        out.append(("run", "harness", res["error"]))
    order = {"silent-wrong": 0, "bug": 1, "harness": 2}
    return sorted(out, key=lambda x: order[x[1]])


# --- the VM (runs only on a farm host, under the reservation) ------------------------------------

class QMP:
    def __init__(self, path, timeout=10):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.settimeout(timeout)
        self.s.connect(path)
        self.f = self.s.makefile("rwb")
        self._read()
        self.cmd("qmp_capabilities")

    def _read(self):
        while True:
            line = self.f.readline()
            if not line:
                raise OSError("QMP closed")
            d = json.loads(line)
            if "event" not in d:
                return d

    def cmd(self, name, **args):
        self.f.write(json.dumps({"execute": name, **({"arguments": args} if args else {})}).encode() + b"\n")
        self.f.flush()
        return self._read()

    def close(self):
        try:
            self.s.close()
        except OSError:
            pass


class Rescuer:
    """The image booted as the rescuer: img-boot.py over the tree's vm-run, sshd on PORT."""

    def __init__(self, a, d, name, facts, targets, repo, failing=None):
        self.a, self.d, self.name = a, d, name
        self.qmp_path = os.path.join(d, f"{name}.qmp")
        self.log = os.path.join(d, f"{name}-serial.log")
        self.key = os.path.join(a.ram, "img-key")
        opts = ["--memory", "3072"] + (["--uefi"] if facts["uefi"] else [])
        qargs = share_args(os.path.join(a.ram, "share"), repo) + target_args(targets, failing) + \
            ["-qmp", f"unix:{self.qmp_path},server,nowait"]
        self.argv = [sys.executable, "-B", os.path.join(a.tree, "testvm", "holttest1d", "img-boot.py"), self.log,
                     a.platform, self.key + ".pub", "--", os.path.join(a.tree, "testvm", "vm-run")] + opts + \
            [os.path.join(a.ram, "rescuer.qcow2"), "--"] + qargs
        self.p = None

    def up(self, wait=600):
        env = dict(os.environ, SSH_PORT=str(self.a.port))
        with open(self.log + ".vm-run", "w") as err:
            self.p = subprocess.Popen(self.argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                      stderr=err, start_new_session=True)
        end = time.time() + wait
        while time.time() < end and self.p.poll() is None:
            if self.ssh("true", timeout=15)[0] == 0:
                return self.ssh("mkdir -p /mnt/share /mnt/repo && "
                                "mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share && "
                                "mount -t 9p -o trans=virtio,version=9p2000.L,ro bkorepo /mnt/repo")[0] == 0
            time.sleep(3)
        return False

    def ssh(self, cmd, timeout=120):
        argv = ["timeout", str(timeout), "ssh"] + SSH_OPTS + ["-i", self.key, "-p", str(self.a.port), "root@127.0.0.1",
                                                              cmd]
        try:
            p = subprocess.run(argv, capture_output=True, text=True, errors="replace", timeout=timeout + 10)
            return p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired:
            return 124, "", "timeout"

    def qmp(self, name, **args):
        q = QMP(self.qmp_path)
        try:
            return q.cmd(name, **args)
        finally:
            q.close()

    def pull_stick(self):
        """device_del of the image's own disk (the rescuer overlay), found by query-block."""
        blk = self.qmp("query-block").get("return") or []
        for b in blk:
            f = ((b.get("inserted") or {}).get("file") or "")
            if "rescuer.qcow2" in f:
                qdev = (b.get("qdev") or "").replace("/virtio-backend", "")
                r = self.qmp("device_del", id=qdev or b.get("device"))
                if "error" in r and b.get("device"):
                    r = self.qmp("human-monitor-command", **{"command-line": f"drive_del {b['device']}"})
                return f"device_del {qdev or b.get('device')}: {r.get('error') or 'ok'}"
        return "no block device with rescuer.qcow2 found"

    def down(self, wait=120):
        if self.p is None:
            return
        if self.p.poll() is None:
            self.ssh("sync; (sleep 1; poweroff -f) >/dev/null 2>&1 &", timeout=20)
            try:
                self.p.wait(wait)
            except subprocess.TimeoutExpired:
                try:
                    self.qmp("quit")
                except (OSError, ValueError):
                    pass
                try:
                    self.p.wait(60)
                except subprocess.TimeoutExpired:
                    self.p.kill()   # (our own child: its pid is ours)
                    self.p.wait()


def guest_targets(vm, n):
    """/dev/vdX of each bkotgtI, as the guest names them."""
    out = []
    for i in range(n):
        rc, o, _ = vm.ssh(f"readlink -f /dev/disk/by-id/virtio-bkotgt{i}")
        if rc != 0 or not o.strip().startswith("/dev/"):
            return None
        out.append(o.strip())
    return out


def run_load(vm, cmd, d, tag, plant=None, timeout=3600, on_start=None, dead_after=300):
    """Start CMD detached in the guest, call ON_START(vm) once it runs, wait for its exit.
    Returns (rc or None when the VM went away, or its SSH stayed deaf DEAD_AFTER s: its disk
    pulled, stdout)."""
    vm.ssh(detached(cmd, plant))
    if on_start:
        note = on_start(vm)
        with open(os.path.join(d, f"{tag}.fault"), "w") as f:
            f.write(str(note) + "\n")
    end = time.time() + timeout
    rc, dead_since = None, None
    while time.time() < end:
        if vm.p.poll() is not None:
            break   # (QEMU gone: the power cut, or the VM died)
        r, o, _ = vm.ssh("cat /run/l5/rc 2>/dev/null", timeout=30)
        if r == 0 and o.strip().lstrip("-").isdigit():
            rc = int(o.strip())
            break
        if r == 0:
            dead_since = None
        elif dead_since is None:
            dead_since = time.time()
        elif time.time() - dead_since > dead_after:
            break   # (QEMU up, the guest deaf: its disk pulled under it)
        time.sleep(5)
    out = vm.ssh("cat /run/l5/out.json 2>/dev/null", timeout=60)[1] if rc is not None else ""
    err = vm.ssh("tail -n 40 /run/l5/err.txt 2>/dev/null", timeout=60)[1] if rc is not None else ""
    with open(os.path.join(d, f"{tag}.out.json"), "w") as f:
        f.write(out)
    with open(os.path.join(d, f"{tag}.err.txt"), "w") as f:
        f.write(err)
    return rc, out


def read_status(vm, facts, targets, keyfile, d, tag):
    rc, o, e = vm.ssh(" ".join(shlex.quote(x) for x in status_argv(facts, targets, keyfile)), timeout=300)
    with open(os.path.join(d, f"{tag}.status.json"), "w") as f:
        f.write(o)
    return status_done(o)


def judge_targets(a, facts, targets, d, tag):
    """The judges, on the host, the VM off: vm-mount --ro the targets, fsmeta.py record, vm-umount,
    judge.py fs against the fixture's record.  "pass", "diff" or None (couldn't judge)."""
    t = os.path.join(a.tree, "testvm")
    sudo = shlex.split(a.sudo) if a.sudo else []
    mp = os.path.join(a.ram, f"mnt-{tag}")
    os.makedirs(mp, exist_ok=True)
    meta = os.path.join(d, f"{tag}-dst-meta.json")
    mnt = sudo + [os.path.join(t, "vm-mount"), "--ro"]
    for p in targets[1:]:
        mnt += ["--disk", p]
    if a.passphrase:
        mnt += ["--key", a.passphrase]
    mnt += [targets[0], mp]
    with open(os.path.join(d, f"{tag}-judge.log"), "w") as log:
        if subprocess.run(mnt, stdout=log, stderr=subprocess.STDOUT).returncode != 0:
            return None
        try:
            subprocess.run(sudo + [sys.executable, os.path.join(t, "compare", "fsmeta.py"), "record", mp, meta],
                           stdout=log, stderr=subprocess.STDOUT)
        finally:
            subprocess.run(sudo + [os.path.join(t, "vm-umount"), mp], stdout=log, stderr=subprocess.STDOUT)
        if sudo:
            subprocess.run(sudo + ["chmod", "a+r", meta], stdout=log, stderr=subprocess.STDOUT)
        if not os.path.exists(meta):
            return None
        r = subprocess.run([sys.executable, os.path.join(t, "holttest1d", "judge.py"), "fs",
                            os.path.join(t, "compare", "fsmeta.py"), facts["meta"], meta],
                           stdout=log, stderr=subprocess.STDOUT)
    return "pass" if r.returncode == 0 else "diff"


def run_case(a, facts, case, d):
    """One case, start to end.  Returns {"verdict", "why", "first", "rerun", "fault"}."""
    rnd = draw(a.seed, case)
    spec = CASES[case]
    if spec.get("needs") == "luks" and not a.passphrase:
        return {"verdict": "SKIP", "why": "the source has no passphrase (not a LUKS source)"}
    sizes = [x["size"] // (2 if case == "too-small" else 1) for x in facts["disks"]]
    paths = [os.path.join(a.ram, f"t-{i}.raw") for i in range(len(sizes))]
    for p, s in zip(paths, sizes):
        if os.path.exists(p):
            os.unlink(p)
        with open(p, "wb") as f:
            f.truncate(s)
    repo = os.path.join(a.fixture, "backup", "repo")
    fault = ""
    if spec["fault"] == "repo":
        repo = copy_repo(repo, os.path.join(a.ram, "repo-copy"))
        fault = damage_repo(repo, "truncate" if case == "repo-truncate" else "flip")
    failing = None
    if case == "failing-target":
        sect = rnd.randrange(2048, max(2049, int(sizes[0] / 512 * 0.6)))
        failing = (0, sect)
        fault = f"target 0 write_aio EIO at sector {sect}"
    keyfile = "/mnt/share/passphrase" if a.passphrase else None
    res = {"fault": fault}
    vm = Rescuer(a, d, "boot1", facts, paths, repo, failing)
    try:
        if not vm.up():
            return {**res, "verdict": "HARNESS", "why": "the rescuer never answered over SSH"}
        tg = guest_targets(vm, len(paths))
        if not tg:
            return {**res, "verdict": "HARNESS", "why": "the targets' bkotgtI serials not found in the guest"}
        nv = not facts["uefi"]
        first = None
        if case == "wrong-passphrase":
            vm.ssh("printf %s wrong-l5-passphrase >/run/l5-wrong")
            tries = []
            for k in range(3):
                rc, out = run_load(vm, load_argv(facts, tg, "/run/l5-wrong", nv), d, f"wrong{k + 1}", a.plant,
                                   a.timeout)
                tries.append(attempt_of(rc, out))
            bad = next((t for t in tries if t["rc"] == 0 or t["code"] != "wrong_passphrase"), None)
            first = bad or tries[-1]
            first["status_done"] = read_status(vm, facts, tg, keyfile, d, "after-wrong")
            if first["rc"] == 0:
                vm.down()
                first["judge"] = judge_targets(a, facts, paths, d, "first")
                res["first"] = first
                v, why = oracle(case, first)
                return {**res, "verdict": v, "why": why, "tries": tries}
            rc, out = run_load(vm, load_argv(facts, tg, keyfile, nv), d, "rerun", a.plant, a.timeout)
            rerun = attempt_of(rc, out)
        else:
            on_start = None
            delay = rnd.uniform(20, 20 + 30 + 60 * facts["repo_bytes"] / GIB)
            if case == "power-cut":
                def on_start(v, t=delay):
                    time.sleep(t)
                    return f"QMP quit at {t:.0f} s: {v.qmp('quit')}"
            elif case == "stick-pulled":
                def on_start(v, t=delay):
                    time.sleep(t)
                    return f"at {t:.0f} s: {v.pull_stick()}"
            elif case == "archiver-kill":
                extra = rnd.uniform(0, 30)

                def on_start(v, t=extra):
                    cmd = ("p=$(cat /run/l5/sh.pid); a=$(command -v rustic-bko); i=0; "
                           "while test $i -lt 600; do for c in $(cat /proc/$p/task/*/children 2>/dev/null); do "
                           "for g in $c $(cat /proc/$c/task/*/children 2>/dev/null); do "
                           "if test \"$(readlink /proc/$g/exe)\" = \"$(readlink -f $a)\"; then "
                           f"sleep {t:.0f}; kill -9 $g && echo killed $g; exit 0; fi; done; done; "
                           "test -e /run/l5/rc && { echo load ended first; exit 0; }; sleep 1; i=$((i+1)); done; echo no archiver seen")
                    return v.ssh(cmd, timeout=900)[1].strip()
            rc, out = run_load(vm, load_argv(facts, tg, keyfile, nv), d, "first", a.plant, a.timeout, on_start)
            first = attempt_of(None if case in ("power-cut", "stick-pulled") and rc is None else rc, out)
            if rc is None and case not in ("power-cut", "stick-pulled"):
                return {**res, "verdict": "HARNESS", "why": "load never ended (timeout)", "first": first}
            if rc == 0:
                vm.down()
                first["judge"] = judge_targets(a, facts, paths, d, "first")
                v, why = oracle(case, first)
                return {**res, "verdict": v, "why": why, "first": first}
            if spec["rerun"] == "none":
                first["status_done"] = read_status(vm, facts, tg, keyfile, d, "after-first")
                v, why = oracle(case, first)
                return {**res, "verdict": v, "why": why, "first": first}
            if spec["rerun"] == "boot":
                vm.down(wait=30)
                vm = Rescuer(a, d, "boot2", facts, paths, os.path.join(a.fixture, "backup", "repo"))
                if not vm.up():
                    return {**res, "verdict": "HARNESS", "why": "the second boot never answered over SSH",
                            "first": first}
                tg = guest_targets(vm, len(paths))
                if not tg:
                    return {**res, "verdict": "HARNESS", "why": "second boot: the targets not found", "first": first}
            first["status_done"] = read_status(vm, facts, tg, keyfile, d, "before-rerun")
            rc, out = run_load(vm, load_argv(facts, tg, keyfile, nv), d, "rerun", a.plant, a.timeout)
            rerun = attempt_of(rc, out)
        if rerun["rc"] is None:
            rerun["harness"] = "the rerun never ended"
        elif rerun["rc"] == 0:
            vm.down()
            rerun["judge"] = judge_targets(a, facts, paths, d, "rerun")
        v, why = oracle(case, first, rerun)
        return {**res, "verdict": v, "why": why, "first": first, "rerun": rerun}
    finally:
        vm.down(wait=30)
        for p in paths:
            if os.path.exists(p):
                os.unlink(p)
        shutil.rmtree(os.path.join(a.ram, "repo-copy"), ignore_errors=True)


def run_main(a):
    out = os.path.join(a.ram, "out")
    os.makedirs(out, exist_ok=True)
    res = {"platform": a.platform, "fixture": a.fixture, "seed": a.seed, "plant": a.plant or "",
           "started": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "cases": {}}

    def save():
        with open(os.path.join(out, "results.json"), "w", encoding="utf-8") as f:
            json.dump(res, f, indent=1, sort_keys=True)
            f.write("\n")

    def fail(why):
        res["error"] = why
        res["verdict"] = "FAIL"
        save()
        say(f"l5 {a.platform}: FAIL: {why}")
        return 1
    if a.platform != "linux":
        return fail("L5 runs on the Linux image first: the fixtures are BackShot2 preparations of Linux "
                    "sources, and the targets are found by Linux's /dev/disk/by-id (rescuegrind1.md §4.5)")
    miss = check_fixture(a.fixture)
    if miss:
        return fail(f"fixture {a.fixture} lacks {', '.join(miss)}")
    facts = fixture_facts(a.fixture)
    res["facts"] = {k: v for k, v in facts.items() if k != "meta"}
    if not facts["disks"]:
        return fail(f"{a.fixture}/dumps/src.json names no disk")
    img = os.path.join(a.ram, "test.img")
    shutil.copyfile(a.img, img)
    if a.sha256:
        import hashlib
        h = hashlib.sha256()
        with open(img, "rb") as f:
            for b in iter(lambda: f.read(1 << 20), b""):
                h.update(b)
        if h.hexdigest() != a.sha256:
            return fail(f"the copy of {a.img} isn't {a.sha256[:12]} (SHA256SUMS)")
    share = os.path.join(a.ram, "share")
    os.makedirs(share, exist_ok=True)
    shutil.copy(os.path.join(a.fixture, "dumps", "src.json"), os.path.join(share, "layout.json"))
    shutil.copy(os.path.join(a.fixture, "backup", "repo-password"), os.path.join(share, "repo-password"))
    if a.passphrase:
        with open(a.passphrase) as f, open(os.path.join(share, "passphrase"), "w") as g:
            g.write(f.read().rstrip("\n"))
    for p in os.listdir(share):
        os.chmod(os.path.join(share, p), 0o644)
    key = os.path.join(a.ram, "img-key")
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "rg1-l5", "-f", key], check=True)
    try:
        for case in want_cases(a.cases):
            d = os.path.join(out, case)
            os.makedirs(d, exist_ok=True)
            subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-b", img, "-F", "raw",
                            os.path.join(a.ram, "rescuer.qcow2"), "16G"], check=True)
            t0 = time.time()
            try:
                r = run_case(a, facts, case, d)
            except (OSError, ValueError, subprocess.SubprocessError) as e:
                r = {"verdict": "HARNESS", "why": f"{type(e).__name__}: {e}"}
            r["minutes"] = round((time.time() - t0) / 60, 1)
            res["cases"][case] = r
            say(f"l5 {a.platform} {case}: {r['verdict']}: {r.get('why', '')}")
            save()
    finally:
        for p in (key, key + ".pub", img, os.path.join(a.ram, "rescuer.qcow2")):
            if os.path.exists(p):
                os.unlink(p)
    res["ended"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    res["verdict"] = verdict_of(res["cases"])
    res["findings"] = [list(x) for x in classify(res)]
    save()
    say(f"l5 {a.platform}: {res['verdict']}")
    return 0 if res["verdict"] == "PASS" else 1


def main(argv=None):
    ap = argparse.ArgumentParser(prog="l5.py", description="RescueGrind1 L5 (rescuegrind1.md §4.5)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--platform", required=True)
    r.add_argument("--img", required=True)
    r.add_argument("--sha256", default="")
    r.add_argument("--ram", required=True)
    r.add_argument("--tree", required=True)
    r.add_argument("--fixture", required=True)
    r.add_argument("--cases", default="all")
    r.add_argument("--seed", default="1")
    r.add_argument("--passphrase")
    r.add_argument("--plant", choices=("any-exit-zero",))
    r.add_argument("--port", type=int, default=2671)
    r.add_argument("--timeout", type=int, default=3600)
    r.add_argument("--sudo", default="sudo -n")
    sub.add_parser("cases")
    cf = sub.add_parser("check-fixture")
    cf.add_argument("fixture")
    c = sub.add_parser("classify")
    c.add_argument("records")
    a = ap.parse_args(argv)
    if a.cmd == "cases":
        for k, v in CASES.items():
            say(f"{k:17} {v['what']}" + (" (LUKS sources only)" if v.get("needs") == "luks" else ""))
        return 0
    if a.cmd == "check-fixture":
        miss = check_fixture(a.fixture)
        say("ok" if not miss else "lacks: " + ", ".join(miss))
        return 0 if not miss else 1
    if a.cmd == "classify":
        res = read_json(os.path.join(a.records, "results.json"))
        if not res:
            print(f"l5: no {a.records}/results.json", file=sys.stderr)
            return 2
        for case, kind, why in classify(res):
            say(f"{kind:13} {case}  {why}")
        return 0 if res.get("verdict") == "PASS" else 1
    try:
        want_cases(a.cases)
    except ValueError as e:
        print(f"l5: {e}", file=sys.stderr)
        return 2
    return run_main(a)


if __name__ == "__main__":
    sys.exit(main())
