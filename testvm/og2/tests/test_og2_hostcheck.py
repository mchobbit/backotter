"""OG2-1: host-check (og2lib/hostcheck.py, testvm/og2/host-check) with a fake ssh runner and a fake
QEMU layer: the probe's parsing, PASS/WARN/FAIL, the sources a host passed, HOST.json and
fault-guest.json, the exit codes, preflight-og2 reading what host-check wrote.  No host, no VM."""

import importlib.machinery
import importlib.util
import json
import os
import time
import unittest
from unittest import mock

import og2test
from og2lib import hostcheck as HC
from og2lib import faults as F
from og2lib import lanes as L
from og2lib import read_json, sha256_hex, utc_now

GiB = 1 << 30


def load(name, file):
    loader = importlib.machinery.SourceFileLoader(name, os.path.join(og2test.OG2_DIR, file))
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(m)
    return m


CLI = load("og2_host_check", "host-check")


def probe_out(**over):
    """A host's probe output, green unless OVER replaces a section: name -> (rc, text) or None (left out)."""
    secs = {
        "toolchains": (0, "nightly-2026-10-31-x86_64-unknown-linux-gnu\n1.85-x86_64-unknown-linux-gnu\n"
                          "1.94.1-x86_64-unknown-linux-gnu (active, default)\n"),
        "comp-nightly": (0, "cargo-x86_64-unknown-linux-gnu\nllvm-tools-x86_64-unknown-linux-gnu\n"
                            "miri-x86_64-unknown-linux-gnu\nrust-src\nrustc-x86_64-unknown-linux-gnu\n"),
        "comp-stable": (0, "cargo-x86_64-unknown-linux-gnu\nrust-src\n"),
        "cargo-fuzz": (0, "cargo-fuzz 0.13.2\n"),
        "cargo-mutants": (0, "cargo-mutants 27.1.0\n"),
        "fuzz-vendor": (0, "/bkoscratch/og2/vendor/fuzz-0123456789abcdef\n@@entries 7\n"),
        "go": (0, "go version go1.26.10 linux/amd64\n"),
        "gomod": (0, "3\n"),
        "ports": (0, "LISTEN 0      128      0.0.0.0:22    0.0.0.0:*\n"
                     "LISTEN 0      5      127.0.0.1:39445 0.0.0.0:*\nLISTEN 0      128         [::]:22       [::]:*\n"),
        "sudo": (0, ""),
        "bko-ram": (0, "32212254720 32044265472\nwritable\n"),
        "kernel": (0, "7.2.12+deb13-amd64\n"),
    }
    secs.update(over)
    out = []
    for k, v in secs.items():
        if v is None:
            continue
        out.append(f"@@sec {k}\n{v[1]}@@rc {v[0]}\n")
    return "".join(out) + "@@done\n"


class ProbeRemote(og2test.FakeRemote):
    def __init__(self, outs=None, rc=None, **kw):
        super().__init__(**kw)
        self.outs = outs or {}
        self.rcs = rc or {}

    def run(self, host, cmd, input=None):
        self.calls.append(("run", host, cmd, input))
        if cmd == "bash -s":
            return self.rcs.get(host, 0), self.outs.get(host, probe_out()), ""
        return 0, "", ""


def green_fg(**over):
    r = {"t": utc_now(), "host": "cinqcent", "ok": True, "fails": [], "dm_targets": ["delay", "dust", "error",
         "flakey", "linear"], "dm_dropped": [], "tmpfile_kind": "unlinked", "overlay_bytes": 300 << 20}
    r.update(over)
    return r


class Parsing(unittest.TestCase):
    def test_sections_and_their_exits(self):
        s = HC.parse_sections(probe_out(sudo=(1, "sudo: a password is required\n")))
        self.assertEqual(s["sudo"], (1, ["sudo: a password is required"]))
        self.assertEqual(s["cargo-fuzz"], (0, ["cargo-fuzz 0.13.2"]))

    def test_an_unfinished_probe_is_harness(self):
        with self.assertRaises(HC.HarnessError):
            HC.parse_sections(probe_out().replace("@@done\n", ""))

    def test_components_drop_the_triple(self):
        self.assertEqual(HC.components(["llvm-tools-x86_64-unknown-linux-gnu", "miri-preview-x86_64-unknown-linux-gnu",
                                        "rust-src", "rust-std-aarch64-unknown-linux-musl"]),
                         {"llvm-tools", "miri", "rust-src", "rust-std"})

    def test_ports_listening_in_the_range(self):
        lines = ["LISTEN 0 128 0.0.0.0:22 0.0.0.0:*", "LISTEN 0 5 127.0.0.1:3601 0.0.0.0:*",
                 "LISTEN 0 5 [::]:3619 [::]:*", "LISTEN 0 5 *:3620 *:*", "LISTEN 0 5 [::1]:3599 [::]:*", "junk"]
        self.assertEqual(HC.listening(lines), [3601, 3619])

    def test_the_probe_installs_nothing(self):
        s = HC.probe_script()
        self.assertIn("RUSTUP_AUTO_INSTALL=0", s)
        self.assertIn("have_tc nightly-2026-10-31", s)
        for bad in ("rustup toolchain install", "component add", "cargo install", "pkill", "kill ", "rm "):
            self.assertNotIn(bad, s)


class Judge(og2test.Og2Case):
    def judge(self, host, fg=None, **over):
        checks, ver = HC.judge(host, HC.parse_sections(probe_out(**over)), fg)
        return {c["check"]: c for c in checks}, ver, checks

    def test_a_green_chopin(self):
        st, ver, checks = self.judge("chopin")
        self.assertTrue(all(c["status"] == "PASS" for c in checks), checks)
        for k in ("nightly", "nightly:llvm-tools", "nightly:miri", "nightly:rust-src", "stable", "cargo-fuzz",
                  "cargo-mutants", "fuzz-vendor", "go", "gomod", "ports", "sudo", "bko-ram", "kernel"):
            self.assertIn(k, st)
        self.assertNotIn("fault-guest", st)                   # §7.1: never chopin
        self.assertEqual(ver["cargo-fuzz"], "0.13.2")
        self.assertEqual(ver["cargo-mutants"], "27.1.0")
        self.assertEqual(ver["bko_ram_bytes"], 32212254720)
        self.assertEqual(ver["kernel"], "7.2.12+deb13-amd64")
        self.assertTrue(ver["go"].startswith("go version go1.26.10"))
        items, classes, withheld = HC.sources("chopin", checks)
        self.assertEqual(items, ["S1", "S2", "S6", "RM"])
        self.assertEqual(withheld, {})

    def test_small_hosts_need_no_miri_but_the_fault_guest(self):
        st, _, checks = self.judge("copland")
        self.assertNotIn("nightly:miri", st)
        self.assertEqual(st["fault-guest"]["status"], "WARN")
        items, classes, withheld = HC.sources("copland", checks)
        self.assertNotIn("faultguest", classes)
        for i in ("S4a", "S4bbb", "RMvm"):
            self.assertIn(i, withheld)
            self.assertNotIn(i, items)
        self.assertIn("S5", items)
        st, _, checks = self.judge("copland", green_fg())
        self.assertEqual(st["fault-guest"]["status"], "PASS")
        items, classes, withheld = HC.sources("copland", checks)
        self.assertEqual(items, ["S1", "S2", "S2bb", "S3bb", "S4a", "S4bbb", "S5", "S6", "RM", "RMvm"])

    def test_an_old_or_red_fault_guest_is_withheld_not_failed(self):
        old = green_fg(t=utc_now(time.time() - 8 * 86400))
        st, _, _ = self.judge("cinqcent", old)
        self.assertEqual(st["fault-guest"]["status"], "WARN")
        st, _, _ = self.judge("cinqcent", green_fg(ok=False, fails=["dm targets missing: error"]))
        self.assertEqual(st["fault-guest"]["status"], "WARN")
        self.assertIn("dm targets missing", st["fault-guest"]["detail"])

    def test_gomod_missing_is_a_warn_that_drops_s3(self):
        st, _, checks = self.judge("czerny", green_fg(), gomod=(1, "no /bkoscratch/og2/cache/gomod\n"))
        self.assertEqual(st["gomod"]["status"], "WARN")
        rec = HC.record("czerny", checks, {})
        self.assertTrue(rec["ok"])
        self.assertNotIn("S3bb", rec["sources"])
        self.assertEqual(rec["withheld"], {"S3bb": ["guest needs gomod"]})

    def test_fails(self):
        st, _, checks = self.judge(
            "cinqcent", green_fg(),
            **{"comp-nightly": (0, "llvm-tools-x86_64-unknown-linux-gnu\n"),
               "cargo-mutants": (101, "error: no such command: `mutants`\n"),
               "fuzz-vendor": (0, "/bkoscratch/og2/vendor/fuzz-x\n@@entries 0\n"),
               "ports": (0, "LISTEN 0 5 127.0.0.1:3605 0.0.0.0:*\n"),
               "bko-ram": (0, "100 50\nnot-writable\n")})
        for k in ("nightly:miri", "nightly:rust-src", "cargo-mutants", "fuzz-vendor", "ports", "bko-ram"):
            self.assertEqual(st[k]["status"], "FAIL", k)
        self.assertIn("3605", st["ports"]["detail"])
        self.assertIn("empty", st["fuzz-vendor"]["detail"])
        rec = HC.record("cinqcent", checks, {})
        self.assertFalse(rec["ok"])
        self.assertNotIn("S1", rec["sources"])
        self.assertNotIn("S4a", rec["sources"])            # ports, bko-ram
        self.assertEqual(len(rec["fails"]), 6)

    def test_missing_toolchains_and_vendor_dir(self):
        st, _, _ = self.judge("clementi", None, toolchains=(0, "1.94.1-x86_64-unknown-linux-gnu\n"),
                              **{"cargo-fuzz": (1, "no toolchain nightly-2026-10-31\n"),
                                 "fuzz-vendor": (1, "og2-fuzz: no /x/Cargo.lock\n"),
                                 "go": (1, "no $HOME/sdk/go1.26.10/bin/go\n")})
        self.assertEqual(st["nightly"]["status"], "FAIL")
        self.assertEqual(st["stable"]["status"], "PASS")
        self.assertEqual(st["cargo-fuzz"]["status"], "FAIL")
        self.assertIn("Cargo.lock", st["fuzz-vendor"]["detail"])
        self.assertEqual(st["go"]["status"], "FAIL")
        st, _, _ = self.judge("clementi", None, **{"fuzz-vendor": (0, "/v/fuzz-x\n@@entries -1\n")})
        self.assertIn("not there", st["fuzz-vendor"]["detail"])


class Cli(og2test.Og2Case):
    def run_cli(self, argv, remote):
        import contextlib
        import io
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = CLI.main(argv, remote=remote)
        return rc, out.getvalue(), err.getvalue()

    def test_all_green_writes_each_host_and_exits_0(self):
        HC.write_json(HC.fault_guest_json(), green_fg())
        r = ProbeRemote()
        rc, out, _ = self.run_cli([], r)
        self.assertEqual(rc, 0, out)
        self.assertEqual([c[1] for c in r.calls], list(L.GRIND_HOSTS))
        for h in ("chopin", "cinqcent", "copland", "cage", "czerny", "clementi"):
            rec = read_json(os.path.join(self.root, "host-check", f"{h}.json"))
            self.assertTrue(rec["ok"], h)
            self.assertEqual(set(rec), {"t", "host", "ok", "fails", "warns", "checks", "sources", "classes",
                                        "withheld", "versions"})
            self.assertEqual(rec["fails"], [])
            self.assertIn("S1", rec["sources"])
        self.assertFalse([f for f in os.listdir(os.path.join(self.root, "host-check")) if ".tmp-" in f])
        self.assertIn("PASS cinqcent  fault-guest", out)
        # preflight-og2 reads them green
        pf = load("og2_preflight_hc", "preflight-og2")
        pf.results.clear()
        pf.check_host_check(mock.Mock(hosts=["chopin", "clementi"]))
        self.assertEqual([x["status"] for x in pf.results], ["PASS", "PASS"])

    def test_a_fail_exits_1_and_preflight_sees_it(self):
        r = ProbeRemote(outs={"cage": probe_out(sudo=(1, "sudo: a password is required\n"))})
        rc, out, _ = self.run_cli(["--hosts", "cage,chopin", "--json"], r)
        self.assertEqual(rc, 1)
        recs = json.loads(out)
        self.assertEqual([x["host"] for x in recs], ["cage", "chopin"])
        self.assertFalse(recs[0]["ok"])
        self.assertTrue(recs[1]["ok"])
        self.assertTrue(any(f.startswith("sudo:") for f in recs[0]["fails"]))
        pf = load("og2_preflight_hc2", "preflight-og2")
        pf.results.clear()
        pf.check_host_check(mock.Mock(hosts=["cage"]))
        self.assertEqual(pf.results[0]["status"], "FAIL")
        self.assertIn("sudo", pf.results[0]["detail"])

    def test_ssh_failure_exits_3_and_writes_a_red_record(self):
        r = ProbeRemote(outs={"czerny": ""}, rc={"czerny": 255})
        rc, out, _ = self.run_cli(["--hosts", "czerny,chopin"], r)
        self.assertEqual(rc, 3)
        rec = read_json(os.path.join(self.root, "host-check", "czerny.json"))
        self.assertFalse(rec["ok"])
        self.assertTrue(rec["fails"][0].startswith("harness: ssh exit 255"))

    def test_bad_usage_exits_2(self):
        self.assertEqual(self.run_cli(["--nope"], ProbeRemote())[0], 2)
        self.assertEqual(self.run_cli(["--hosts", ","], ProbeRemote())[0], 2)
        self.assertEqual(self.run_cli(["fault-guest"], ProbeRemote())[0], 2)
        self.assertEqual(self.run_cli(["fault-guest", "chopin"], ProbeRemote())[0], 2)
        self.assertEqual(self.run_cli(["fault-guest", "bigfoot"], ProbeRemote())[0], 2)


# --- fault-guest: the controller's side ---------------------------------------------------------------

class FgRemote(og2test.FakeRemote):
    def __init__(self, result=None, exit_code="0", polls_before=1, ready=True):
        super().__init__()
        self.result, self.exit_code, self.polls_before, self.ready = result, exit_code, polls_before, ready
        self.polls = 0

    def run(self, host, cmd, input=None):
        self.calls.append(("run", host, cmd))
        if cmd.startswith("test -x"):
            return (0, "ready\n", "") if self.ready else (1, "", "")
        if cmd.startswith("cat "):
            self.polls += 1
            if self.polls <= self.polls_before:
                return 0, "@@\n", ""
            return 0, f"{self.exit_code}\n@@\n{json.dumps(self.result) if self.result else ''}", ""
        if cmd.startswith("tail"):
            return 0, "Traceback: boom\n", ""
        return 1, "", "?"


class FaultGuestController(og2test.Og2Case):
    def go(self, remote, **kw):
        t = [1000.0]
        return HC.fault_guest("cinqcent", remote, clock=lambda: t[0], sleep=lambda s: t.__setitem__(0, t[0] + s),
                              say=lambda m: None, **kw)

    def test_start_poll_and_write(self):
        r = FgRemote(result={"t": utc_now(), "ok": True, "fails": [], "dm_targets": ["error"]})
        rc, rec = self.go(r, holt="/home/m/bin/bko holt")
        self.assertEqual(rc, 0)
        start = [c for c in r.calls if c[0] == "start"][0]
        cmd = start[2]
        self.assertIn("WEAR_TAG=og2:og2-1:faultguest ./cmp-run.sh --reserve 5 3 python3", cmd)
        self.assertIn("fault-guest-here --out /bkoscratch/og2/host-check/fault-guest-", cmd)
        self.assertIn("--holt '/home/m/bin/bko holt'", cmd)
        self.assertRegex(start[3], r"^/bkoscratch/og2/host-check/fault-guest-\d{8}T\d{6}Z/log$")   # (one dir a run, the janitor's unit)
        self.assertIn(f"--out {os.path.dirname(start[3])}/result.json ", cmd)
        on_disk = read_json(HC.fault_guest_json())
        self.assertEqual(on_disk["host"], "cinqcent")
        self.assertEqual(on_disk["exit"], 0)
        self.assertEqual(r.polls, 2)

    def test_a_dropped_ssh_start_that_landed_is_waited_for(self):
        for answer in ("og2-landed\n", "og2-not-landed\n", ""):
            r = FgRemote(result={"t": utc_now(), "ok": True, "fails": []})
            r.start_rc = 124
            real = r.run
            r.run = lambda h, c, input=None: (0, answer, "") if "og2-landed" in c else real(h, c, input)
            if answer == "og2-landed\n":
                self.assertEqual(self.go(r)[0], 0)
            else:
                with self.assertRaisesRegex(HC.HarnessError, "may run there all the same"):
                    self.go(r)

    def test_red_harness_and_timeouts(self):
        rc, rec = self.go(FgRemote(result={"t": utc_now(), "ok": False, "fails": ["x"]}, exit_code="1"))
        self.assertEqual(rc, 1)
        rc, rec = self.go(FgRemote(result={"t": utc_now(), "ok": False, "fails": ["harness: y"], "harness": "y"},
                                   exit_code="3"))
        self.assertEqual(rc, 3)
        with self.assertRaises(HC.HarnessError) as e:
            self.go(FgRemote(polls_before=10 ** 6), wait_s=120, poll_s=30)
        self.assertIn("nothing was stopped", str(e.exception))
        with self.assertRaises(HC.HarnessError):
            self.go(FgRemote(result=None, exit_code="1"))
        r = FgRemote(ready=False)
        with self.assertRaises(HC.HarnessError):
            self.go(r)
        self.assertFalse([c for c in r.calls if c[0] == "start"])      # not synced: nothing started


# --- fault-guest: the host's side over a fake QEMU layer -----------------------------------------------

class FakeProc:
    pid = 2 ** 22 + 17

    def __init__(self):
        self.alive, self.returncode = True, None

    def poll(self):
        return None if self.alive else 0

    def wait(self, timeout=None):
        self.alive, self.returncode = False, 0
        return 0

    def kill(self):
        self.alive = False


class FakeQemu:
    """Two boots; the write lands in the scratch file, the second boot reads it from there."""

    def __init__(self, ram, proc_dir, targets="error\nlinear\nflakey\ndust\ndelay\n", corrupt=False, touch=None):
        self.ram, self.proc_dir, self.targets, self.corrupt, self.touch = ram, proc_dir, targets, corrupt, touch
        self.key = self.port = None
        self.boots, self.quits, self.released, self.cmds = 0, [], [], []
        self.proc = None

    def claim_port(self):
        self.port = 3600 + self.boots
        return self.port, lambda p=self.port: self.released.append(p)

    def popen(self, argv, env, log):
        self.argv, self.env = argv, env
        self.boots += 1
        self.proc = FakeProc()
        fd = os.path.join(self.proc_dir, "4242", "fd")
        os.makedirs(fd, exist_ok=True)
        tmp = os.path.join(self.ram, "vl.abc123")
        with open(tmp, "wb") as f:
            f.write(b"x" * 8192)
        for n, tgt in (("3", tmp), ("4", os.path.join(self.ram, "scratch0.raw")), ("5", "/dev/null")):
            p = os.path.join(fd, n)
            if os.path.lexists(p):
                os.remove(p)
            os.symlink(tgt, p)
        return self.proc

    def ssh(self, cmd, stdin=None, timeout=600):
        self.cmds.append((cmd, stdin))
        if cmd == "true":
            return 0, "", ""
        if cmd == "bash -s" and stdin == HC.GUEST_PROBE:
            return 0, ("@@sec modprobe\n@@rc 0\n@@sec targets\n" + self.targets + "@@rc 0\n"
                       "@@sec lvm\n  LVM version:     2.03.31(2) (2025-02-27)\n@@rc 0\n"
                       "@@sec mdadm\nmdadm - v4.4 - 2024-11-07\n@@rc 0\n@@sec python3\nPython 3.13.5\n@@rc 0\n"
                       "@@done\n"), ""
        if cmd == "bash -s" and "OG2-CLEAN-DONE" in (stdin or ""):
            return 0, "OG2-CLEAN-DONE\n", ""
        scratch = F.scratch_paths(self.ram)[-1]
        if "yes " in cmd:                                     # the pattern write
            stamp = cmd.split("og2-1 scratch pattern ")[1].split("'")[0]
            data = HC.pattern(stamp)
            with open(scratch, "r+b") as f:
                f.write(data)
            if self.touch:
                os.utime(self.touch, (1, 1))
            return 0, sha256_hex(data) + "  -\n", ""
        if cmd.startswith("D=$(readlink"):                     # the read back
            with open(scratch, "rb") as f:
                data = f.read(HC.PAT_BYTES)
            if self.corrupt:
                data = b"\0" + data[1:]
            return 0, sha256_hex(data) + "  -\n", ""
        return 1, "", f"fake: no {cmd!r}"

    def scp(self, src, dst, timeout=300):
        return 0

    def qmp_quit(self, sock):
        self.quits.append(sock)
        if self.proc:
            self.proc.alive = False
        return True

    def qemu_pid(self, sock):
        return 4242 if self.proc and self.proc.alive else None

    def sample(self, ram, pid):
        return 0, 0, 8 * GiB


class FaultGuestHost(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        vms = os.path.join(self.tmp, "vms")
        g = os.path.join(vms, "debian13-stack")
        os.makedirs(os.path.join(self.tmp, "store", "objects"))
        for n in ("aaa", "bbb"):
            with open(os.path.join(self.tmp, "store", "objects", n), "w") as f:
                f.write(n)
        os.makedirs(g)
        os.symlink(os.path.join(self.tmp, "store", "objects", "aaa"), os.path.join(g, "debian13-stack.qcow2"))
        os.symlink(os.path.join(self.tmp, "store", "objects", "bbb"), os.path.join(g, "debian13-stack-b.qcow2"))
        with open(os.path.join(g, "vm-run-options"), "w") as f:
            f.write("--uefi --disk debian13-stack-b.qcow2\n")
        p = mock.patch.dict(os.environ, {"OG2_VMS": vms})
        p.start()
        self.addCleanup(p.stop)
        self.jr = os.path.join(self.ram, HC.FG_RAM_NAME)
        self.procdir = os.path.join(self.tmp, "proc")
        self.out = os.path.join(self.tmp, "out", "fg.json")

    def run_here(self, layer, **kw):
        rc = HC.host_fault_guest(self.out, og2test.REPO, layer=layer, ram=self.jr, sleep=lambda s: None,
                                 proc=self.procdir, stamp="20261221T000000Z", say=lambda m: None, **kw)
        return rc, read_json(self.out)

    def test_two_boots_the_scratch_kept_and_everything_cleaned(self):
        q = FakeQemu(self.jr, self.procdir)
        host_root = os.environ["OG2_HOST_ROOT"]
        rc, rec = self.run_here(q)
        self.assertEqual(rc, 0, rec["fails"])
        self.assertTrue(rec["ok"])
        self.assertEqual(q.boots, 2)
        self.assertEqual(len(rec["boots"]), 2)
        self.assertEqual(q.released, [3600, 3601])          # each boot's port given back
        self.assertEqual(len(q.quits), 2)
        self.assertIn("--snapshot", q.argv)
        self.assertTrue(q.argv[1].endswith("testvm/console-boot.py"))
        self.assertEqual(q.env["TMPDIR"], self.jr)
        self.assertIn("snapshot=off", " ".join(q.argv))
        self.assertEqual(rec["dm_targets"], ["delay", "dust", "error", "flakey", "linear"])
        self.assertEqual(rec["dm_dropped"], [])
        self.assertTrue(rec["lvm"].startswith("LVM version"))
        self.assertTrue(rec["scratch"]["persisted"])
        self.assertEqual(rec["scratch"]["sha256"], rec["scratch"]["readback_sha256"])
        self.assertEqual(rec["tmpfile_kind"], "linked")
        self.assertEqual([x["path"] for x in rec["tmpfile"]["files"]], [os.path.join(self.jr, "vl.abc123")])
        self.assertEqual(rec["overlay_bytes"], rec["overlay"]["after_boot"]["bytes"])
        self.assertTrue(rec["dump_case"].startswith("skipped: no --holt"))
        self.assertTrue(rec["pin"]["unchanged"])
        self.assertTrue(rec["image"]["unchanged"])
        self.assertEqual(rec["pin"]["object"], "aaa")
        self.assertFalse(os.path.exists(self.jr))
        self.assertFalse(rec["ram_left"])
        self.assertIsNone(rec["qemu_left"])
        self.assertEqual(rec["scratch_left"], [])
        self.assertEqual(os.environ["OG2_HOST_ROOT"], host_root)     # restored
        self.assertFalse(os.path.exists(os.path.join(host_root, "runs", HC.FG_RUN)))   # the pin lived in RAM

    def test_a_lost_pattern_or_a_written_image_fails(self):
        rc, rec = self.run_here(FakeQemu(self.jr, self.procdir, corrupt=True))
        self.assertEqual(rc, 1)
        self.assertFalse(rec["scratch"]["persisted"])
        self.assertFalse(os.path.exists(self.jr))
        rc, rec = self.run_here(FakeQemu(self.jr, self.procdir,
                                         touch=os.path.join(self.tmp, "store", "objects", "bbb")))
        self.assertEqual(rc, 1)
        self.assertFalse(rec["image"]["unchanged"])

    def test_missing_module_targets_warn_missing_builtin_ones_fail(self):
        rc, rec = self.run_here(FakeQemu(self.jr, self.procdir, targets="error\nlinear\nflakey\n"))
        self.assertEqual(rc, 0, rec["fails"])
        self.assertEqual(rec["dm_dropped"], ["dust", "delay"])
        self.assertTrue(any("dust, delay" in w for w in rec["warns"]))
        rc, rec = self.run_here(FakeQemu(self.jr, self.procdir, targets="linear\nflakey\ndust\ndelay\n"))
        self.assertEqual(rc, 1)
        self.assertTrue(any("missing: error" in f for f in rec["fails"]))

    def test_a_leftover_ram_dir_or_no_guest_is_harness(self):
        os.makedirs(self.jr)
        rc, rec = self.run_here(FakeQemu(self.jr, self.procdir))
        self.assertEqual(rc, 3)
        self.assertTrue(os.path.isdir(self.jr))               # not ours: left alone
        os.rmdir(self.jr)
        with mock.patch.dict(os.environ, {"OG2_VMS": os.path.join(self.tmp, "none")}):
            rc, rec = self.run_here(FakeQemu(self.jr, self.procdir))
        self.assertEqual(rc, 3)
        self.assertIn("no guest image", rec["harness"])
        self.assertFalse(os.path.exists(self.jr))

    def test_tmpfile_kinds(self):
        fd = os.path.join(self.tmp, "p", "7", "fd")
        os.makedirs(fd)
        ram = "/mnt/bko-ram/og2-x"
        for n, t in (("3", f"{ram}/#1234 (deleted)"), ("4", f"{ram}/vl.Q1 (deleted)"), ("5", f"{ram}/scratch0.raw"),
                     ("6", "/memfd:x (deleted)"), ("7", f"{ram}/vl.Q2"), ("8", "socket:[1]")):
            os.symlink(t, os.path.join(fd, n))
        st = mock.Mock(st_blocks=8, st_size=4096)
        got = HC.tmpfile_report(7, ram, [f"{ram}/scratch0.raw"], proc=os.path.join(self.tmp, "p"),
                                stat=lambda p: st)
        self.assertEqual([(x["fd"], x["kind"], x["bytes"]) for x in got],
                         [("3", "O_TMPFILE", 4096), ("4", "unlinked", 4096), ("7", "linked", 4096)])


if __name__ == "__main__":
    unittest.main()
