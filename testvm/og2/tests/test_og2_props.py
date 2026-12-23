"""S2's host properties (og2lib/props.py, OG2-5) and og2 regress / replay for the property kinds
(OG2-11b): every check over fakes (a fake runner for og2-replay, sfdisk, sgdisk, mkfs, blkid and the
glibc child), the local shells for P3, no host, no root."""

import json
import os
import stat
import sys
from unittest import mock

import og2test
from og2lib import findings as F, hostrun as H, jobs as J, plants as PL, props as PR, regress as RG, rm as RM
from og2lib import sig as S


class FakeRunner:
    def __init__(self, rules):
        self.rules, self.calls = rules, []

    def cmd(self, argv, cwd=None, env=None, timeout=None):
        self.calls.append(list(argv))
        for pred, rc, out in self.rules:
            if pred(argv):
                return out(argv) if callable(out) else (rc, out)
        return 127, f"{argv[0]}: not faked"


def read(p):
    with open(p, encoding="utf-8") as f:
        return f.read()


def has(*words):
    return lambda argv: all(w in argv for w in words)


def ends(name):
    return lambda argv: os.path.basename(argv[0]) == name


def bytes_case(b, unb64=None, seed=1):
    import base64
    import hashlib
    import zlib
    e = base64.b64encode(b).decode()
    return {"seed": seed, "hex": b.hex(), "b64": e, "unb64": b.hex() if unb64 is None else unb64,
            "crc32": zlib.crc32(b), "sha256": hashlib.sha256(b).hexdigest()}


class Checks(og2test.Og2Case):
    def test_bytes_honest_and_planted(self):
        self.assertEqual(PR.check_bytes(bytes_case(b"abcd")), [])
        f = PR.check_bytes(bytes_case(b"abcd", unb64=b"abc".hex()))
        self.assertEqual([(x["oracle"], x["path"], x["class"]) for x in f], [("python", "bytes.unbase64", "pad2")])

    def test_quote_read_back_by_the_local_shells(self):
        shells = PR.shells_of({})
        self.assertTrue(shells)
        good = {"s": "it's a $x", "hex": "it's a $x".encode().hex(), "quoted": "'it'\\''s a $x'", "class": "quote"}
        bad = {"s": "it's", "hex": b"it's".hex(), "quoted": "'it's'", "class": "quote"}
        res = PR.check_quote_batch([good, bad, dict(good)], shells, PR.LC.Runner())
        self.assertEqual([len(r[1]) for r in res], [0, len(shells), 0])
        self.assertEqual(res[1][1][0]["path"], "quoting.sh")

    def test_time_against_a_fake_glibc(self):
        cases = [{"rule": "CET-1CEST,M3.5.0,M10.5.0/3", "at": [0, 15552000], "ours": [[3600, "CET"], [7200, "CEST"]]},
                 {"rule": "EST5EDT", "at": [0], "ours": [[-18000, "EST"]]},
                 {"rule": "bad", "at": [0], "ours": None}]
        out = json.dumps([[[3600, "CET"], [3600, "CET"]], [[-18000, "EST"]]])
        r = FakeRunner([(lambda a: True, 0, out + "\n")])
        res = PR.check_time_batch(cases, r)
        self.assertEqual([[(f["oracle"], f["path"], f["class"]) for f in fs] for _, fs in res],
                         [[("glibc", "tz.at", "offset")], [], []])

    def test_tables_sgdisk_and_sfdisk(self):
        img = self.write("t.img", "x")
        c = {"img": img, "gpt": True, "ss": 512, "size": 1 << 20, "inproc": None,
             "disk": {"partitions": [{"start_lba": 34, "end_lba": 99}]}}
        tools = {"sgdisk": self.exe("sgdisk"), "sfdisk": self.exe("sfdisk")}
        sf = json.dumps({"partitiontable": {"label": "gpt", "partitions": [{"start": 34, "size": 66}]}})
        ok = FakeRunner([(ends("sgdisk"), 0, "No problems found. 2014 free sectors"), (ends("sfdisk"), 0, sf)])
        self.assertEqual(PR.check_tables(c, {"runner": ok, "tools": tools}), [])
        bad = FakeRunner([(ends("sgdisk"), 0, "Caution: invalid partition table CRC"), (ends("sfdisk"), 0, sf)])
        f = PR.check_tables(c, {"runner": bad, "tools": tools})
        self.assertEqual([(x["oracle"], x["path"]) for x in f], [("sgdisk", "tables.gpt")])
        off = FakeRunner([(ends("sgdisk"), 0, "No problems found."),
                          (ends("sfdisk"), 0, sf.replace("66", "65"))])
        self.assertEqual([x["oracle"] for x in PR.check_tables(c, {"runner": off, "tools": tools})], ["sfdisk"])

    def test_mkfs_comparison(self):
        asked = {"label": "sixteen-chars-ok", "uuid": "11111111-2222-4333-8444-555555555555", "block_size": 4096}
        probe = [{"type": "ext4", "label": "sixteen-chars-o", "uuid": asked["uuid"], "block_size": 4096}]
        blk = {"TYPE": "ext4", "LABEL": "sixteen-chars-ok", "UUID": asked["uuid"]}
        f = PR.check_mkfs("ext4", asked, probe, blk, {"block_size": "4096"})
        self.assertEqual([(x["oracle"], x["path"], x["class"], x["module"]) for x in f],
                         [("blkid", "ext.label", "max-length", "probe::ext")])
        probe[0]["label"] = asked["label"]
        self.assertEqual(PR.check_mkfs("ext4", asked, probe, blk, {"block_size": "4096"}), [])
        self.assertEqual(PR.check_mkfs("ext4", asked, probe, blk, {"block_size": "1024"})[0]["oracle"], "dumpe2fs")

    def test_mkfs_options_replay_from_the_seed(self):
        a = PR.gen_mkfs(__import__("random").Random("5:xfs"), "xfs", "/x.img", "/k")
        b = PR.gen_mkfs(__import__("random").Random("5:xfs"), "xfs", "/x.img", "/k")
        self.assertEqual(a, b)
        self.assertEqual(a[0][0], "mkfs.xfs")
        self.assertNotIn("sudo", a[0])

    def test_mdlvm_is_og2_7s(self):
        with self.assertRaisesRegex(PR.Og2Error, "fault guest"):
            PR.host_job({"target": "prop.P7-mdlvm"}, self.tmp, self.ram, self.tmp)
        self.assertEqual([u["cls"] for u in J.CATALOG["S2"] if u["target"] == "prop.P7-mdlvm"], ["faultguest"])

    def exe(self, name):
        p = self.write(f"bin/{name}", "#!/bin/sh\nexit 0\n")
        os.chmod(p, os.stat(p).st_mode | stat.S_IXUSR)
        return p


class Jobs(og2test.Og2Case):
    def keep(self):
        k = os.path.join(self.tmp, "keep")
        os.makedirs(k, exist_ok=True)
        return k

    def test_p2_job_keeps_cases_and_caps_them_a_sig(self):
        lines = [json.dumps(bytes_case(b"ab%d" % i, unb64="00", seed=i)) for i in range(5)] + \
            [json.dumps(bytes_case(b"fine"))]
        r = FakeRunner([(has("prop", "cases", "bytes"), 0, "\n".join(lines) + "\n")])
        keep = self.keep()
        rc = PR.host_job({"target": "prop.P2-host", "params": {"seed": 7, "batches": 2}}, keep, self.ram, self.tmp,
                         runner=r, binp="/fake/og2-replay")
        self.assertEqual(rc, 0)
        self.assertEqual([c[:6] for c in r.calls], [["/fake/og2-replay", "prop", "cases", "bytes", "7", "200"],
                                                    ["/fake/og2-replay", "prop", "cases", "bytes", "8", "200"]])
        rows = [json.loads(x) for x in read(os.path.join(keep, "findings.jsonl")).splitlines()]
        self.assertEqual(len(rows), PR.CASES_PER_SIG)
        self.assertEqual({S.raw_sig(x) for x in rows}, {S.make("oracle", rows[0]["fields"])})
        case = json.loads(read(os.path.join(keep, rows[0]["input"])))
        self.assertEqual((case["target"], case["case"]["unb64"]), ("prop.P2-host", "00"))
        self.assertIn("props.py replay", rows[0]["replay"])

    def test_p7_job_as_the_user_with_fake_tools(self):
        tools = {}
        for n in ("mkfs.ext4", "blkid", "dumpe2fs"):
            p = self.write(f"bin/{n}", "#!/bin/sh\nexit 0\n")
            os.chmod(p, 0o755)
            tools[n] = p
        asked = {}

        def mkfs(argv):
            asked["label"] = argv[argv.index("-L") + 1] if "-L" in argv else ""
            asked["uuid"] = argv[argv.index("-U") + 1]
            return 0, ""

        def probe(argv):
            return 0, json.dumps([{"type": "ext4", "label": asked["label"][:15], "uuid": asked["uuid"]}]) + "\n"

        def blkid(argv):
            return 0, f"TYPE=ext4\nUUID={asked['uuid']}\n" + (f"LABEL={asked['label']}\n" if asked["label"] else "")

        r = FakeRunner([(ends("mkfs.ext4"), 0, mkfs), (has("prop", "probe"), 0, probe), (ends("blkid"), 0, blkid),
                        (ends("dumpe2fs"), 0, "")])
        keep = self.keep()
        rc = PR.host_job({"target": "prop.P7-mkfs", "tools": tools, "params": {"fs": ["ext4"], "batches": 12}},
                         keep, self.ram, self.tmp, runner=r, binp="/fake/og2-replay")
        self.assertEqual(rc, 0)
        self.assertFalse([c for c in r.calls if "sudo" in c[0]])
        rows = [json.loads(x) for x in read(os.path.join(keep, "findings.jsonl")).splitlines()]
        self.assertTrue(rows)
        self.assertEqual({(x["fields"]["oracle"], x["fields"]["path"]) for x in rows}, {("blkid", "ext.label")})
        self.assertFalse(os.path.exists(os.path.join(self.ram, "props")))

    def test_bb_targets_go_to_parity(self):
        with mock.patch("og2lib.parity.host_job", return_value=3) as hj:
            self.assertEqual(PR.host_job({"target": "bb.P8.ext4"}, self.tmp, self.ram, self.tmp), 3)
        hj.assert_called_once()

    def test_wiring(self):
        self.assertIn("prop", J.BUILT)
        argv, why = H.handler_argv({"cls": "prop", "target": "prop.P3-quoting"})
        self.assertIsNone(why)
        self.assertIn("props.handler_main()", argv[-1])
        s2 = [(u["cls"], u["target"]) for u in J.CATALOG["S2"]]
        self.assertIn(("fuzz", "holt.prop_json"), s2)
        self.assertIn(("prop", "prop.P6-tables"), s2)
        for n in ("s2-p1-json-del", "s2-p3-shell-quote", "s2-p5-tz-lastweek", "s2-p6-gpt-crc127", "s2-p7-ext-label"):
            u = PL.unit_of(PL.load(n))
            self.assertIn(u["cls"], ("fuzz", "prop"), n)
        self.assertEqual(PL.unit_of(PL.load("s2-p7-ext-label"))["target"], "prop.P7-mkfs")


class RegressReplay(og2test.Og2Case):
    def add(self, raw, target, case):
        fields = raw["fields"]
        s = S.make(raw["kind"], fields, raw.get("fork"))
        F.add([F.new_event(s, raw, fields, {"run": "og2-t-c1", "job": "prop-x", "source": "S2", "target": target},
                           "cage")])
        d = os.path.join(F.sig_dir(s), "input")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "1.case"), "w") as f:
            json.dump(case, f)
        return s

    def host_sig(self, case):
        f = PR.check_bytes(case)[0]
        raw = {"kind": "oracle", "fields": {k: f[k] for k in ("oracle", "path", "class", "module")}, "summary": "x"}
        return self.add(raw, "prop.P2-host", {"v": 1, "target": "prop.P2-host", "case": case})

    def tree(self):
        t = os.path.join(self.tmp, "tree")
        os.makedirs(t, exist_ok=True)
        return t

    def test_host_case_regress_then_replay(self):
        s = self.host_sig(bytes_case(b"xyz1", unb64="78"))
        tree = self.tree()
        r = RG.regress(s, tree)
        self.assertEqual((r["case"], r["fixture"]), ("host", f"testvm/og2/cases/{s}.case"))
        self.assertTrue(os.path.isfile(os.path.join(tree, r["fixture"])))
        self.assertIn("og2 replay", RG.test_name(r))
        res = RM.replay(RM.select(sigs=[s]), tree)
        self.assertEqual(res[s]["result"], "fail")
        with open(os.path.join(tree, r["fixture"]), "w") as f:      # the fix: holt's answer is right now
            json.dump({"v": 1, "target": "prop.P2-host", "case": bytes_case(b"xyz1")}, f)
        self.assertEqual(RM.replay(RM.select(sigs=[s]), tree)[s]["result"], "pass")
        self.assertEqual(PR.replay_cases(tree), [(s, "pass")])

    def bb_sig(self):
        raw = {"kind": "guest", "fields": {"os": "linux-host", "fs": "ext4", "direction": "restic-bko->rustic-bko",
                                           "fsmeta_kind": "xattr", "entry_kind": "file", "attr": "xattr",
                                           "value_class": "empty"},
               "fork": {"tool": "rustic-bko", "version": "0.9+backotter.5"}, "summary": "empty xattr lost"}
        case = {"v": 1, "prop": "P8", "fs": "ext4", "direction": "restic-bko->rustic-bko", "seed": 3,
                "tree": {"fs": "ext4", "entries": []}, "target": "bb.P8.ext4"}
        return self.add(raw, "bb.P8.ext4", case), raw

    def test_bb_case_goes_with_the_fork_item(self):
        s, raw = self.bb_sig()
        tree = self.tree()
        r = RG.regress(s, tree)
        self.assertEqual(r["case"], "bb")
        self.assertIn("fork item", r["note"])
        doc = json.loads(read(os.path.join(tree, r["fixture"])))
        self.assertEqual(doc["expect"], "fail")
        with mock.patch.dict(os.environ, {"OG2_TOOLS": ""}):
            self.assertEqual(RM.replay(RM.select(sigs=[s]), tree)[s]["result"], "skip")
        with mock.patch.dict(os.environ, {"OG2_TOOLS": json.dumps({"restic": "/r", "rustic": "/u"})}), \
                mock.patch("og2lib.parity.replay_case", return_value={"result": "fail", "sigs": [s], "tail": "t"}) as rc:
            self.assertEqual(RM.replay(RM.select(sigs=[s]), tree)[s]["result"], "fail")
        self.assertEqual(rc.call_args[0][0]["tree"], {"fs": "ext4", "entries": []})
        with mock.patch.dict(os.environ, {"OG2_TOOLS": json.dumps({"restic": "/r", "rustic": "/u"})}), \
                mock.patch("og2lib.parity.replay_case", return_value={"result": "pass", "sigs": [], "tail": ""}):
            self.assertEqual(RM.replay(RM.select(sigs=[s]), tree)[s]["result"], "pass")

    def test_s1_kinds_untouched(self):
        self.assertIsNone(PR.kind_of({"kind": "crash", "targets": ["holt.prop_json"]}))
        self.assertIsNone(PR.kind_of({"kind": "oracle", "targets": ["holt.prop_json"]}))
        self.assertEqual(PR.kind_of({"kind": "oracle", "targets": ["prop.P3-quoting"]}), "host")

    def test_cli_replays_a_case_file(self):
        p = self.write("c.case", {"v": 1, "target": "prop.P2-host", "case": bytes_case(b"q", unb64="")})
        with mock.patch("sys.stdout"):
            self.assertEqual(PR.main(["replay", p]), 1)
            p2 = self.write("d.case", {"v": 1, "target": "prop.P2-host", "case": bytes_case(b"q")})
            self.assertEqual(PR.main(["replay", p2]), 0)


if __name__ == "__main__":
    import unittest
    sys.exit(unittest.main())
