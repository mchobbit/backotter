"""og2-loadkill's body (ottergrind2.md §4.4 "S4a: bko-holt under faults", rescuer rows; §12, decision 12;
OG2-7): bko-holt load under a power cut, an archiver kill, a damaged repository and a failing
target, in the rescuer VM of BackShot2's tier 1 (ht1.sh with ht1-bs2.sh's hooks), run as family og2
with BS2_NO_LEDGER=1 (never a bs2 row or word), judged by ht1's own judge.py and fsmeta.py checks.
og2-host's handler for the `rescuer` class's load.* targets (and replay.vm, the rescuer cases'
replay in RMvm's sub-budget).  testvm/backshot2 and holttest1d are used as they are, never edited.

A case (gen_case, from the job's seed): an Alpine source (alpine324, as tier 1), the case bs2-host
gen draws for the seed with its edits, content and load options taken out (a plain round trip:
the fault is the case), and the fault:
  power-cut        at a drawn time after a drawn load stage starts (ht1's R/.ht/stage says "load
                   STAGE"), bs2-qmp.py quit on the rescuer's QMP socket (/run/bs2/qmp-PORT.sock,
                   ht1-bs2.sh's saved-rescuer boot); just before it, whether restore.done is
                   marked while load's archiver child still runs (a finding).  Then the rerun: the
                   same case again on the disk the cut left (BS2_CHAIN_IN: bs2's leftovers hook, a
                   one-disk source), which must refuse with a code or finish with the judges
                   passing (else `rerestore-differs`)
  archiver-killed  during the restore stage, in the rescuer (over ssh, the rescuer's key): load's
                   pid (its /proc cmdline: the share's bko-holt, `load`, `--commit`), its
                   descendants by /proc/PID/task/*/children (never a name lookup), the one whose
                   argv runs load's --archiver path gets SIGKILL; load must exit 1 and not mark
                   the restore done (restore.done watched after the kill); then the rerun
  damaged-repo     the repository copied for the case (BS2_REPO_BIND=0), one pack truncated or a
                   byte flipped (repodamage.py, as root) once rebuild starts; load must exit
                   non-zero; exit 0 with a judge diff is `silent-wrong`
  failing-target   ht1-bs2.sh takes no blkdebug drive line (its targets are qemu-img's qcow2 or
                   zram: bs2_target_make, checked in OG2-7), so the target is BackShot2's zram one
                   (BS2_DST_ZRAM=1) capped by BS2_DST_ZRAM_LIMIT to fill mid-format or
                   mid-restore; og2 judges load's exit, not ht1-bs2.sh's "full" verdict; exit 0
                   is fine only when the target never filled (recorded)

Who owns a finding (§4.4): the archiver exits 0 and the judges differ, or it fails on a sound
repo: a fork item (`fork`); the archiver fails and load exits 0, or load's failure is uncoded:
holt's (the loop fixes it).  Load's exits (§2.12): 0 OK, 1 FAILED (a FailureCode), 2 BAD_ARGS,
3 UNSUPPORTED, 4 PLAN_PROBLEMS (a coded refusal), 5 STOPPED, 101 a panic.

KEEP/loadkill.json: each case's runs, their walls (the rescuer case time §16 asks for), what
fired, the verdicts.  Layer: the one place that runs, reads root's files, sshs and quits QEMU.
"""

import hashlib
import json
import os
import random
import re
import shlex
import subprocess
import sys
import threading
import time

from . import Og2Error, expand, read_json, utc_now, write_json
from . import faults as F
from . import faultguest as FG
from . import local as LC
from . import jobs

KINDS = ("power-cut", "archiver-killed", "damaged-repo", "failing-target")
TARGETS = tuple(f"load.{k}" for k in KINDS)
STAGES = ("partition", "assemble", "format", "mount", "restore", "boot", "snapshots", "close")
CUT_STAGES = ("partition", "format", "restore", "boot")
STAGE_GUESS_S = {"partition": 10, "format": 20, "restore": 240, "boot": 60}
RERUN = ("power-cut", "archiver-killed")
REFUSAL_EXITS = (3, 4)
PROGRAM = "bko-holt load"
BS2_ROOT = "/bkoscratch/backshot2"
BS2_RAM = "/mnt/bko-ram/backshot2"
RESCUER_KEY = "vms/debian13/id_ed25519"
CASE_MIN_S = 900                 # no case starts with less than this left of the wall

KILL_PY = r'''
import json, os, signal, sys
def args(p):
    try:
        with open("/proc/%s/cmdline" % p, "rb") as f:
            return [a.decode("utf-8", "replace") for a in f.read().split(b"\0") if a]
    except OSError:
        return []
def kids(p):
    out = []
    d = "/proc/%s/task" % p
    for t in os.listdir(d) if os.path.isdir(d) else ():
        try:
            out += [int(x) for x in open("%s/%s/children" % (d, t)).read().split()]
        except OSError:
            pass
    return out
loads = []
for n in os.listdir("/proc"):
    if n.isdigit():
        a = args(n)
        if len(a) > 1 and a[0].endswith("/bko-holt") and a[1] == "load" and "--commit" in a:
            loads.append((int(n), a))
if not loads:
    print(json.dumps({"fired": False, "why": "no load --commit running"})); sys.exit(0)
pid, a = loads[0]
arch = a[a.index("--archiver") + 1] if "--archiver" in a and a.index("--archiver") + 1 < len(a) else None
todo, seen, hit = kids(pid), set(), None
while todo and hit is None:
    c = todo.pop(0)
    if c in seen:
        continue
    seen.add(c)
    ca = args(c)
    if arch and ca and (ca[0] == arch or os.path.basename(ca[0]) == os.path.basename(arch)):
        hit = c
        break
    todo += kids(c)
if hit is None:
    print(json.dumps({"fired": False, "why": "load runs no archiver now", "load": pid, "archiver": arch})); sys.exit(0)
os.kill(hit, signal.SIGKILL)
print(json.dumps({"fired": True, "load": pid, "archiver": arch, "killed": hit, "argv": args(hit)[:4]}))
'''

PRECUT_SH = ("if [ -e /run/bko-holt/restore.done ]; then echo DONE; fi; "
             "for p in /proc/[0-9]*; do a=$(tr '\\0' ' ' <$p/cmdline 2>/dev/null); "
             "case $a in */rustic-bko*restore*|*/restic-bko*restore*) echo ARCHIVER ${p#/proc/};; esac; done")


def gen_case(target, seed, source=None, stages=None):
    if target not in TARGETS:
        raise ValueError(f"no rescuer target {target!r} ({', '.join(TARGETS)})")
    kind = target.split(".", 1)[1]
    rng = random.Random(f"{target}:{seed}")
    c = {"v": 1, "target": target, "kind": kind, "seed": seed, "source": source or jobs.RESCUER_SOURCE}
    if kind == "power-cut":
        st = rng.choice([s for s in CUT_STAGES if s in (stages or CUT_STAGES)] or ["restore"])
        c.update(stage=st, delay_s=round(rng.uniform(0, STAGE_GUESS_S[st]), 1))
    elif kind == "archiver-killed":
        c.update(stage="restore", delay_s=round(rng.uniform(1, 90), 1))
    elif kind == "damaged-repo":
        c.update(stage="partition", how=rng.choice(("truncate", "flip")), pick=rng.randrange(1 << 31),
                 frac=round(rng.random(), 6))
    else:
        st = rng.choice([s for s in ("format", "restore") if s in (stages or ("format", "restore"))] or ["format"])
        c.update(stage=st, limit_mib=rng.choice((8, 16, 32)) if st == "format" else rng.choice((64, 128, 256, 512)))
    return c


def plain_bs2_case(gen_case_doc, name):
    """The bs2 case og2 runs: gen's source and target, no edits, content or load options."""
    return {"source": gen_case_doc["source"], "seed": gen_case_doc.get("seed"), "generator": gen_case_doc.get("generator"),
            "edits": [], "target": gen_case_doc.get("target") or {}, "load_options": [], "name": name,
            "note": "og2 S4a rescuer case (a plain round trip, the fault og2's)"}


# --- ht1's report ---------------------------------------------------------------------------------

LOAD_PASS = re.compile(r"^PASS load (\S+) \(exit (\d+)\)")
LOAD_FAIL = re.compile(r"^FAIL load (\S+): exit (\d+), want (\d+)")
ZRAM_FULL = re.compile(r"^FAIL zram target: .* was full")


def parse_report(text):
    """{loads: {stage: exit}, verify_fails: [lines], fails: [lines], result: PASS|FAIL|None,
    zram_full: bool, phases: [seen]}."""
    out = {"loads": {}, "verify_fails": [], "fails": [], "result": None, "zram_full": False, "phases": []}
    phase = None
    for ln in (text or "").splitlines():
        m = re.match(r"^== (\w+)", ln)
        if m:
            phase = m.group(1)
            out["phases"].append(phase)
            continue
        m = LOAD_PASS.match(ln) or LOAD_FAIL.match(ln)
        if m:
            out["loads"][m.group(1)] = int(m.group(2))
        if ln.startswith("FAIL "):
            out["fails"].append(ln)
            if ZRAM_FULL.match(ln):
                out["zram_full"] = True
            elif phase == "verify":
                out["verify_fails"].append(ln)
        if ln.startswith("RESULT: "):
            out["result"] = ln.split()[1]
    return out


def load_exit(rep):
    """The first non-zero load exit (stage, exit), else (last stage, 0), else (None, None)."""
    for st in list(rep["loads"]):
        if rep["loads"][st] != 0:
            return st, rep["loads"][st]
    if rep["loads"]:
        return list(rep["loads"])[-1], 0
    return None, None


def finding(case, outcome, error, summary, excerpt, op=None, rel=None, fork=None):
    r = {"kind": "fault", "input": rel, "target": case["target"],
         "fields": {"fault": case["kind"], "program": PROGRAM, "operation": op or case.get("stage") or "load",
                    "outcome": outcome, "error": error, "entry_kind": None, "fsmeta_kind": None},
         "summary": summary[:300], "excerpt": excerpt[-3000:]}
    if fork:
        r["fork"] = fork
    return r


def crash(case, err, rel):
    return {"kind": "crash", "report": err or "", "input": rel, "target": case["target"],
            "summary": ((err or "").strip().splitlines() or ["bko-holt load exit 101"])[0][:200]}


def judge(case, run1, run2=None, fired=None, rel=None, errs=None):
    """(verdict, [raw findings]) of a case: RUN1 (and RUN2, the rerun) are parse_report()s; FIRED
    what the injector did ({"fired": bool, "done_early": bool, ...}); ERRS {stage: stderr}."""
    errs = errs or {}
    fired = fired or {}
    k = case["kind"]
    out = []
    st, ex = load_exit(run1)
    if ex == 101:
        return "crash", [crash(case, errs.get(st), rel)]
    if fired.get("done_early"):
        out.append(finding(case, "silent-wrong", "restore-done-early",
                           f"load marked the restore done while its archiver ran ({k})",
                           json.dumps(fired, sort_keys=True), op="restore", rel=rel))
    if not fired.get("fired") and k != "failing-target":
        return ("not-fired" if not out else "differs"), out
    if k == "failing-target" and not run1["zram_full"] and ex == 0:
        return ("not-fired" if not out else "differs"), out
    if ex == 0 and run1["verify_fails"]:
        fork = None
        if k == "damaged-repo" and fired.get("archiver_exit") == 0:
            fork = {"tool": "rustic-bko", "version": fired.get("archiver_version") or "?"}
        out.append(finding(case, "silent-wrong", None,
                           f"load exit 0 under {k}, the judges differ: {run1['verify_fails'][0][5:150]}",
                           "\n".join(run1["verify_fails"][:10]), rel=rel, fork=fork))
    elif ex not in (0, None) and ex != 1 and ex not in REFUSAL_EXITS and not (k == "power-cut" and ex == 255):
        out.append(finding(case, "uncoded-failure", f"exit {ex}", f"load {st} exit {ex} under {k}, no code",
                           errs.get(st) or "", op=st, rel=rel))
    if run2 is not None and k in RERUN:
        st2, ex2 = load_exit(run2)
        if ex2 == 101:
            out.append(crash(case, errs.get(f"rerun:{st2}"), rel))
        elif ex2 == 0 and run2["verify_fails"]:
            out.append(finding(case, "rerestore-differs", None,
                               f"the rerun after {k} finished, the judges differ: {run2['verify_fails'][0][5:150]}",
                               "\n".join(run2["verify_fails"][:10]), op="rerun", rel=rel))
        elif ex2 not in (0, 1, None) and ex2 not in REFUSAL_EXITS:
            out.append(finding(case, "uncoded-failure", f"exit {ex2}", f"the rerun's load {st2} exit {ex2}",
                               errs.get(f"rerun:{st2}") or "", op="rerun", rel=rel))
    return ("differs" if out else "ok"), out


# --- the layer -----------------------------------------------------------------------------------

class Layer:
    """Runs bs2-host as root (sudo -n), reads root's files, sshs into the rescuer, quits it."""

    def __init__(self, tree):
        self.tree = tree
        self.testvm = os.path.join(tree, "testvm")
        self.runner = LC.Runner()

    def claim_port(self):
        return FG.Layer().claim_port()

    def popen_root(self, argv, env, log):
        kv = [f"{k}={v}" for k, v in sorted(env.items())]
        f = open(log, "ab")
        try:
            return subprocess.Popen(["sudo", "-n", "env", *kv, *argv], stdin=subprocess.DEVNULL, stdout=f,
                                    stderr=subprocess.STDOUT, start_new_session=True)
        finally:
            f.close()

    def read(self, path):
        try:
            with open(path, encoding="utf-8", errors="replace") as f:
                return f.read()
        except PermissionError:
            r = subprocess.run(["sudo", "-n", "cat", path], capture_output=True)
            return r.stdout.decode(errors="replace") if r.returncode == 0 else None
        except OSError:
            return None

    def exists(self, path):
        if os.path.exists(path):
            return True
        return subprocess.run(["sudo", "-n", "test", "-e", path], capture_output=True).returncode == 0

    def gen(self, source, seed):
        r = subprocess.run([sys.executable, os.path.join(self.testvm, "backshot2", "bs2-host"), "gen", source,
                            str(seed)], capture_output=True, text=True, timeout=600)
        if r.returncode:
            raise FG.Harness(f"bs2-host gen {source} {seed}: exit {r.returncode}: {r.stderr.strip()[-300:]}")
        return json.loads(r.stdout)

    def qmp_quit(self, sock):
        r = subprocess.run(["sudo", "-n", sys.executable, "-I", os.path.join(self.testvm, "backshot2", "bs2-qmp.py"),
                            sock, "quit"], capture_output=True, text=True, timeout=60)
        return r.returncode == 0

    def ssh(self, port, cmd, stdin=None, timeout=60):
        key = os.path.join(FG.work_dir(), RESCUER_KEY)
        argv = ["timeout", str(timeout), "ssh", "-i", key, "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no",
                "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=8", "-o", "LogLevel=ERROR", "-p",
                str(port), "root@127.0.0.1", cmd]
        r = subprocess.run(argv, input=(stdin or "").encode(), capture_output=True)
        return r.returncode, r.stdout.decode(errors="replace"), r.stderr.decode(errors="replace")

    def damage(self, repo, how, pick, frac):
        r = subprocess.run(["sudo", "-n", sys.executable, "-I", os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                                                             "repodamage.py"),
                            repo, how, str(pick), str(frac)], capture_output=True, text=True, timeout=120)
        try:
            return json.loads(r.stdout)
        except ValueError:
            return {"done": False, "why": (r.stderr or r.stdout).strip()[-300:]}


# --- the job -----------------------------------------------------------------------------------------

class Injector(threading.Thread):
    """Waits for ht1's stage, then does the case's fault (fired: what it did)."""

    def __init__(self, layer, case, rdir, port, deadline, clock=time.time, sleep=time.sleep, poll=1.0):
        super().__init__(daemon=True)
        self.layer, self.case, self.rdir, self.port = layer, case, rdir, port
        self.deadline, self.clock, self.sleep, self.poll = deadline, clock, sleep, poll
        self.fired = {"fired": False}
        self.done = threading.Event()

    def stage(self):
        t = self.layer.read(os.path.join(self.rdir, ".ht", "stage")) or ""
        return (t.splitlines() or [""])[0].strip()

    def run(self):
        try:
            self._run()
        finally:
            self.done.set()

    def _run(self):
        c = self.case
        want = f"load {c['stage']}"
        while self.clock() < self.deadline:
            if self.stage() == want:
                break
            self.sleep(self.poll)
        else:
            self.fired = {"fired": False, "why": f"stage {want!r} never came"}
            return
        self.fired["stage_seen"] = utc_now()
        k = c["kind"]
        if k == "damaged-repo":
            self.fired.update(self.layer.damage(os.path.join(self.rdir, "share", "repo"), c["how"], c["pick"], c["frac"]))
            self.fired["fired"] = bool(self.fired.get("done"))
            return
        if k == "failing-target":
            self.fired["fired"] = None              # judged by the report's zram line
            return
        self.sleep(float(c.get("delay_s") or 0))
        if self.stage() != want:
            self.fired.update(fired=False, why=f"the stage ended before the drawn {c.get('delay_s')} s")
            return
        if k == "power-cut":
            rc, out, _ = self.layer.ssh(self.port, PRECUT_SH, timeout=20)
            arch = [ln for ln in out.splitlines() if ln.startswith("ARCHIVER ")]
            self.fired["precut"] = {"done": "DONE" in out.split(), "archivers": len(arch)}
            if "DONE" in out.split() and arch and c["stage"] == "restore":
                self.fired["done_early"] = True
            sock = f"/run/bs2/qmp-{self.port}.sock"
            if not self.layer.exists(sock):
                self.fired.update(fired=False, why=f"no QMP socket {sock} (the rescuer was not resumed from its "
                                                   "saved state: BS2_RESCUER_STATE)")
                return
            self.fired["fired"] = self.layer.qmp_quit(sock)
            self.fired["at"] = utc_now()
            return
        rc, out, err = self.layer.ssh(self.port, "python3 -", stdin=KILL_PY, timeout=30)
        try:
            self.fired.update(json.loads(out.strip().splitlines()[-1]))
        except (ValueError, IndexError):
            self.fired.update(fired=False, why=f"ssh exit {rc}: {err.strip()[-200:]}")
            return
        if not self.fired.get("fired"):
            return
        end = self.clock() + 120
        while self.clock() < end:                   # load's status must not mark the restore done
            rc, out, _ = self.layer.ssh(self.port, "test -e /run/bko-holt/restore.done && echo DONE", timeout=15)
            if rc == 255:
                break                               # the rescuer is down (ht1 ended the stage)
            if "DONE" in out:
                self.fired["done_early"] = True
                break
            self.sleep(2)


class Runner:
    def __init__(self, job, keep, ram, tree, layer=None, clock=time.time, sleep=time.sleep, holt=None):
        self.job, self.keep, self.ram, self.tree = job, keep, ram, tree
        self.layer = layer or Layer(tree)
        self.clock, self.sleep = clock, sleep
        self.holt = holt
        self.p = dict(job.get("params") or {})
        self.findings_name = self.p.get("findings_file") or "findings.jsonl"
        self.summary = {"job": job.get("job"), "target": job.get("target"), "cases": [], "start": utc_now(),
                        "harness": None}
        self.ncase = 0
        self.nfind = 0
        self.bs2_root = os.environ.get("BS2_ROOT") or BS2_ROOT
        self.bs2_ram = os.environ.get("BS2_RAM") or BS2_RAM

    def say(self, msg):
        print(f"og2-loadkill: {msg}", flush=True)

    def name_of(self, n, rerun=False):
        return f"og2-{F.short(self.job['run'], self.job['job'])}-{n}{'r' if rerun else ''}"

    def write_case(self, case):
        self.ncase += 1
        rel = f"artifacts/cases/{self.ncase}.case"
        write_json(os.path.join(self.keep, rel), case)
        return rel

    def add_findings(self, rows):
        if rows:
            with open(os.path.join(self.keep, self.findings_name), "a", encoding="utf-8") as f:
                for r in rows:
                    f.write(json.dumps(dict(r, replay=f"og2-loadkill replay {r.get('input')}"), sort_keys=True) + "\n")
                    self.nfind += 1

    def tier1(self, bs2case, name, port, env_extra, case, inject=True, deadline=None):
        """One bs2-host tier1 of BS2CASE: (report dict, records dir, fired, wall_s, errs)."""
        cdir = os.path.join(self.ram, "bs2cases")
        os.makedirs(cdir, exist_ok=True)
        cpath = os.path.join(cdir, f"{name}.case")
        write_json(cpath, dict(bs2case, name=name))
        run = self.name_of(self.ncase)
        env = {"BS2_NO_LEDGER": "1", "BS2_HOLT": self.holt[0], "BS2_PORTS": f"{F.PORTS[0]}-{F.PORTS[1]}",
               "BS2_PORT_DIR": os.environ.get("OG2_PORT_DIR") or F.PORT_DIR}
        rustic = (self.job.get("tools") or {}).get("rustic")
        if rustic:
            env["HT_RUSTIC"] = rustic
        env.update(env_extra)
        argv = [sys.executable, os.path.join(self.tree, "testvm", "backshot2", "bs2-host"), "tier1", cpath, "--tier",
                "1", "--run", run, "--port", str(port), "--force-port", "--scratch", "ram"]
        t0 = self.clock()
        os.makedirs(os.path.join(self.ram, "artifacts"), exist_ok=True)
        proc = self.layer.popen_root(argv, env, os.path.join(self.ram, "artifacts", f"{name}.log"))
        from .hostrun import add_pid
        add_pid(self.keep, proc.pid, "root")
        rdir = os.path.join(self.bs2_ram, f"{run}-t1", name)
        inj = None
        if inject:
            inj = Injector(self.layer, case, rdir, port, deadline or (t0 + 3000), clock=self.clock, sleep=self.sleep)
            inj.start()
        try:
            proc.wait(timeout=max(60, (deadline or t0 + 3000) - self.clock() + 600))
        except subprocess.TimeoutExpired:
            subprocess.run(["sudo", "-n", "kill", "-INT", str(proc.pid)], capture_output=True)
            proc.wait(timeout=120)
        if inj:
            inj.done.wait(timeout=180)
        k = os.path.join(self.bs2_root, f"{run}-t1", name)
        rep = parse_report(self.layer.read(os.path.join(k, "report.txt")) or "")
        errs = {}
        for st in rep["loads"]:
            if rep["loads"][st] != 0:
                errs[st] = (self.layer.read(os.path.join(k, "logs", f"rebuild-{st}.err")) or "")[-4000:]
        return rep, k, (inj.fired if inj else {}), round(self.clock() - t0, 1), errs, proc.returncode

    def run_case(self, case, port, deadline):
        gen = case.get("bs2") or self.p.get("bs2_case") or self.layer.gen(case["source"], case["seed"])
        case = dict(case, bs2=gen, holt_sha256=self.holt[1])
        rel = self.write_case(case)
        name = self.name_of(self.ncase)
        bs2case = plain_bs2_case(gen, name)
        env = {}
        if case["kind"] == "damaged-repo":
            env["BS2_REPO_BIND"] = "0"
        if case["kind"] == "failing-target":
            env.update(BS2_DST_ZRAM="1", BS2_DST_ZRAM_LIMIT=f"{int(case['limit_mib'])}M")
        rep1, k1, fired, w1, errs, rc1 = self.tier1(bs2case, name, port, env, case, deadline=deadline)
        rec = {"case": rel, "kind": case["kind"], "seed": case["seed"], "records": k1, "wall_s": w1, "fired": fired,
               "run1": {"loads": rep1["loads"], "result": rep1["result"], "verify_fails": rep1["verify_fails"][:5],
                        "zram_full": rep1["zram_full"], "exit": rc1}}
        rep2 = None
        if case["kind"] in RERUN and fired.get("fired"):
            left = os.path.join(k1, "dst-0.qcow2")
            if self.layer.exists(left):
                rn = self.name_of(self.ncase, rerun=True)
                rep2, k2, _, w2, errs2, rc2 = self.tier1(plain_bs2_case(gen, rn), rn, port,
                                                         dict(env, BS2_CHAIN_IN=left), case, inject=False,
                                                         deadline=deadline)
                errs.update({f"rerun:{s}": e for s, e in errs2.items()})
                rec["rerun"] = {"records": k2, "wall_s": w2, "loads": rep2["loads"], "result": rep2["result"],
                                "verify_fails": rep2["verify_fails"][:5], "exit": rc2}
            else:
                rec["rerun"] = {"skipped": f"no leftover disk {left} (a one-disk source only)"}
        v, fs = judge(case, rep1, rep2, fired, rel, errs)
        rec.update(verdict=v, findings=len(fs), case_wall_s=round(w1 + (rec.get("rerun") or {}).get("wall_s", 0), 1))
        self.add_findings(fs)
        self.summary["cases"].append(rec)
        write_json(os.path.join(self.keep, "loadkill.json"), self.summary)
        return rec

    def cases(self):
        if self.p.get("cases"):
            yield from self.p["cases"]
            return
        seed = int(self.p.get("seed", self.job.get("seed") or int(hashlib.sha256(self.job["job"].encode())
                                                                  .hexdigest()[:8], 16)))
        for k in range(int(self.p.get("max_cases", 10 ** 6))):
            yield gen_case(self.job["target"], seed + k, self.job.get("guest") or jobs.RESCUER_SOURCE,
                           self.p.get("stages"))

    def run(self):
        wall = float(os.environ.get("OG2_WALL_S") or self.job.get("wall_s") or 3600)
        end = self.clock() + wall
        release = None
        try:
            if not self.holt:
                self.holt = FG.plain_holt(self.tree, self.job)
            self.summary["holt"] = {"path": self.holt[0], "sha256": self.holt[1]}
            port, release = self.layer.claim_port()
            self.summary["port"] = port
            for c in self.cases():
                if end - self.clock() < float(self.p.get("case_min_s", CASE_MIN_S)):
                    break
                self.run_case(c, port, end - 300)
        except (FG.Harness, Og2Error) as e:
            self.summary["harness"] = str(e)
        finally:
            if release:
                release()
            self.summary["end"] = utc_now()
            walls = [c["case_wall_s"] for c in self.summary["cases"] if c.get("case_wall_s") is not None]
            self.summary["case_time_s"] = {"n": len(walls), "mean": round(sum(walls) / len(walls), 1) if walls else None,
                                           "max": max(walls) if walls else None}
            write_json(os.path.join(self.keep, "loadkill.json"), self.summary)
        if self.summary["harness"]:
            print(f"HARNESS: {self.summary['harness']}", file=sys.stderr, flush=True)
            return 3
        self.say(f"{len(self.summary['cases'])} case(s), {self.nfind} finding(s); case time "
                 f"{self.summary['case_time_s']}")
        return 0


def handler_main():
    """og2-host's handler for the rescuer class's load.* targets and replay.vm."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    keep, ram, tree = os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ.get("OG2_TREE") or ""
    if job.get("target") == "replay.vm":
        from . import faultcase
        return faultcase.host_vm_replay(job, keep, ram, tree)
    if job.get("target") not in TARGETS:
        print(f"HARNESS: rescuer: og2-loadkill has no target {job.get('target')!r} ({', '.join(TARGETS)}, replay.vm)",
              file=sys.stderr)
        return 3
    return Runner(job, keep, ram, tree).run()
