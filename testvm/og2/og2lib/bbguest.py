"""S4b `[bb]` in the fault guest (ottergrind2.md §4.4 "S4b"; OG2-8): the faultguest class's bb.* targets
(bb.eio, bb.flaky-errors, bb.flaky-drops, bb.power-cut) on OG2-7's runner (faultguest.Runner: the pin,
the `--snapshot` boot through console-boot.py, scratch disks, the du+fd+df watch, the cleanup and its
accounting).  No bko-holt here: the guest gets the job's tools (by their job JSON paths; a wrapper
plant's wrapper rewritten to run the real tool's guest copy), bbtool.py, trees.py and fsmeta.py in
/root/og2/, their sha256 checked there.

The cases are bbfault.run_case's on a bbfault.DmEnv whose shell is ssh to the guest as root: dm
linear maps og2-RUN-JOB-{repo,src,tgt,dst} over scratch disks 0-3, filesystems mounted under
/root/og2/mnt (what faults.cleanup_script unmounts and removes), the faults as dm tables (faults.py:
`error` segments, dm-flakey error_writes and drop_writes) swapped in under the mounted fs; the power
cut is QMP `quit` at a drawn time while the tool runs in the background, then a fresh `--snapshot`
boot with the same scratch disks (snapshot=off keeps them), the tools copied in again and the maps
and mounts made again (no mkfs), then the checks.  A dm target the guest lacks (dm-flakey) drops
its cases (the job ends 0 and says so, no finding).  Committed S4b cases of the job's target
(params.replay_cases, rm.WorkHook's) replay first, a KEEP/replay.jsonl row a SIG.

Exit: 0 ran (findings or not), 3 HARNESS (faultguest.json and stderr say why).
"""

import os
import shlex
import sys
import time

from . import Og2Error, file_sha256, write_json
from . import bbfault as BF
from . import bbtool as B
from . import faultguest as FG
from . import faults as F
from . import parity as P

GUEST_BASE = "/root/og2"
COPY = ("bbtool.py", "trees.py")


class Runner(FG.Runner):
    """faultguest.Runner for the bb.* targets: the same boot, watch and end; S4b's cases."""

    def __init__(self, job, keep, ram, tree, layer=None, clock=time.time, sleep=time.sleep):
        super().__init__(job, keep, ram, tree, layer=layer, clock=clock, sleep=sleep, holt=("", ""))
        self.guest_tools = {}
        self.env = None

    def copy_in(self):
        """The tools, bbtool.py, trees.py and fsmeta.py into /root/og2/, sha256 checked there.  A wrapper
        plant: the real tool as tools/real-TOOL and the wrapper with that guest path in place of the
        host's (the wrapper runs no PATH lookup, §10)."""
        files = {}
        for k, v in sorted((self.job.get("tools") or {}).items()):
            real = (self.job.get("plant_real") or {}).get(k)
            if real:
                files[f"tools/real-{k}"] = real
                with open(v, encoding="utf-8") as f:
                    text = f.read()
                gw = os.path.join(self.ram, f"guest-{k}-wrapper.sh")
                with open(gw, "w", encoding="utf-8") as f:
                    f.write(text.replace(shlex.quote(real), shlex.quote(f"{GUEST_BASE}/tools/real-{k}")))
                files[f"tools/{k}"] = gw
            else:
                files[f"tools/{k}"] = v
            self.guest_tools[k] = f"{GUEST_BASE}/tools/{k}"
        for n in COPY:
            files[n] = os.path.join(os.path.dirname(os.path.abspath(__file__)), n)
        files["fsmeta.py"] = os.path.join(self.tree, "testvm", "compare", "fsmeta.py")
        self.ssh(f"mkdir -p {GUEST_BASE}/tools {GUEST_BASE}/mnt", timeout=60)
        want = {}
        for name, src in files.items():
            if not os.path.isfile(src):
                raise FG.Harness(f"{src}: not there to copy in")
            if self.layer.scp(src, f"{GUEST_BASE}/{name}"):
                raise FG.Harness(f"scp {src} into the guest failed")
            want[name] = file_sha256(src)
        for k in list(files):
            if os.path.basename(files[k]).startswith("guest-") and files[k].startswith(self.ram):
                os.remove(files[k])
        rc, out, _ = self.ssh(f"cd {GUEST_BASE} && chmod 755 tools/* && sha256sum " +
                              " ".join(shlex.quote(n) for n in sorted(want)), timeout=120)
        got = {ln.split()[1]: ln.split()[0] for ln in out.splitlines() if len(ln.split()) == 2}
        bad = [n for n, s in want.items() if got.get(n) != s]
        if rc or bad:
            raise FG.Harness(f"sha256 in the guest differs for {', '.join(bad) or 'everything'}")
        self.ssh(f"umask 077; cat >{GUEST_BASE}/key", stdin=B.KEY_TEXT, timeout=60)
        self.summary["copied"] = {f"{GUEST_BASE}/{n}": s for n, s in sorted(want.items())}

    def reboot(self):
        """The power cut's second half: QMP quit, then the same boot line again (the scratch disks
        are snapshot=off: they keep what reached them), the tools again."""
        self.layer.qmp_quit(self.sock)
        try:
            self.proc.wait(timeout=120)
        except Exception:                                   # noqa: BLE001 - our own child
            self.proc.kill()
            self.proc.wait(timeout=30)
        self.up = False
        argv = self.summary["boot"]["argv"]
        self.proc = self.layer.popen(argv, {"TMPDIR": self.ram, "SSH_PORT": str(self.summary["boot"]["port"])},
                                     os.path.join(self.ram, "artifacts", "boot.log"))
        from .hostrun import add_pid
        add_pid(self.keep, self.proc.pid, "proc")
        add_pid(self.keep, self.proc.pid, "qmp", self.sock)
        self.summary.setdefault("reboots", 0)
        self.summary["reboots"] += 1
        end = self.clock() + float(self.p.get("boot_s", FG.BOOT_S))
        while self.clock() < end:
            if self.watch and self.watch.tripped:
                raise FG.Harness(f"watch: {self.watch.tripped}")
            if self.proc.poll() is not None:
                raise FG.Harness(f"QEMU exited {self.proc.returncode} in the reboot after a power cut")
            if self.ssh("true", timeout=15)[0] == 0:
                self.up = True
                self.copy_in()
                return
            self.sleep(2)
        raise FG.Harness(f"{FG.GUEST} deaf to ssh after the power cut's reboot (serial log kept)")

    def make_env(self):
        def sh(cmd, stdin=None, timeout=600):
            return self.ssh(cmd, stdin=stdin, timeout=timeout)
        devs = {role: F.scratch_dev(i) for i, role in enumerate(BF.ROLES)}
        return BF.DmEnv(sh, devs, self.run_id, self.job_id, self.guest_tools, base=GUEST_BASE, reboot=self.reboot)

    def run(self):
        wall = float(os.environ.get("OG2_WALL_S") or self.job.get("wall_s") or 3600)
        stop_at = self.clock() + wall - float(self.p.get("margin_s", FG.MARGIN_S))
        target = self.job.get("target")
        bb = {"cases": [], "dropped": None}
        try:
            if target not in BF.GUEST_TARGETS:
                raise FG.Harness(f"target {target!r}: one of {', '.join(BF.GUEST_TARGETS)}")
            P.check_tools(self.job.get("tools"))
            self.summary["pin"] = FG.check_pin(self.run_id, FG.guest_dir(self.p.get("guest") or FG.GUEST),
                                               self.p.get("pin"))
            if int(self.p.get("scratch_n", F.SCRATCH_N)) < len(BF.ROLES):
                raise FG.Harness(f"S4b needs {len(BF.ROLES)} scratch disks")
            self.boot()
            self.copy_in()
            kinds, fs = self.probe_guest()
            if target.startswith("bb.flaky") and "flakey" not in kinds:
                bb["dropped"] = "dm-flakey is missing in the guest: its cases are dropped (no vm-update, §12)"
                self.say(bb["dropped"])
                return self._end(bb)
            fs_ok = [f for f in BF.FSES if f in fs or (f == "btrfs" and "mkfs.btrfs" in self.summary["guest"]["tools"])]
            env = self.env = self.make_env()
            versions = BF.versions_of(env)
            rows = B.load_accept()
            bb["versions"] = versions
            if self.p.get("replay_cases"):
                BF.replay_rows(self.job, self.keep, env, self.p["replay_cases"], versions, rows, self.say)
            seed = int(self.p.get("seed", self.job.get("seed") or 0))
            ncases = self.p.get("cases_n")

            def cases():
                for k in range(10 ** 6):
                    if ncases is not None and k >= int(ncases):
                        return
                    if self.watch and self.watch.tripped:
                        raise FG.Harness(f"watch: {self.watch.tripped}")
                    yield BF.gen_case(target, seed + k, self.p, fs_ok=fs_ok or BF.FSES)
            BF.case_loop(self.job, self.keep, env, cases(), stop_at, self.clock, self.say, bb, rows, versions)
            if bb["cases"] and all(c["verdict"] == "setup-failed" for c in bb["cases"]):
                raise FG.Harness(f"every case failed before its fault ({bb['cases'][0].get('why')})")
            if self.watch and self.watch.tripped:
                raise FG.Harness(f"watch: {self.watch.tripped}")
        except (FG.Harness, P.Harness, Og2Error) as e:
            self.summary["harness"] = str(e)
        return self._end(bb)

    def _end(self, bb):
        try:
            self.finish()
        finally:
            self.summary["bb"] = bb
            self.findings = sum(c.get("findings") or 0 for c in bb["cases"])
            write_json(os.path.join(self.keep, "faultguest.json"), self.summary)
        if not self.summary["harness"] and (self.summary["left"] or self.summary.get("qemu_left")
                                            or self.summary.get("scratch_left")):
            self.summary["harness"] = (f"cleanup left dm/md/vg {self.summary['left']}, QEMU "
                                       f"{self.summary.get('qemu_left')}, scratch {self.summary.get('scratch_left')}")
            write_json(os.path.join(self.keep, "faultguest.json"), self.summary)
        if self.summary["harness"]:
            print(f"HARNESS: {self.summary['harness']}", file=sys.stderr, flush=True)
            return 3
        self.say(f"{len(bb['cases'])} S4b case(s), {self.findings} finding(s)")
        return 0


def handler_main():
    """og2-host's handler for a faultguest bb.* job (hostrun's environment)."""
    from . import read_json
    job = read_json(os.environ["OG2_JOB"]) or {}
    return Runner(job, os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ.get("OG2_TREE") or "").run()
