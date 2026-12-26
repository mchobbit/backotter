"""Tier 0's dry run of the partition tables on a source with several disks
(script audit issue 16): each of load's sfdisk scripts is held to its own
disk's table, by the plan's own mapping, and what can't be judged is HARNESS.
The sfdisk here makes exactly what the script says."""

import json
import os
import re
import tempfile
import unittest

import corpus_cases as K
from bs2lib import case as C, dumpx, generate as G, tier0 as T0


class Sfdisk:
    """tier0.Tools with an sfdisk that does what it's told.  WARN: what its --json says on
    stderr; JS: what that prints instead of the table; RC: its exit."""
    inside, scratch = "/s", "/nowhere"

    def __init__(self, warn="", js=None, rc=0):
        self.warn, self.js, self.rc, self.sizes, self.made = warn, js, rc, [], None

    def scratch_file(self, name, size):
        self.sizes.append(size)
        return f"/s/{name}", f"/nowhere/{name}"

    def drop(self, path):
        pass

    def has(self, prog):
        return True

    def run_host_or_mine(self, argv, stdin=None, apart=False):
        out, err, rc = "", "", 0
        if "--json" in argv:
            out, err, rc = json.dumps({"partitiontable": {"partitions": self.made}}), self.warn, self.rc
            out = out if self.js is None else self.js
        else:
            self.made = [{"node": m[1], "start": int(m[2]), "size": int(m[3])}
                         for m in re.finditer(r"^(/s/\S+) : start=(\d+), size=(\d+)", stdin, re.M)]
        return (rc, out, err) if apart else (rc, out + err)


def dump(source="debian13-stack"):
    """SOURCE's dump to change (corpus_cases' is shared): debian13-stack's two disks have one table."""
    return dumpx.clone(K.dump(source))


def script(dev, parts):
    """Load's sfdisk command and script for DEV with PARTS' table, as its plans write them."""
    return ([f"sfdisk --wipe always --wipe-partitions always {dev} <<'EOF'", "label: gpt", "unit: sectors", ""]
            + [f"{dev}{p['number']} : start={p['start_lba']}, size={p['sectors']}, type=8300" for p in parts] + ["EOF"])


def plan(d, maps, tables=None):
    """A plan whose partition stage gives each of D's disks its own table (TABLES: {disk: the
    disk whose table it gets instead}), onto MAPS' targets."""
    out = ["# ---- partition ----"]
    for dk in dumpx.disks(d):
        out += script(f"/dev/{maps[dk['name']]}", dumpx.disk(d, (tables or {}).get(dk["name"], dk["name"]))["partitions"])
    return "\n".join(out + ["# ---- format ----", ""])


def two_disks(which):
    """debian13-stack with WHICH's last partition 20 MiB further on and as much shorter."""
    d = dump()
    p = dumpx.disk(d, which)["partitions"][-1]
    p["start_lba"] += 40960
    p["sectors"] -= 40960
    return d


def dry(d, text, tools=None, fitted=(), targets=None, **kw):
    return T0.dry_runs(tools or Sfdisk(), "c", text, d, targets or {}, set(fitted), **kw)


class TestEachDisk(unittest.TestCase):

    def test_two_disks_that_differ(self):
        # Whichever of the two differs: the right plan passes, one disk's table on both fails.
        for which, other in (("vda", "vdb"), ("vdb", "vda")):
            d = two_disks(which)
            maps = T0.rescue_names(d)
            with self.subTest(which):
                self.assertEqual(dry(d, plan(d, maps)), [])
                for one, wrong in ((which, other), (other, which)):
                    found = dry(d, plan(d, maps, {"vda": one, "vdb": one}))
                    self.assertEqual([v for v, _ in found], ["FAIL"])
                    self.assertRegex(found[0][1], rf"^{wrong} partition 3: layout start \d+ ")   # (the disk it's on, by name)

    def test_by_the_plans_mapping_not_its_place(self):
        d = two_disks("vda")
        maps = {"vda": "vdc", "vdb": "vdb"}   # (onto the other's target)
        self.assertEqual(dry(d, plan(d, maps), maps=maps), [])
        self.assertEqual({v for v, _ in dry(d, plan(d, {"vda": "vdb", "vdb": "vdc"}), maps=maps)}, {"FAIL"})
        # The scripts in the other order: still each its own disk's.
        head, a, b, tail = re.split(r"(?=^sfdisk )|(?=^# ---- format)", plan(d, maps), flags=re.M)
        self.assertEqual(dry(d, head + b + a + tail, maps=maps), [])

    def test_a_partition_too_few_or_too_many(self):
        # proxmox9-mirror's drift renumbers the first disk's: another disk's table then has one too
        # many as well as one too few.
        d = dump()
        dumpx.disk(d, "vdb")["partitions"].pop()
        maps = T0.rescue_names(d)
        self.assertEqual(dry(d, plan(d, maps)), [])
        self.assertEqual(dry(d, plan(d, maps, {"vdb": "vda"})), [("FAIL", "vdb: load's table has a partition [3] that the layout hasn't")])
        self.assertEqual(dry(d, plan(d, maps, {"vda": "vdb"})), [("FAIL", "vda: load's table has no partition [3]")])

    def test_each_on_its_own_targets_size(self):
        d = two_disks("vdb")
        t = Sfdisk()
        self.assertEqual(dry(d, plan(d, T0.rescue_names(d)), t, targets={"vda": 20 << 30, "vdb": 13 << 30}), [])
        self.assertEqual(t.sizes, [20 << 30, 13 << 30])
        t = Sfdisk()
        dry(d, plan(d, T0.rescue_names(d)), t, targets={"vda": 20 << 30})   # (none for vdb: its own size)
        self.assertEqual(t.sizes, [20 << 30, dumpx.disk(d, "vdb")["size_bytes"]])

    def test_only_its_own_fitted_partition(self):
        # --fit-largest resizes vdb3 alone: vdb3's size is the fit's, vda3's still the layout's.
        d = dump()
        maps = T0.rescue_names(d)
        fit = dump()
        dumpx.disk(fit, "vdb")["partitions"][-1]["sectors"] -= 2048
        self.assertEqual(dry(d, plan(fit, maps), fitted=["vdb3"]), [])
        self.assertEqual([v for v, _ in dry(d, plan(fit, maps), fitted=["vda3"])], ["FAIL"])
        # And what the fit moved is looked for where it put it, on the disk it did.
        moved = dump()
        dumpx.disk(moved, "vdb")["partitions"][1]["start_lba"] += 8
        self.assertEqual(dry(d, plan(moved, maps), shifts={"vdb2": 8}), [])
        self.assertEqual([v for v, _ in dry(d, plan(moved, maps), shifts={"vda2": 8})], ["FAIL", "FAIL"])

    def test_the_multi_disk_sources_drawn_cases(self):
        # The audit's six (all their tables are sfdisk's): the generator drifts the first disk only.
        differ = 0
        for source in ("debian13-stack", "fedora44-raid", "proxmox9-mirror", "rocky10-raid5", "ubuntu26-raid",
                       "ubuntu26-zfsmirror"):
            src = K.dump(source)
            for seed in range(4):
                d = C.replay(G.generate(source, "gen:" + "0" * 64, src, seed), src)
                maps, first = T0.rescue_names(d), dumpx.disks(d)[0]["name"]
                with self.subTest(source, seed=seed):
                    self.assertEqual(dry(d, plan(d, maps)), [])
                    tables = [{(p["number"], p["start_lba"], p["sectors"]) for p in dk["partitions"]} for dk in dumpx.disks(d)]
                    found = dry(d, plan(d, maps, dict.fromkeys(maps, first)))
                    self.assertEqual({v for v, _ in found}, {"FAIL"} if any(t != tables[0] for t in tables) else set())
                    differ += bool(found)
        self.assertGreater(differ, 12)


class TestHarness(unittest.TestCase):
    """What can't be judged is said so: never a PASS, nor load's FAIL."""

    def setUp(self):
        self.d = two_disks("vda")
        self.maps = T0.rescue_names(self.d)
        self.wrong = plan(self.d, self.maps, {"vda": "vdb"})

    def judge(self, text, tools):
        res = {"id": "c", "code": 0, "out": text, "err": "", "violations": [], "checked": [],
               "maps": [[a, b, 1 << 34] for a, b in self.maps.items()]}
        return T0.judge_one("c", {"source": "debian13-stack", "edits": []}, self.d, {}, res, tools, {})

    def test_a_script_for_no_mapped_disk(self):
        text = plan(self.d, {"vda": "vdb", "vdb": "vdx"})
        v, why = self.judge(text, Sfdisk())
        self.assertEqual((v, len(why)), ("HARNESS", 1))
        self.assertIn("/dev/vdx", why[0])

    def test_a_script_whose_device_cant_be_read(self):
        text = plan(self.d, self.maps).replace("/dev/vdc <<'EOF'", "\"$disk\" <<'EOF'")
        self.assertEqual([t for t, _ in T0.sfdisk_scripts(text)][0], "/dev/vdb")
        v, why = self.judge(text, Sfdisk())
        self.assertEqual((v, len(why)), ("HARNESS", 1))
        self.assertIn('"$disk"', why[0])

    def test_a_warning_on_stderr_hides_nothing(self):
        warn = "GPT PMBR size mismatch (1 != 2) will be corrected by write.\n"
        self.assertEqual(self.judge(plan(self.d, self.maps), Sfdisk(warn))[0], "PASS")
        self.assertEqual(self.judge(self.wrong, Sfdisk(warn))[0], "FAIL")

    def test_a_table_that_isnt_read_back(self):
        for js in ("", "warning\n{}", "[]", "{}", '{"partitiontable": null}', '{"partitiontable": {"partitions": [{"node": "/s/x1"}]}}'):
            with self.subTest(js):
                v, why = self.judge(plan(self.d, self.maps), Sfdisk("sfdisk: what it says\n", js))
                self.assertEqual((v, len(why)), ("HARNESS", 2))
                self.assertIn("vda: sfdisk --json (exit 0)", why[0])
                self.assertIn("what it says", why[0])
        self.assertEqual(self.judge(plan(self.d, self.maps), Sfdisk("cannot open", rc=1))[0], "HARNESS")
        # A blank disk's table has no partitions: that is an answer, and load's is wrong.
        self.assertEqual(self.judge(plan(self.d, self.maps), Sfdisk(js='{"partitiontable": {"label": "gpt"}}'))[0], "FAIL")

    def test_a_finding_outranks_it(self):
        text = self.wrong.replace("# ---- format", "\n".join(script("/dev/vdx", [])) + "\n# ---- format")
        self.assertEqual({v for v, _ in dry(self.d, text)}, {"FAIL", "HARNESS"})
        self.assertEqual(self.judge(text, Sfdisk())[0], "FAIL")


class TestTools(unittest.TestCase):

    def test_stdout_apart(self):
        # The host's tool (none in the source's root): together as ever, or the two apart.
        with tempfile.TemporaryDirectory() as w:
            t = T0.Tools(os.path.join(w, "none"), os.path.join(w, "scratch"))
            argv = ["sh", "-c", "echo out; echo err >&2; exit 3"]
            self.assertFalse(t.has("sh"))
            self.assertEqual(t.run_host_or_mine(argv), (3, "out\nerr\n"))
            self.assertEqual(t.run_host_or_mine(argv, apart=True), (3, "out\n", "err\n"))


if __name__ == "__main__":
    unittest.main()
