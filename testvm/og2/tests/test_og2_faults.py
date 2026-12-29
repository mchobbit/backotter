"""OG2-7 (S4a): faults.py (dm tables, cases, guest scripts, the watch, scratch disks), dumporacle.py,
faultguest.py's runner and loadkill.py's with fake QEMU/QMP/ssh layers, faultcase.py's regress,
replay and VM sub-budget, the S4a plants and the wiring.  No host, no guest, no sudo."""

import base64
import gzip
import json
import os
import subprocess
import threading
import unittest
from unittest import mock

import og2test  # noqa: F401  (the import path)
from og2lib import faults as F
from og2lib import dumporacle as DO
from og2lib import faultguest as FG
from og2lib import loadkill as LK
from og2lib import faultcase as FC
from og2lib import findings as FI
from og2lib import hostrun as HR
from og2lib import jobs as J
from og2lib import plants as PL
from og2lib import regress as RG
from og2lib import rm as RM
from og2lib import sig as S

MiB = 1 << 20
GiB = 1 << 30


def bash_ok(text):
    r = subprocess.run(["bash", "-n"], input=text.encode(), capture_output=True)
    return r.returncode == 0, r.stderr.decode()


class Tables(og2test.Og2Case):
    def test_error_table_covers_the_device(self):
        t = F.table_error("/dev/vdb", 1000, 10, 5)
        self.assertEqual(t, ["0 10 linear /dev/vdb 0", "10 5 error", "15 985 linear /dev/vdb 15"])
        self.assertEqual(F.check_table(t, 1000), [])
        self.assertEqual(F.table_error("/dev/vdb", 100, 0, 500), ["0 100 error"])
        self.assertEqual(F.check_table(F.table_error("/dev/vdb", 100, 99, 1), 100), [])

    def test_check_table_sees_gaps_and_short_maps(self):
        self.assertTrue(F.check_table(["0 10 linear /d 0", "11 89 linear /d 11"], 100))
        self.assertTrue(F.check_table(["0 10 linear /d 0"], 100))
        self.assertTrue(F.check_table(["x"], 100))

    def test_every_drawn_fault_table_is_whole(self):
        sectors = F.SCRATCH_BYTES // F.SECTOR
        kinds = set()
        for seed in range(400):
            c = F.gen_case("dump.failing-disk", seed)
            lines, msgs = F.fault_table(c["fault"], "$D0", sectors)
            self.assertEqual(F.check_table(lines, sectors), [], c["fault"])
            kinds.add(c["fault"]["kind"])
            if c["fault"]["kind"] == "dust":
                self.assertEqual(msgs[-1], "enable")
                self.assertTrue(all(m.startswith("addbadblock ") for m in msgs[:-1]))
        self.assertEqual(kinds, set(F.FAULT_KINDS))

    def test_flakey_dust_delay(self):
        self.assertEqual(F.table_flakey("/d", 8, 1, 5), ["0 8 flakey /d 0 1 5"])
        self.assertEqual(F.table_flakey("/d", 8, 0, 5, "drop_writes"), ["0 8 flakey /d 0 0 5 1 drop_writes"])
        self.assertEqual(F.table_dust("/d", 8), ["0 8 dust /d 0 512"])
        self.assertEqual(F.dust_messages([5, 3, 5]), ["addbadblock 3", "addbadblock 5", "enable"])
        self.assertEqual(F.table_delay("/d", 8, 500), ["0 8 delay /d 0 500"])

    def test_kinds_follow_the_guests_targets(self):
        avail = F.available("linear  v1.4.0\nerror  v1.6.0\ndelay v1.2\n")
        self.assertEqual(F.usable_kinds(avail), ["error", "delay"])

    def test_names_are_the_jobs(self):
        self.assertTrue(F.dm_name("og2-x-c1", "faultguest-3", "f").startswith("og2-og2-x-c1-faultguest-3-"))
        long = F.dm_name("r" * 100, "j" * 100, "f")
        self.assertLessEqual(len(long), F.DM_NAME_MAX)
        self.assertTrue(long.startswith("og2-"))
        self.assertNotEqual(F.md_name("r", "a", 0), F.md_name("r", "b", 0))


class Cases(og2test.Og2Case):
    def test_cases_replay_from_the_seed(self):
        for t in F.TARGETS:
            self.assertEqual(F.gen_case(t, 9), F.gen_case(t, 9))
            json.dumps(F.gen_case(t, 9))
        with self.assertRaises(ValueError):
            F.gen_case("dump.nothing", 1)

    def test_stack_scenarios_and_p7(self):
        seen = {F.gen_case("dump.damaged-stack", s)["scenario"] for s in range(200)}
        self.assertEqual(seen, set(F.STACK_SCENARIOS))
        p7 = F.gen_case("prop.P7-mdlvm", 4)
        self.assertIn(p7["md"]["metadata"], F.MD_METADATA)
        self.assertIn(p7["lvm"]["extent_mib"], F.EXTENT_MIB)
        own = next(F.gen_case("dump.damaged-stack", s) for s in range(200)
                   if F.gen_case("dump.damaged-stack", s)["scenario"] == "own-md-fail")
        self.assertTrue(F.own_case(own))

    def test_scripts_parse_as_bash(self):
        for t in F.TARGETS:
            for seed in range(60):
                c = F.gen_case(t, seed)
                if t == "dump.failing-disk":
                    texts = [F.layout_script(c, "og2-r-c1", "faultguest-1")]
                    nm, create, fault = F.arm_script(c, "og2-r-c1", "faultguest-1", c["disk_bytes"] // F.SECTOR)
                    texts += [create, fault]
                    self.assertIn(nm, create)
                else:
                    texts = [F.stack_script(c, "og2-r-c1", "faultguest-1")]
                for text in texts:
                    ok, err = bash_ok(text)
                    self.assertTrue(ok, f"{t} {seed}: {err}\n{text}")
        ok, err = bash_ok(F.cleanup_script("og2-r-c1", "faultguest-1"))
        self.assertTrue(ok, err)
        ok, err = bash_ok(LK.PRECUT_SH)
        self.assertTrue(ok, err)
        compile(LK.KILL_PY, "kill", "exec")
        compile(F.QUERY_PY, "query", "exec")

    def test_fail_only_on_the_guests_own_arrays(self):
        for seed in range(200):
            c = F.gen_case("dump.damaged-stack", seed)
            text = F.stack_script(c, "r", "j")
            if F.own_case(c):
                self.assertIn("--fail", text)
            for word in ("--re-add", "--add ", "--grow"):
                if F.own_case(c):
                    self.assertNotIn(word, text, c)

    def test_cleanup_is_the_jobs_only(self):
        text = F.cleanup_script("og2-r-c1", "faultguest-1")
        self.assertIn(F.prefix("og2-r-c1", "faultguest-1"), text)
        self.assertNotIn("dmsetup remove_all", text)
        self.assertTrue(text.rstrip().endswith("echo OG2-CLEAN-DONE"))
        self.assertIsNone(F.left_of("OG2-LEFT dm x\n"))
        self.assertEqual(F.left_of("OG2-LEFT dm og2-a\nOG2-LEFT vg og2vgx0\nOG2-CLEAN-DONE\n"),
                         [("dm", "og2-a"), ("vg", "og2vgx0")])
        self.assertEqual(F.left_of("OG2-CLEAN-DONE\n"), [])


class Watch(og2test.Og2Case):
    def test_the_rule(self):
        self.assertIsNone(F.watch_decision(1 * GiB, 1 * GiB, 4 * GiB))
        self.assertIn("past its D", F.watch_decision(3 * GiB, 3 * GiB, 4 * GiB))
        self.assertIn("free", F.watch_decision(1 * GiB, 0, 512 * MiB))
        self.assertIsNone(F.watch_decision(0, 0, None))

    def fake_proc(self):
        proc = os.path.join(self.tmp, "proc")
        tmpf = os.path.join(self.tmp, "vl.qcow2")
        with open(tmpf, "wb") as f:
            f.write(b"x" * 65536)
        os.makedirs(os.path.join(proc, "4242", "fd"))
        os.makedirs(os.path.join(proc, "17", "fd"))
        sock = os.path.join(self.tmp, "qmp.sock")
        with open(os.path.join(proc, "4242", "cmdline"), "wb") as f:
            f.write(b"/usr/bin/qemu-system-x86_64\0-qmp\0unix:" + sock.encode() + b",server=on,wait=off\0")
        with open(os.path.join(proc, "17", "cmdline"), "wb") as f:
            f.write(b"/usr/bin/qemu-system-x86_64\0-qmp\0unix:/other.sock\0")
        # a deleted temp file: on Linux readlink says "PATH (deleted)"; here a link whose name says so
        deleted = tmpf + " (deleted)"
        os.symlink(tmpf, deleted)
        os.symlink(deleted, os.path.join(proc, "4242", "fd", "7"))
        os.symlink(tmpf, os.path.join(proc, "4242", "fd", "8"))          # linked: du's already
        os.symlink("pipe:[123]", os.path.join(proc, "4242", "fd", "9"))
        return proc, sock

    def test_qemu_found_by_our_socket_and_its_temp_files_counted(self):
        proc, sock = self.fake_proc()
        self.assertEqual(F.qemu_pid_of(sock, proc), 4242)
        self.assertIsNone(F.qemu_pid_of(os.path.join(self.tmp, "nope.sock"), proc))
        self.assertGreaterEqual(F.fd_temp_bytes(4242, proc), 65536)
        self.assertEqual(F.fd_temp_bytes(17, proc), 0)

    def test_the_watch_quits_the_guest_past_d(self):
        quits = []
        layer = mock.Mock()
        layer.qemu_pid.return_value = 4242
        layer.sample.return_value = (4 * GiB, 2 * GiB, 8 * GiB)
        layer.qmp_quit.side_effect = lambda s: quits.append(s)
        w = FG.Watch(layer, self.ram, "/s.sock", F.ROOM_D, period=0.01)
        self.assertIn("past its D", w.check_once())
        self.assertEqual(quits, ["/s.sock"])
        w.check_once()
        self.assertEqual(quits, ["/s.sock"], "one quit only")
        layer.sample.return_value = (1 * GiB, 0, 8 * GiB)
        w2 = FG.Watch(layer, self.ram, "/t.sock", F.ROOM_D, period=0.01)
        self.assertIsNone(w2.check_once())
        self.assertEqual(w2.peak, 1 * GiB)


class Scratch(og2test.Og2Case):
    def test_sparse_capped_and_removed(self):
        ps = F.make_scratch(self.ram)
        self.assertEqual(len(ps), F.SCRATCH_N)
        self.assertEqual(os.path.getsize(ps[0]), F.SCRATCH_BYTES)
        self.assertLess(F.du_bytes(self.ram), 64 * MiB)
        args = F.scratch_drives(ps)
        self.assertIn("snapshot=off", args[1])
        self.assertIn("werror=report,rerror=report", args[1])
        self.assertIn("serial=og2s0", args[3])
        self.assertEqual(F.remove_scratch(ps), [])
        self.assertFalse(any(os.path.exists(p) for p in ps))
        with self.assertRaises(ValueError):
            F.make_scratch(self.ram, 8, GiB)


DUMP = {"version": 1, "disks": [{"path": "/dev/mapper/x", "size": 805306368, "warnings": [],
                                 "partitions": [{"number": 1, "content": {"kind": "ext4", "uuid": "u1",
                                                                          "label": "data"}}]}]}


class Oracle(og2test.Og2Case):
    def faulted(self, **kw):
        d = json.loads(json.dumps(DUMP))
        d["disks"][0]["partitions"][0]["content"].update(kw)
        return d

    def test_verdicts(self):
        self.assertEqual(DO.judge_dump(DUMP, json.dumps(DUMP), 0, "", False, "error")[0], "equal")
        v, f = DO.judge_dump(DUMP, json.dumps(self.faulted(kind=None)), 0, "", False, "error", "/dev/mapper/x", "c")
        self.assertEqual(v, "silent-wrong")
        raw, fields, s = S.of(f[0])
        self.assertEqual((fields["outcome"], fields["program"]), ("silent-wrong", "bko-holt dump"))
        named = self.faulted(kind=None)
        named["disks"][0]["warnings"] = ["read error at 4096: Input/output error"]
        self.assertEqual(DO.judge_dump(DUMP, json.dumps(named), 0, "", False, "error")[0], "named")
        self.assertEqual(DO.judge_dump(DUMP, "", 1, "bko-holt: /dev/x: read failed", False, "error")[0], "coded")
        v, f = DO.judge_dump(DUMP, "", 139, "", False, "error")
        self.assertEqual((v, S.of(f[0])[1]["outcome"]), ("uncoded", "uncoded-failure"))
        v, f = DO.judge_dump(DUMP, "", 101, "thread 'main' panicked at src/x.rs:1:1:\nboom\n", False, "dust")
        self.assertEqual((v, f[0]["kind"]), ("crash", "crash"))
        S.of(f[0])
        v, f = DO.judge_dump(DUMP, "", 137, "", True, "delay")
        self.assertEqual(v, "hang")
        S.of(f[0])
        self.assertEqual(DO.judge_dump(DUMP, "{", 0, "", False, "flakey")[0], "silent-wrong")

    def query(self, devices=2, extent=4 * MiB):
        return {"detail": {"/dev/md127": {"MD_UUID": "11111111:22222222:33333333:44444444", "MD_LEVEL": "raid1",
                                          "MD_DEVICES": str(devices), "MD_METADATA": "1.2",
                                          "MD_NAME": "h:og2abcdef010"}},
                "examine": {}, "vgs": [{"vg_name": "og2vgabcdef010", "vg_extent_size": f"{extent}B"}], "pvs": []}

    def dump(self, rd=2, ext=4 * MiB):
        return {"disks": [{"content": {"kind": "linux_raid_member", "uuid": "11111111-2222-2222-3333-333344444444",
                                       "raid_disks": rd, "level": "raid1"}},
                          {"content": {"kind": "LVM2_member", "vg": {"name": "og2vgabcdef010",
                                                                     "extent_size_bytes": ext}}}]}

    def test_stack_oracle(self):
        self.assertEqual(DO.check_stack(self.dump(), self.query(), "prop.P7-mdlvm"), [])
        f = DO.check_stack(self.dump(rd=1), self.query(), "prop.P7-mdlvm", "c")
        self.assertEqual([x["fields"]["path"] for x in f], ["md.raid_disks"])
        S.of(f[0])
        f = DO.check_stack(self.dump(ext=8192), self.query(), "prop.P7-mdlvm", "c")
        self.assertEqual([x["fields"]["path"] for x in f], ["lvm.extent_size"])
        f = DO.check_stack({"disks": []}, self.query(), "prop.P7-mdlvm", "c", only_md=set(), only_vg=set())
        self.assertEqual(f, [], "not the case's: not its to miss")
        f = DO.check_stack({"disks": []}, self.query(), "prop.P7-mdlvm", "c")
        self.assertEqual(sorted(x["fields"]["path"] for x in f), ["lvm.missing", "md.missing"])


# --- the fault-guest runner over a fake layer ---------------------------------------------------------

class FakeProc:
    def __init__(self):
        self.pid = 2 ** 22 + 17
        self.alive = True
        self.returncode = None

    def poll(self):
        return None if self.alive else 0

    def wait(self, timeout=None):
        self.alive = False
        self.returncode = 0
        return 0

    def kill(self):
        self.alive = False


class FakeGuest:
    def __init__(self, clean=DUMP, faulted=None, left="", query=None, du=0, stack_dump=None):
        self.clean, self.faulted_dump = clean, faulted or clean
        self.left, self.query, self.du = left, query or {}, du
        self.stack_dump = stack_dump or {}
        self.key = self.port = None
        self.cmds, self.files, self.quits, self.released = [], {}, [], []
        self.faulted = False
        self.cleanups = 0
        self.proc = None

    def claim_port(self):
        return 3601, lambda: self.released.append(3601)

    def popen(self, argv, env, log):
        self.argv, self.env = argv, env
        self.proc = FakeProc()
        return self.proc

    def ssh(self, cmd, stdin=None, timeout=600):
        self.cmds.append((cmd, stdin))
        if cmd in ("true",) or cmd.startswith("mkdir"):
            return 0, "", ""
        if "sha256sum" in cmd:
            return 0, "".join(f"{s}  {n}\n" for n, s in self.files.items()), ""
        if cmd.startswith("modprobe"):
            return 0, "linear v1\nerror v1\nflakey v1\ndust v1\ndelay v1\nHAVE mkfs.ext4\nHAVE mkfs.vfat\n", ""
        if cmd == "bash -s":
            if "echo OG2-CLEAN-DONE" in stdin:
                self.cleanups += 1
                return 0, self.left + "OG2-CLEAN-DONE\n", ""
            if "echo OG2-ARMED" in stdin:
                self.faulted = False
                return 0, "OG2-ARMED /dev/mapper/x\n", ""
            for m in ("OG2-LAYOUT-OK", "OG2-STACK-OK", "OG2-FAULT-ON"):
                if f"echo {m}" in stdin:
                    self.faulted = m == "OG2-FAULT-ON"
                    return 0, m + "\n", ""
        if "bko-holt dump" in cmd:
            if "--disk" not in cmd:
                return 0, json.dumps(self.stack_dump), ""
            return 0, json.dumps(self.faulted_dump if self.faulted else self.clean), ""
        if cmd.startswith("head -c"):
            return 0, base64.b64encode(gzip.compress(b"\0" * 4096)).decode(), ""
        if cmd == "python3 -":
            return 0, json.dumps(self.query), ""
        return 1, "", f"fake: no {cmd!r}"

    def scp(self, src, dst, timeout=300):
        from og2lib import file_sha256
        self.files[os.path.basename(dst)] = file_sha256(src)
        return 0

    def qmp_quit(self, sock):
        self.quits.append(sock)
        if self.proc:
            self.proc.alive = False
        return True

    def qemu_pid(self, sock):
        return 4242 if self.proc and self.proc.alive else None

    def sample(self, ram, pid):
        return self.du, 0, 8 * GiB


class GuestRunner(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        vms = os.path.join(self.tmp, "vms")
        g = os.path.join(vms, "debian13-stack")
        os.makedirs(os.path.join(self.tmp, "store", "objects"))
        for n in ("aaa", "bbb", "ccc"):
            open(os.path.join(self.tmp, "store", "objects", n), "w").close()
        os.makedirs(g)
        os.symlink(os.path.join(self.tmp, "store", "objects", "aaa"), os.path.join(g, "debian13-stack.qcow2"))
        os.symlink(os.path.join(self.tmp, "store", "objects", "bbb"), os.path.join(g, "debian13-stack-b.qcow2"))
        with open(os.path.join(g, "vm-run-options"), "w") as f:
            f.write("--uefi --disk debian13-stack-b.qcow2\n")
        self.gdir = g
        p = mock.patch.dict(os.environ, {"OG2_VMS": vms})
        p.start()
        self.addCleanup(p.stop)
        self.holt = self.write("bin/bko-holt", "#!/bin/sh\n")
        self.keep = os.path.join(self.tmp, "keep")
        os.makedirs(self.keep)

    def job(self, target="dump.failing-disk", **params):
        p = dict({"max_cases": 2, "watch_s": 0.01, "scratch_bytes": MiB}, **params)
        return {"run": "og2-t-c1", "job": "faultguest-1", "cls": "faultguest", "target": target, "params": p}

    def run_job(self, layer, job=None):
        from og2lib import file_sha256
        jr = os.path.join(self.ram, "job")
        os.makedirs(jr, exist_ok=True)
        r = FG.Runner(job or self.job(), self.keep, jr, og2test.REPO, layer=layer,
                      holt=(self.holt, file_sha256(self.holt)))
        with mock.patch.dict(os.environ, {"OG2_WALL_S": "3600"}):
            rc = r.run()
        return rc, r, jr

    def test_a_silent_wrong_dump_is_a_finding_and_nothing_is_left(self):
        bad = json.loads(json.dumps(DUMP))
        bad["disks"][0]["partitions"][0]["content"]["kind"] = None
        g = FakeGuest(faulted=bad)
        rc, r, jr = self.run_job(g)
        self.assertEqual(rc, 0, r.summary["harness"])
        self.assertEqual(len(r.summary["cases"]), 2)
        self.assertTrue(all(c["verdict"] == "silent-wrong" for c in r.summary["cases"]), r.summary["cases"])
        rows = [json.loads(x) for x in open(os.path.join(self.keep, "findings.jsonl"))]
        self.assertEqual(len(rows), 2)
        for row in rows:
            S.of(row)
            self.assertTrue(os.path.isfile(os.path.join(self.keep, row["input"])))
        case = json.load(open(os.path.join(self.keep, rows[0]["input"])))
        self.assertEqual(case["pin"], "aaa")
        self.assertEqual(case["holt_sha256"], r.holt[1])
        # vm-run --snapshot under console-boot.py, QMP on the job's socket, the scratch drives
        self.assertIn("--snapshot", g.argv)
        self.assertTrue(g.argv[1].endswith("testvm/console-boot.py"))
        self.assertIn(os.path.join(self.gdir, "debian13-stack-b.qcow2"), g.argv)
        self.assertEqual(g.env["TMPDIR"], jr)
        self.assertIn("serial=og2s0", " ".join(g.argv))
        # copied in, sha256 checked
        self.assertEqual(set(g.files), {"bko-holt", "fsmeta.py"})
        # cleanup after each case and at the end, QMP quit, no scratch file, the port given back
        self.assertEqual(g.cleanups, 3)
        self.assertEqual(g.quits, [r.sock])
        self.assertEqual(r.summary["scratch_left"], [])
        self.assertIsNone(r.summary["qemu_left"])
        self.assertEqual(g.released, [3601])
        self.assertFalse([p for p in os.listdir(jr) if p.startswith("scratch")])
        pids = open(os.path.join(self.keep, "pids")).read()
        self.assertIn(f"qmp {r.sock}", pids)
        self.assertTrue(os.path.isfile(os.path.join(self.keep, "faultguest.json")))

    def test_an_equal_dump_is_no_finding(self):
        rc, r, _ = self.run_job(FakeGuest())
        self.assertEqual(rc, 0)
        self.assertFalse(os.path.exists(os.path.join(self.keep, "findings.jsonl")))

    def test_left_behind_is_harness(self):
        rc, r, _ = self.run_job(FakeGuest(left="OG2-LEFT dm og2-og2-t-c1-faultguest-1-f\n"))
        self.assertEqual(rc, 3)
        self.assertIn("left", r.summary["harness"])
        self.assertEqual(len(r.summary["cases"]), 1, "the first case that leaves anything ends the job")

    def test_the_watch_ends_the_guest(self):
        g = FakeGuest(du=10 * GiB)
        rc, r, _ = self.run_job(g)
        self.assertEqual(rc, 3)
        self.assertIn("watch", r.summary["harness"])
        self.assertTrue(g.quits)
        self.assertEqual(r.summary["scratch_left"], [])

    def test_the_pin_holds_for_the_run(self):
        self.run_job(FakeGuest())
        link = os.path.join(self.gdir, "debian13-stack.qcow2")
        os.remove(link)
        os.symlink(os.path.join(self.tmp, "store", "objects", "ccc"), link)
        g = FakeGuest()
        rc, r, _ = self.run_job(g)
        self.assertEqual(rc, 3)
        self.assertIn("user item", r.summary["harness"])
        self.assertIsNone(g.proc, "no boot on another object")

    def test_the_guests_own_array_case_runs_last(self):
        own = dict(F.gen_case("dump.damaged-stack", 1), scenario="own-md-fail", own={"array": "md1"})
        other = [dict(F.gen_case("dump.damaged-stack", s), scenario="pv-missing",
                      lvm={"extent_mib": 4, "lv_mib": 64}) for s in (2, 3)]
        seq = iter([own] + other)
        with mock.patch.object(FG.F, "gen_case", side_effect=lambda *a, **k: next(seq)):
            rc, r, _ = self.run_job(FakeGuest(), self.job("dump.damaged-stack", max_cases=3))
        self.assertEqual(rc, 0, r.summary["harness"])
        scen = [json.load(open(os.path.join(self.keep, c["case"])))["scenario"] for c in r.summary["cases"]]
        self.assertEqual(scen, ["pv-missing", "pv-missing", "own-md-fail"])

    def test_p7_mdlvm_reports_the_dump_against_mdadm(self):
        q = Oracle.query(None)
        sh = F.short("og2-t-c1", "faultguest-1")
        q["detail"]["/dev/md127"]["MD_NAME"] = f"h:og2{sh}0"
        q["vgs"][0]["vg_name"] = f"og2vg{sh}0"
        d = Oracle.dump(None, rd=1)
        d["disks"][1]["content"]["vg"]["name"] = f"og2vg{sh}0"
        rc, r, _ = self.run_job(FakeGuest(query=q, stack_dump=d), self.job("prop.P7-mdlvm", max_cases=1))
        self.assertEqual(rc, 0, r.summary["harness"])
        rows = [json.loads(x) for x in open(os.path.join(self.keep, "findings.jsonl"))]
        self.assertEqual([x["fields"]["path"] for x in rows], ["md.raid_disks"])

    def test_unoverlay(self):
        d = os.path.join(self.tmp, "holt")
        self.write("holt/src/lib.rs", "pub mod a;\n#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY\n"
                                      "fn x() {} // OG2-PLANT\n")
        self.write("holt/src/fuzz_api.rs", "x")
        FG.unoverlay(d)
        self.assertFalse(os.path.exists(os.path.join(d, "src", "fuzz_api.rs")))
        text = open(os.path.join(d, "src", "lib.rs")).read()
        self.assertNotIn("OG2-OVERLAY", text)
        self.assertIn("OG2-PLANT", text)

    def test_plain_holt_builds_once_a_head(self):
        tree = os.path.join(self.tmp, "wt")
        self.write("wt/holt/src/main.rs", "fn main() {} // OG2-OVERLAY\n")
        self.write("wt/.og2-wt.json", {"commit": "abcdef1234"})
        calls = []

        class Runner:
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                calls.append(argv)
                assert env["RUSTFLAGS"] == "-C llvm-args=-unroll-runtime=false"   # (Rust issue 164297)
                out = os.path.join(env["CARGO_TARGET_DIR"], "release")
                os.makedirs(out, exist_ok=True)
                with open(os.path.join(out, "bko-holt"), "w") as f:
                    f.write("bin")
                return 0, ""
        p1, s1 = FG.plain_holt(tree, {}, Runner())
        p2, s2 = FG.plain_holt(tree, {}, Runner())
        self.assertEqual((p1, s1), (p2, s2))
        self.assertEqual(len(calls), 1)
        self.assertIn("--offline", calls[0])
        self.assertTrue(p1.startswith(os.path.join(self.host_root, "warm", "plain-abcdef1")))
        self.assertNotIn("OG2-OVERLAY", open(os.path.join(os.path.dirname(p1), "holt", "src", "main.rs")).read())
        p3, _ = FG.plain_holt(tree, {"plant": "s4a-x"}, Runner())
        self.assertTrue(p3.startswith(tree), "a plant's build stays in its copy")


# --- loadkill --------------------------------------------------------------------------------------------

REPORT_OK = """== rebuild
PASS load partition (exit 0)
PASS load format (exit 0)
PASS load restore (exit 0)
== verify
PASS fsmeta
RESULT: PASS
"""
REPORT_DIFF = """== rebuild
PASS load partition (exit 0)
PASS load restore (exit 0)
== verify
FAIL fsmeta: /etc/hostname content differs
RESULT: FAIL (1)
"""
REPORT_EXIT = "== rebuild\nPASS load partition (exit 0)\nFAIL load restore: exit {n}, want 0\nRESULT: FAIL (1)\n"


class LoadKill(og2test.Og2Case):
    def test_cases(self):
        for t in LK.TARGETS:
            self.assertEqual(LK.gen_case(t, 5), LK.gen_case(t, 5))
            self.assertEqual(LK.gen_case(t, 5)["source"], J.RESCUER_SOURCE)
        self.assertEqual({LK.gen_case("load.power-cut", s, stages=["restore"])["stage"] for s in range(20)},
                         {"restore"})
        self.assertEqual({LK.gen_case("load.failing-target", s, stages=["format"])["stage"] for s in range(20)},
                         {"format"})

    def test_report_parsing(self):
        r = LK.parse_report(REPORT_DIFF)
        self.assertEqual(r["loads"], {"partition": 0, "restore": 0})
        self.assertEqual(r["result"], "FAIL")
        self.assertEqual(len(r["verify_fails"]), 1)
        self.assertEqual(LK.load_exit(LK.parse_report(REPORT_EXIT.format(n=7))), ("restore", 7))

    def test_judgement(self):
        c = LK.gen_case("load.archiver-killed", 1)
        ok = LK.parse_report(REPORT_OK)
        self.assertEqual(LK.judge(c, LK.parse_report(REPORT_EXIT.format(n=1)), ok, {"fired": True})[0], "ok")
        v, f = LK.judge(c, LK.parse_report(REPORT_DIFF), None, {"fired": True}, "c")
        self.assertEqual((v, S.of(f[0])[1]["outcome"]), ("differs", "silent-wrong"))
        v, f = LK.judge(c, LK.parse_report(REPORT_EXIT.format(n=9)), None, {"fired": True}, "c")
        self.assertEqual(S.of(f[0])[1]["outcome"], "uncoded-failure")
        v, f = LK.judge(c, LK.parse_report(REPORT_EXIT.format(n=1)), LK.parse_report(REPORT_DIFF), {"fired": True})
        self.assertEqual(S.of(f[0])[1]["outcome"], "rerestore-differs")
        v, f = LK.judge(c, LK.parse_report(REPORT_EXIT.format(n=101)), None, {"fired": True}, "c")
        self.assertEqual(v, "crash")
        v, f = LK.judge(c, LK.parse_report(REPORT_EXIT.format(n=1)), None, {"fired": True, "done_early": True})
        self.assertEqual(S.of(f[0])[1]["error"], "restore-done-early")
        self.assertEqual(LK.judge(c, ok, None, {"fired": False})[0], "not-fired")
        d = LK.gen_case("load.damaged-repo", 1)
        v, f = LK.judge(d, LK.parse_report(REPORT_DIFF), None, {"fired": True, "archiver_exit": 0})
        self.assertEqual(f[0]["fork"]["tool"], "rustic-bko")
        S.of(f[0])
        ft = LK.gen_case("load.failing-target", 1)
        self.assertEqual(LK.judge(ft, ok, None, {})[0], "not-fired")
        self.assertEqual(LK.judge(ft, LK.parse_report(REPORT_EXIT.format(n=1)), None, {})[0], "ok")

    def test_the_injector_kills_the_archiver_and_watches_restore_done(self):
        rdir = os.path.join(self.tmp, "R")
        self.write("R/.ht/stage", "load restore\n")
        layer = mock.Mock()
        layer.read.side_effect = lambda p: open(p).read() if os.path.exists(p) else None
        answers = iter([(0, json.dumps({"fired": True, "killed": 77, "archiver": "/mnt/share/rustic-bko"}), ""),
                        (0, "", ""), (0, "DONE\n", "")])
        layer.ssh.side_effect = lambda *a, **k: next(answers)
        inj = LK.Injector(layer, dict(LK.gen_case("load.archiver-killed", 1), delay_s=0), rdir, 3601,
                          deadline=10 ** 12, sleep=lambda s: None)
        inj.run()
        self.assertTrue(inj.fired["fired"])
        self.assertTrue(inj.fired["done_early"])
        self.assertIn("python3 -", layer.ssh.call_args_list[0][0][1])

    def test_the_injector_cuts_power_by_qmp(self):
        rdir = os.path.join(self.tmp, "R")
        self.write("R/.ht/stage", "load format\n")
        layer = mock.Mock()
        layer.read.side_effect = lambda p: open(p).read() if os.path.exists(p) else None
        layer.ssh.return_value = (0, "", "")
        layer.exists.return_value = True
        layer.qmp_quit.return_value = True
        inj = LK.Injector(layer, dict(LK.gen_case("load.power-cut", 1), stage="format", delay_s=0), rdir, 3605,
                          deadline=10 ** 12, sleep=lambda s: None)
        inj.run()
        self.assertTrue(inj.fired["fired"])
        layer.qmp_quit.assert_called_once_with("/run/bs2/qmp-3605.sock")

    def test_the_runner_runs_tier1_twice_and_records_the_case_time(self):
        bs2_root, bs2_ram = os.path.join(self.tmp, "bs2"), os.path.join(self.tmp, "bs2ram")
        tree = og2test.REPO
        keep = os.path.join(self.tmp, "keep")
        os.makedirs(keep)
        runs = []

        class Proc:
            pid = 2 ** 22 + 5
            returncode = 0

            def wait(self, timeout=None):
                return 0

        class Layer:
            def claim_port(self):
                return 3602, lambda: None

            def gen(self, source, seed):
                return {"source": source, "seed": seed, "target": {"disks": 1}}

            def popen_root(self, argv, env, log):
                run, name = argv[argv.index("--run") + 1], os.path.basename(argv[argv.index("tier1") + 1])[:-5]
                runs.append((argv, env))
                k = os.path.join(bs2_root, f"{run}-t1", name)
                os.makedirs(k, exist_ok=True)
                rerun = "BS2_CHAIN_IN" in env
                with open(os.path.join(k, "report.txt"), "w") as f:
                    f.write(REPORT_OK if rerun else REPORT_EXIT.format(n=1))
                open(os.path.join(k, "dst-0.qcow2"), "w").close()
                os.makedirs(os.path.join(bs2_ram, f"{run}-t1", name, ".ht"), exist_ok=True)
                with open(os.path.join(bs2_ram, f"{run}-t1", name, ".ht", "stage"), "w") as f:
                    f.write("load restore\n")
                return Proc()

            def read(self, p):
                return open(p).read() if os.path.exists(p) else None

            def exists(self, p):
                return os.path.exists(p)

            def ssh(self, port, cmd, stdin=None, timeout=60):
                if cmd == "python3 -":
                    return 0, json.dumps({"fired": True, "killed": 9}), ""
                return 255, "", "down"

        job = {"run": "og2-t-c1", "job": "rescuer-1", "cls": "rescuer", "target": "load.archiver-killed",
               "params": {"max_cases": 1, "case_min_s": 0}}
        holt = self.write("bin/bko-holt", "x")
        with mock.patch.dict(os.environ, {"BS2_ROOT": bs2_root, "BS2_RAM": bs2_ram, "OG2_WALL_S": "3600"}), \
                mock.patch.object(LK.Injector, "run", lambda s: (setattr(s, "fired", {"fired": True}), s.done.set())):
            r = LK.Runner(job, keep, self.ram, tree, layer=Layer(), holt=(holt, "abc"))
            rc = r.run()
        self.assertEqual(rc, 0, r.summary["harness"])
        self.assertEqual(len(runs), 2)
        a0, e0 = runs[0]
        self.assertEqual(e0["BS2_NO_LEDGER"], "1")
        self.assertEqual(e0["BS2_HOLT"], holt)
        self.assertIn("--force-port", a0)
        self.assertEqual(a0[a0.index("--port") + 1], "3602")
        self.assertTrue(runs[1][1]["BS2_CHAIN_IN"].endswith("dst-0.qcow2"))
        c = r.summary["cases"][0]
        self.assertEqual(c["verdict"], "ok")
        self.assertIn("case_wall_s", c)
        self.assertEqual(r.summary["case_time_s"]["n"], 1)
        case = json.load(open(os.path.join(keep, c["case"])))
        self.assertEqual(case["bs2"]["source"], J.RESCUER_SOURCE)
        self.assertIn(" root", open(os.path.join(keep, "pids")).read())


# --- regress, replay, the VM sub-budget ------------------------------------------------------------------

class RegressReplay(og2test.Og2Case):
    def add(self, raw, target, case):
        _, fields, s = S.of(raw)
        FI.add([FI.new_event(s, raw, fields, {"run": "og2-t-c1", "job": "faultguest-1", "source": "S4a",
                                              "target": target}, "cage")])
        d = os.path.join(FI.sig_dir(s), "input")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "1.case"), "w") as f:
            json.dump(case, f)
        return s

    def dump_sig(self, head=True):
        case = F.gen_case("dump.failing-disk", 3)
        case["fault"] = {"kind": "error", "start": 2, "len": 8}
        if head:
            case["head_gz"] = base64.b64encode(gzip.compress(b"\x55" * 4096)).decode()
        _, f = DO.judge_dump(DUMP, json.dumps({"disks": []}), 0, "", False, "error", None, "c")
        return self.add(f[0], "dump.failing-disk", case), case

    def tree(self):
        t = os.path.join(self.tmp, "tree")
        os.makedirs(t, exist_ok=True)
        return t

    def test_kinds(self):
        self.assertEqual(FC.kind_of({"targets": ["dump.failing-disk"]}), "faultguest")
        self.assertEqual(FC.kind_of({"targets": ["prop.P7-mdlvm"]}), "faultguest")
        self.assertEqual(FC.kind_of({"targets": ["load.power-cut"]}), "rescuer")
        self.assertIsNone(FC.kind_of({"targets": ["holt.json"]}))
        self.assertIsNone(FC.kind_of({"targets": ["layout.tier1"]}))

    def test_dump_sig_regress_writes_the_case_and_an_inprocess_test(self):
        s, case = self.dump_sig()
        tree = self.tree()
        r = RG.regress(s, tree, do_check=False)
        self.assertEqual((r["case"], r["vm"]), ("faultguest", "faultguest"))
        doc = json.load(open(os.path.join(tree, r["fixture"])))
        self.assertEqual((doc["sig"], doc["expect"]), (s, "pass-when-fixed"))
        self.assertEqual(r["test"]["name"], RG.test_fn(s))
        rs = open(os.path.join(tree, "holt", "tests", "og2_regress.rs")).read()
        self.assertIn(f"fn {RG.test_fn(s)}()", rs)
        self.assertIn("(1024, 5120)", rs)
        self.assertIn("fn og2_fixture", rs)
        with open(os.path.join(tree, r["inprocess_fixture"]), "rb") as f:
            self.assertEqual(f.read(), b"\x55" * 4096)
        RG.regress(s, tree, do_check=False)
        self.assertEqual(open(os.path.join(tree, "holt", "tests", "og2_regress.rs")).read().count(f"fn {RG.test_fn(s)}()"), 1)
        self.assertIn("og2 replay", RG.test_name(RG.record(s)) or "og2 replay")

    def test_replay_is_the_vms_and_a_pass_there_closes_it(self):
        s, _ = self.dump_sig(head=False)
        tree = self.tree()
        RG.regress(s, tree, do_check=False)
        res = RM.replay(RM.select(sigs=[s]), tree)
        self.assertEqual((res[s]["result"], res[s]["vm"]), ("skip", "faultguest"))
        with mock.patch.object(RM, "head_of", return_value="c0ffee"):
            out = RM.sweep(None, tree)
        self.assertNotIn(s, out["closed"])
        self.assertTrue(os.path.isfile(os.path.join(FI.sig_dir(s), "vm-pending.json")))
        # the window's queue and stage: the pending SIG first
        self.assertEqual(FC.vm_queue(tree=tree), [(s, "faultguest")])
        wt = os.path.join(self.tmp, "og2-wt")
        self.assertEqual(FC.stage_vm(wt, tree=tree), {"faultguest": [s], "rescuer": []})
        hook = RM.WorkHook()
        hook.og2_vm = FC.VmHook(wt)
        u = {"cls": "faultguest", "target": "replay.vm-fg"}
        self.assertEqual(hook(None, u, 3600), {"vm_sigs": [s]})
        self.assertIsNone(hook(None, u, 3600), "once a window")
        self.assertIsNone(hook(None, {"cls": "rescuer", "target": "replay.vm"}, 3600), "nothing staged")
        self.assertEqual(hook(None, {"cls": "faultguest", "target": "bb.eio"}, 3600), {}, "OG2-8's: no replays")
        self.assertEqual(hook(None, {"cls": "rescuer", "target": "layout.tier1"}, 3600), {})
        self.assertEqual(hook(None, {"cls": "faultguest", "target": "dump.failing-disk"}, 3600), {})
        # the VM replay passes: collected, absorbed, fixed
        rdir = os.path.join(self.root, "runs", "og2-t-c2", "hosts", "cage", "replay-vm-1")
        os.makedirs(rdir)
        with open(os.path.join(rdir, "replay.jsonl"), "w") as f:
            f.write(json.dumps({"sig": s, "kind": "vm-faultguest", "result": "pass"}) + "\n")
        with mock.patch("og2lib.collect.run_dir", return_value=os.path.join(self.root, "runs", "og2-t-c2")):
            out = RM.absorb("og2-t-c2")
        self.assertEqual(out["vm_fixed"], [s])
        self.assertEqual(FI.state()[s]["status"], "fixed")

    def test_the_freeze_takes_every_vm_sig_and_the_window_caps(self):
        sigs = []
        for k in range(15):
            case = dict(F.gen_case("dump.failing-disk", k), seed=k)
            raw = {"kind": "fault", "fields": {"fault": "error", "program": "bko-holt dump", "operation": "dump",
                                               "outcome": "silent-wrong", "error": f"e{k}", "entry_kind": None,
                                               "fsmeta_kind": None}, "summary": "x"}
            sigs.append(self.add(raw, "dump.failing-disk", case))
        self.assertEqual(len(FC.vm_queue()), FC.RMVM_GUEST_MIN // FC.CASE_MIN["faultguest"])
        self.assertEqual(len(FC.vm_queue(freeze=True)), 15)
        FC.request_freeze()
        wt = os.path.join(self.tmp, "og2-wt")
        self.assertEqual(len(FC.stage_vm(wt)["faultguest"]), 15)
        FC.request_freeze(on=False)
        self.assertEqual(len(FC.stage_vm(wt)["faultguest"]), 12)
        # the window's 12 go out over two 60-min jobs (6 a job), each once
        hook = FC.VmHook(wt)
        u = {"cls": "faultguest", "target": "replay.vm-fg"}
        a, b = hook(None, u, 3600)["vm_sigs"], hook(None, u, 3600)["vm_sigs"]
        self.assertEqual((len(a), len(b), len(set(a) | set(b))), (6, 6, 12))
        self.assertIsNone(hook(None, u, 3600))
        # the freeze mark on: the stage holds all 15, and the hook gives them all, job after job
        FC.request_freeze()
        FC.stage_vm(wt)
        hook = FC.VmHook(wt)
        got = []
        while True:
            p = hook(None, u, 3600)
            if p is None:
                break
            got.append(p["vm_sigs"])
        self.assertEqual([len(x) for x in got], [6, 6, 3])
        self.assertEqual(sorted(s for x in got for s in x), sorted(sigs))
        self.assertIsNone(hook(None, u, 5 * 60), "a wall under one case's minutes starts nothing")

    def test_the_freeze_plans_jobs_for_every_queued_vm_sig(self):
        """A fake freeze queue (30 fault-guest SIGs, 10 rescuer ones): an RMvm-only window plans as many
        VM replay jobs as it takes, each SIG in exactly one, each job's slice within its wall; a
        smaller budget covers what it holds, never a SIG twice."""
        from og2lib import dispatch as DP, lanes as L
        q = {"faultguest": [f"fg{i:02}" for i in range(30)], "rescuer": [f"rs{i:02}" for i in range(10)]}
        need = (30 * FC.CASE_MIN["faultguest"] + 10 * FC.CASE_MIN["rescuer"]) / 60 * 2      # slot-hours

        def window(share):
            hook = FC.VmHook(by_kind=q)
            sim = DP.simulate(L.Table(), ["cinqcent"], {"RMvm": share}, "og2-t-freeze", 9, 0.0, 6 * 3600,
                              lambda t: {"cinqcent": False}, work=hook)
            return sim["starts"]

        starts = window(need + 2)
        seen = {}
        for j in starts:
            k = "faultguest" if j["target"] == "replay.vm-fg" else "rescuer"
            sl = j["params"]["vm_sigs"]
            self.assertTrue(sl)
            self.assertLessEqual(len(sl) * FC.CASE_MIN[k], j["wall_s"] // 60, j)
            for s in sl:
                seen[s] = seen.get(s, 0) + 1
        self.assertEqual(sorted(seen), sorted(q["faultguest"] + q["rescuer"]), "every queued VM SIG")
        self.assertEqual(set(seen.values()), {1})
        self.assertGreater(len(starts), 2, "more than one job a kind")
        small = window(4)                                      # 2 guest-hours: a part of the queue
        got = [s for j in small for s in j["params"]["vm_sigs"]]
        self.assertEqual(len(got), len(set(got)))
        self.assertLess(len(got), 40)
        self.assertGreater(len(got), 0)

    def test_the_vm_replay_job(self):
        s, case = self.dump_sig(head=False)
        tree = os.path.join(self.tmp, "og2-wt")
        FC.stage_vm(tree, tree=None)
        keep = os.path.join(self.tmp, "keep")
        os.makedirs(keep)
        seen = {}

        class R:
            def __init__(self, job, keep, ram, tree, layer=None):
                seen["job"] = job
                self.keep = keep

            def run(self):
                p = os.path.join(self.keep, "artifacts", "cases", "1.case")
                os.makedirs(os.path.dirname(p))
                json.dump(seen["job"]["params"]["cases"][0], open(p, "w"))
                return 0
        rc = FC.host_vm_replay({"target": "replay.vm-fg", "params": {"vm_sigs": [s]}}, keep, self.ram, tree,
                               runner_cls=R)
        self.assertEqual(rc, 0)
        self.assertEqual(seen["job"]["params"]["findings_file"], "replay-findings.jsonl")
        rows = [json.loads(x) for x in open(os.path.join(keep, "replay.jsonl"))]
        self.assertEqual(rows, [{"sig": s, "kind": "vm-faultguest", "name": f"faultguest case {s}", "result": "pass"}])

    def test_rescuer_sig_is_a_vm_case_and_a_fork_one_goes_with_the_fork_item(self):
        c = LK.gen_case("load.damaged-repo", 2)
        _, f = LK.judge(c, LK.parse_report(REPORT_DIFF), None, {"fired": True, "archiver_exit": 0}, "c")
        s = self.add(f[0], "load.damaged-repo", c)
        tree = self.tree()
        r = RG.regress(s, tree, do_check=False)
        self.assertEqual(r["vm"], "rescuer")
        self.assertIn("fork item", r["note"])
        self.assertEqual(json.load(open(os.path.join(tree, r["fixture"])))["expect"], "fail")
        self.assertIsNone(r["test"])


class Wiring(og2test.Og2Case):
    def test_built_and_routed(self):
        self.assertIn("faultguest", J.BUILT)
        self.assertIn("rescuer", J.BUILT)
        for t, mod in (("dump.failing-disk", "faultguest"), ("prop.P7-mdlvm", "faultguest"),
                       ("replay.vm-fg", "faultguest")):
            argv, why = HR.handler_argv({"cls": "faultguest", "target": t})
            self.assertIsNone(why)
            self.assertIn(f"from og2lib import {mod}", argv[-1])
        for t in ("load.power-cut", "replay.vm"):
            argv, why = HR.handler_argv({"cls": "rescuer", "target": t})
            self.assertIn("from og2lib import loadkill", argv[-1])
        if hasattr(HR, "LAYOUT_HANDLER"):                 # OG2-9's routing comes first
            argv, why = HR.handler_argv({"cls": "rescuer", "target": "layout.tier1"})
            self.assertIn("layouts", argv[-1])
        argv, why = HR.handler_argv({"cls": "faultguest", "target": "bb.eio"})
        self.assertIn("from og2lib import bbguest", argv[-1])         # OG2-8's
        self.assertIn(("faultguest", "replay.vm-fg"), [(u["cls"], u["target"]) for u in J.CATALOG["RMvm"]])

    def test_plants(self):
        want = {"s4a-eio-zero-fill": ("faultguest", "dump.failing-disk"),
                "s4a-md-raid-disks": ("faultguest", "dump.damaged-stack"),
                "s2-p7-lvm-extent": ("faultguest", "prop.P7-mdlvm"),
                "s4a-restore-done-early": ("rescuer", "load.power-cut"),
                "s4a-any-exit-success": ("rescuer", "load.archiver-killed"),
                "s4a-mkfs-ignored": ("rescuer", "load.failing-target")}
        for n, (cls, t) in want.items():
            u = PL.unit_of(PL.load(n))
            self.assertEqual((u["cls"], u["target"]), (cls, t), n)
            with open(os.path.join(og2test.OG2_DIR, "plants", f"{n}.diff")) as f:
                d = f.read()
            self.assertTrue(all("OG2-PLANT" in ln for ln in d.splitlines()
                                if ln.startswith("+") and not ln.startswith("+++")), n)
        self.assertEqual(PL.unit_of(PL.load("s4a-eio-zero-fill"))["params"]["fault_kinds"], ["error", "dust"])

    def test_plants_apply_to_a_copy(self):
        for n in ("s4a-eio-zero-fill", "s4a-md-raid-disks", "s2-p7-lvm-extent", "s4a-restore-done-early",
                  "s4a-any-exit-success", "s4a-mkfs-ignored"):
            r = subprocess.run(["patch", "--dry-run", "-p1", "-s", "-d", og2test.REPO, "-i",
                                os.path.join(og2test.OG2_DIR, "plants", f"{n}.diff")], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{n}: {r.stdout}{r.stderr}")

    def test_dispatch_dry_plans_s4a(self):
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry"])
        self.assertEqual(rc, 0, err)
        self.assertIn("faultguest-dump.failing-disk", out)
        self.assertIn("faultguest-replay.vm-fg", out)
        import re
        used = [float(m) for m in re.findall(r"^  S4a\s+16\s+([\d.]+)", out, re.M)]
        self.assertTrue(used and max(used) >= 16.0, used)


if __name__ == "__main__":
    unittest.main()
