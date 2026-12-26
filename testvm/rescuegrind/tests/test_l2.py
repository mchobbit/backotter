"""L2 (testvm/rescuegrind/l2.py and `rg l2`, rescuegrind1.md §4.2, build step RG1-4): the list of
the sources each image can rescue and its check against the specs, the overlay (holt.img_panel
widened, nothing else, t2's own class check passing), the cell names, the overlay clone (never
the checkout, only classes.json changed), the isolated environment rg sets whatever the shell
has, and the pin with the grind world as T2_WORK.  Fixtures in a temporary directory; the real
repository's specs are read, never written."""
import copy
import json
import os
import subprocess
import sys
import tempfile
import unittest
import importlib.machinery
import importlib.util

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
import test_rg   # noqa: E402 (its rg module and its fake farm)
from test_rg import Base, rg, write   # noqa: E402

REPO = test_rg.REPO
_loader = importlib.machinery.SourceFileLoader("l2_under_test", os.path.join(HERE, "..", "l2.py"))
_spec = importlib.util.spec_from_loader("l2_under_test", _loader)
l2 = importlib.util.module_from_spec(_spec)
_loader.exec_module(l2)

FX_CLASSES = {
    "v": 1,
    "holt": {
        "families": {"D": ["deb", "deb-uefi", "pan"], "BSD": ["nb", "nbpan", "fb"], "O": ["offl"]},
        "no_family": ["lone"],
        "img_panel": {"linux": {"guests": ["pan"]}, "netbsd": {"guests": ["nbpan"]}},
        "variants": {"bigger": ["deb"]},
    },
    "policy": {"beside": 2},
    "arm64": {"holt": {"families": {"ARM": ["deb-arm64"]}}},
}
FX_SPEC = {
    "v": 1,
    "kinds": {
        "linux": {"driver": "testvm/holttest1d/ht1.sh", "plat": "linux", "variants_run": ["bigger", "img"]},
        "bsd": {"driver": "testvm/holttest1d/ht1-bsd.sh", "variants_run": ["img"]},
        "offline": {"driver": "testvm/holttest1d/ht1-offline.sh", "plat": "linux", "variants_run": ["bigger"]},
    },
    "entries": {
        "deb": {"kind": "linux"}, "deb-uefi": {"kind": "linux"}, "pan": {"kind": "linux"},
        "nb": {"kind": "bsd", "plat": "netbsd"}, "nbpan": {"kind": "bsd", "plat": "netbsd"},
        "fb": {"kind": "bsd", "plat": "freebsd"}, "offl": {"kind": "offline"},
        "deb-arm64": {"kind": "linux", "plat": "linux-arm64"},
    },
}

FAKE_T2 = r'''#!/usr/bin/env python3
# A stand-in for testvm/test2/t2: records its argv and T2 environment, prints a holt run id.
import json, os, sys
KNOWN = ("T2_MAC_ROOT", "T2_HOST_ROOT", "T2_IMAGES", "T2_WORK", "T2_LEDGER", "T2_COPY_ROOT",
         "T2_HARNESS_STOP", "T2_UNHOLD", "T2_RUN", "T2_CELLS")   # (rg's L2_SCRUB: not what a t2 or a batch above sets)
keep = {k: v for k, v in os.environ.items() if k in KNOWN}
with open(os.environ["RG_TEST_T2_LOG"], "a") as f:
    f.write(json.dumps({"argv": sys.argv[1:], "env": keep}) + "\n")
print("HoltTest2: run t2h-20261210T2100-abcd started")
sys.exit(int(os.environ.get("RG_TEST_T2_RC", "0")))
'''

FAKE_T2_HOST = r'''#!/usr/bin/env python3
# A stand-in for testvm/test2/t2-host tool img pin P...: records its environment, answers as tool_img.py.
import json, os, sys
KNOWN = ("T2_MAC_ROOT", "T2_HOST_ROOT", "T2_IMAGES", "T2_WORK", "T2_LEDGER", "T2_COPY_ROOT",
         "T2_HARNESS_STOP", "T2_UNHOLD", "T2_RUN", "T2_CELLS")   # (as in FAKE_T2)
with open(os.environ["RG_TEST_PIN_LOG"], "w") as f:
    json.dump({"argv": sys.argv[1:], "env": {k: v for k, v in os.environ.items() if k in KNOWN}}, f)
stale = os.environ.get("RG_TEST_PIN_STALE") == "1"
out = {p: {"ok": True, "how": "link", "sha256": "ab" * 32, "bins": {"bko-holt": "cd" * 32},
           "stale": ["bko-holt"] if stale else [], "stale_why": {"bko-holt": "bko-holt: is x, records y"} if stale else {}}
       for p in sys.argv[4:]}
print(json.dumps(out))
'''


def fixture_repo(root, classes=FX_CLASSES, spec=FX_SPEC):
    write(os.path.join(root, "testvm", "test2", "classes.json"), json.dumps(classes, indent=2) + "\n")
    write(os.path.join(root, "testvm", "test2", "holt", "spec.json"), json.dumps(spec, indent=2) + "\n")
    write(os.path.join(root, "testvm", "test2", "t2"), FAKE_T2, 0o755)
    g = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-C", root]
    subprocess.run(["git", "init", "-q", root], check=True)
    subprocess.run(g + ["add", "-A"], check=True)
    subprocess.run(g + ["commit", "-qm", "fixture"], check=True)
    return subprocess.run(g + ["rev-parse", "HEAD"], check=True, capture_output=True, text=True).stdout.strip()


class List(unittest.TestCase):
    def test_the_committed_list_is_what_the_specs_say(self):
        self.assertEqual(l2.check(REPO, l2.TSV), [], "testvm/rescuegrind/l2.py list --write")

    def test_the_real_list(self):
        rows = l2.derive(REPO)
        classes = l2.load_json(os.path.join(REPO, l2.CLASSES))
        by = {r["source"]: r for r in rows}
        self.assertEqual(set(by), l2.sources_of(classes))
        self.assertEqual({g for g, r in by.items() if r["status"] == "panel"}, set(l2.panel_of(classes)))
        for g in ("redox", "sculpt2610"):
            self.assertEqual((by[g]["status"], by[g]["kind"]), ("out", "offline"))
        for r in rows:
            if r["status"] == "wide":
                self.assertIn(r["platform"], l2.PLATS)
            if r["platform"] == "linux-arm64":
                self.assertEqual(r["status"], "out")

    def test_derive_a_fixture(self):
        rows = l2.derive(classes=FX_CLASSES, spec=FX_SPEC)
        got = {r["source"]: (r["platform"], r["status"], r["kind"]) for r in rows}
        self.assertEqual(got, {"deb": ("linux", "wide", "linux"), "deb-uefi": ("linux", "wide", "linux"),
                               "pan": ("linux", "panel", "linux"), "offl": ("linux", "out", "offline"),
                               "lone": ("?", "out", "?"), "fb": ("freebsd", "wide", "bsd"),
                               "nb": ("netbsd", "wide", "bsd"), "nbpan": ("netbsd", "panel", "bsd"),
                               "deb-arm64": ("linux-arm64", "out", "linux")})
        self.assertEqual([r["source"] for r in rows],
                         ["pan", "deb", "deb-uefi", "offl", "fb", "nbpan", "nb", "lone", "deb-arm64"])
        why = {r["source"]: r["why"] for r in rows}
        self.assertIn("no +img", why["offl"])
        self.assertIn("no linux-arm64 rescue image", why["deb-arm64"])
        self.assertIn("no holt/spec.json entry", why["lone"])

    def test_a_panel_source_on_another_platform_is_an_error(self):
        c = copy.deepcopy(FX_CLASSES)
        c["holt"]["img_panel"]["netbsd"]["guests"].append("fb")
        with self.assertRaises(l2.L2Error):
            l2.derive(classes=c, spec=FX_SPEC)

    def test_tsv_round_trip_and_check(self):
        with tempfile.TemporaryDirectory() as t:
            fixture_repo(t)
            tsv = os.path.join(t, "img-wide.tsv")
            rows = l2.derive(t)
            l2.write_tsv(rows, tsv)
            self.assertEqual(l2.read_tsv(tsv), rows)
            self.assertEqual(l2.check(t, tsv), [])
            with open(tsv) as f:
                text = f.read().replace("netbsd\tnb\twide", "netbsd\tnb\tout")
            write(tsv, text)
            self.assertEqual(l2.check(t, tsv), ["nb: status 'out' -> 'wide'"])
            write(tsv, "\n".join(x for x in text.splitlines() if "\tfb\t" not in x) + "\n")
            self.assertTrue(any(x.startswith("fb: not in the list") for x in l2.check(t, tsv)))
            write(tsv, "platform\tsource\n")
            with self.assertRaises(l2.L2Error):
                l2.read_tsv(tsv)


class Overlay(unittest.TestCase):
    def test_only_img_panel_widens(self):
        rows = l2.derive(classes=FX_CLASSES, spec=FX_SPEC)
        before = copy.deepcopy(FX_CLASSES)
        ov = l2.overlay(FX_CLASSES, rows)
        self.assertEqual(FX_CLASSES, before)
        self.assertEqual(ov["holt"]["img_panel"], {"linux": {"guests": ["pan", "deb", "deb-uefi"]},
                                                   "netbsd": {"guests": ["nbpan", "nb"]},
                                                   "freebsd": {"guests": ["fb"]}})
        self.assertTrue(l2.only_panel_changed(FX_CLASSES, ov))
        self.assertEqual(l2.overlay(ov, rows), ov)
        self.assertEqual(l2.dumps(ov), l2.dumps(json.loads(l2.dumps(ov))))
        worse = copy.deepcopy(ov)
        worse["policy"]["beside"] = 3
        self.assertFalse(l2.only_panel_changed(FX_CLASSES, worse))
        worse = copy.deepcopy(ov)
        worse["holt"]["variants"]["img"] = ["deb"]
        self.assertFalse(l2.only_panel_changed(FX_CLASSES, worse))

    def test_an_unknown_wide_source_is_refused(self):
        rows = l2.derive(classes=FX_CLASSES, spec=FX_SPEC) + [
            {"platform": "linux", "source": "ghost", "status": "wide", "kind": "linux", "why": "x"}]
        with self.assertRaises(l2.L2Error):
            l2.overlay(FX_CLASSES, rows)

    def test_the_real_overlay_passes_t2s_class_check(self):
        sys.path.insert(0, os.path.join(REPO, "testvm", "test2"))
        try:
            from t2lib import plan
        finally:
            sys.path.pop(0)
        base = l2.load_json(os.path.join(REPO, l2.CLASSES))
        ov = l2.overlay(base, l2.derive(REPO))
        self.assertTrue(l2.only_panel_changed(base, ov))
        self.assertEqual(plan.check_classes(plan.Ctx(REPO, options={"classes": ov})),
                         plan.check_classes(plan.Ctx(REPO, options={"classes": base})))
        n = sum(len(e["guests"]) for e in ov["holt"]["img_panel"].values())
        rows = l2.derive(REPO)
        self.assertEqual(n, sum(1 for r in rows if r["status"] in ("panel", "wide")))


class Cells(unittest.TestCase):
    rows = l2.derive(classes=FX_CLASSES, spec=FX_SPEC)

    def test_names(self):
        self.assertEqual(l2.cells(["all"], self.rows), ["deb+img", "deb-uefi+img", "fb+img", "nb+img"])
        self.assertEqual(l2.cells(["netbsd", "deb+img", "deb"], self.rows), ["deb+img", "nb+img"])
        self.assertEqual(l2.cells(["pan"], self.rows), ["pan+img"])
        self.assertEqual(l2.cells(["openbsd"], self.rows), [])

    def test_refusals(self):
        for t in ("offl", "deb-arm64+img", "nosuch", "deb+bigger"):
            with self.assertRaises(l2.L2Error, msg=t):
                l2.cells([t], self.rows)
        with self.assertRaises(l2.L2Error):
            l2.cells(["pan"], self.rows, panel_too=False)
        try:
            l2.cells(["offl"], self.rows)
        except l2.L2Error as e:
            self.assertIn("no +img", str(e))


class RgL2(Base):
    def setUp(self):
        super().setUp()
        self.fx = os.path.join(self.t, "fxrepo")
        os.makedirs(self.fx)
        self.commit = fixture_repo(self.fx)
        self.notes = os.path.join(self.t, "notes")
        self.t2log = os.path.join(self.t, "t2.log")

    def make_clone(self):
        rc, out, err = self.cli("l2", "tree", "--label", "t", "--notes", self.notes, "--repo", self.fx)
        self.assertEqual(rc, 0, out + err)
        return os.path.join(self.notes, "t2-tree")

    def git(self, cwd, *a):
        return subprocess.run(["git", "-C", cwd] + list(a), capture_output=True, text=True, check=True).stdout

    def test_the_clone_has_the_overlay_and_nothing_else(self):
        tree = self.make_clone()
        self.assertEqual(self.git(tree, "rev-parse", "HEAD").strip(), self.commit)
        self.assertEqual(self.git(tree, "status", "--porcelain").splitlines(), [" M testvm/test2/classes.json"])
        self.assertEqual(self.git(self.fx, "status", "--porcelain"), "")
        with open(os.path.join(tree, "testvm", "test2", "classes.json")) as f:
            ov = json.load(f)
        self.assertEqual(ov["holt"]["img_panel"]["linux"]["guests"], ["pan", "deb", "deb-uefi"])
        self.assertTrue(l2.only_panel_changed(FX_CLASSES, ov))
        with open(os.path.join(self.notes, "t2-tree.json")) as f:
            meta = json.load(f)
        self.assertEqual(meta["commit"], self.commit)
        self.assertEqual(meta["classes_sha256"], rg.sha256_file(os.path.join(tree, "testvm", "test2", "classes.json")))
        write(os.path.join(tree, "stray.txt"), "x")   # (a second tree run cleans the clone)
        self.make_clone()
        self.assertFalse(os.path.exists(os.path.join(tree, "stray.txt")))
        with open(os.path.join(self.notes, "t2-tree.json")) as f:
            self.assertEqual(json.load(f)["classes_sha256"], meta["classes_sha256"])

    def test_the_clone_is_never_the_checkout_nor_someone_elses_dir(self):
        with self.assertRaises(rg.Refused):
            rg.l2_tree("t", "HEAD", notes=os.path.join(self.fx, "sub"), repo=self.fx, out=lambda *a: None)
        other = os.path.join(self.t, "other")
        os.makedirs(os.path.join(other, "t2-tree"))
        write(os.path.join(other, "t2-tree", "mine.txt"), "someone's")
        with self.assertRaises(rg.Refused):
            rg.l2_tree("t", "HEAD", notes=other, repo=self.fx, out=lambda *a: None)
        self.assertTrue(os.path.exists(os.path.join(other, "t2-tree", "mine.txt")))

    def test_run_sets_the_isolated_world_whatever_the_shell_has(self):
        self.make_clone()
        rc, out, err = self.cli("l2", "run", "netbsd", "deb", "--hosts", "h1,h2", "--label", "t", "--notes", self.notes,
                                "--no-pin", extra={"RG_TEST_T2_LOG": self.t2log, "T2_MAC_ROOT": "/real/test2",
                                                   "T2_HOST_ROOT": "/bkoscratch/test2", "T2_WORK": "/real/work",
                                                   "T2_HARNESS_STOP": "9"})
        self.assertEqual(rc, 0, out + err)
        with open(self.t2log) as f:
            call = json.loads(f.readline())
        self.assertEqual(call["argv"], ["HoltTest2", "deb+img", "nb+img", "--hosts", "h1,h2", "--harness-stop", "4"])
        self.assertEqual(call["env"], {"T2_MAC_ROOT": os.path.join(self.notes, "t2"),
                                       "T2_HOST_ROOT": "/bkoscratch/rg-t/t2",
                                       "T2_IMAGES": "/home/m/backotter-work/rg-t/images"})
        with open(os.path.join(self.notes, "out", "l2.jsonl")) as f:
            rec = json.loads(f.readline())
        self.assertEqual((rec["word"], rec["run"], rec["rc"], rec["commit"]), ("run", "t2h-20261210T2100-abcd", 0, self.commit))
        rc, out, err = self.cli("l2", "plan", "all", "--hosts", "h1", "--label", "t", "--notes", self.notes, "--json",
                                extra={"RG_TEST_T2_LOG": self.t2log, "RG_TEST_T2_RC": "1"})
        self.assertEqual(rc, 1, out + err)
        with open(self.t2log) as f:
            call = json.loads(f.readlines()[-1])
        self.assertEqual(call["argv"], ["HoltTest2", "deb+img", "deb-uefi+img", "fb+img", "nb+img", "plan",
                                        "--hosts", "h1", "--json"])

    def test_dry_run_starts_nothing_and_names_the_pins(self):
        self.make_clone()
        rc, out, err = self.cli("l2", "run", "fb", "deb", "--hosts", "h1,h2", "--label", "t", "--notes", self.notes,
                                "--tree", "~/backotter-work/rg1-wt", "--dry-run", extra={"RG_TEST_T2_LOG": self.t2log})
        self.assertEqual(rc, 0, out + err)
        self.assertFalse(os.path.exists(self.t2log))
        self.assertIn("pin on h1: rg l2 pin linux freebsd --label t --tree '~/backotter-work/rg1-wt'", out)
        self.assertIn("pin on h2:", out)

    def test_pins_need_one_host_a_platform(self):
        self.make_clone()
        calls = []

        def fake_remote(host, argv, tree, timeout, capture=False):
            calls.append((host, argv, tree))
            have = {"h1": ["linux"], "h2": ["freebsd"]}.get(host, [])
            text = "".join(f"pin {q}: ok, link\n" if q in have else f"pin {q}: refused: no test image\n"
                           for q in argv[2:argv.index("--label")])
            return (0 if len(have) == 1 else 1), text, ""
        args = rg.parser().parse_args(["l2", "run", "fb", "deb", "--hosts", "h1,h2", "--label", "t",
                                       "--notes", self.notes, "--tree", "T"])
        lines = []
        saved = (rg.run_remote, rg.l2_stream, os.environ.get("HOME"))
        rg.run_remote, rg.l2_stream = fake_remote, lambda cmd, env, out: (0, "t2h-x")
        os.environ["HOME"] = self.home
        try:
            self.assertEqual(rg.l2_word(args, "t", False, out=lines.append), 0, lines)
            self.assertEqual([c[0] for c in calls], ["h1", "h2"])
            self.assertEqual(calls[0][1], ["l2", "pin", "linux", "freebsd", "--label", "t", "--tree", "T"])
            args.hosts = "h1,h3"
            self.assertEqual(rg.l2_word(args, "t", False, out=lines.append), 1)
            self.assertIn("could pin the grind images of freebsd", lines[-1])
        finally:
            rg.run_remote, rg.l2_stream = saved[0], saved[1]
            os.environ["HOME"] = saved[2]

    def test_refusals(self):
        rc, out, err = self.cli("l2", "run", "deb", "--hosts", "h1", "--label", "t", "--notes", self.notes, "--no-pin")
        self.assertEqual(rc, 2)
        self.assertIn("rg l2 tree first", err)
        tree = self.make_clone()
        for cells, why in ((["offl"], "no +img"), (["nosuch"], "no HoltTest2 source")):
            rc, out, err = self.cli("l2", "plan", *cells, "--hosts", "h1", "--label", "t", "--notes", self.notes)
            self.assertEqual(rc, 2)
            self.assertIn(why, err)
        with open(os.path.join(tree, "testvm", "test2", "classes.json"), "a") as f:
            f.write(" ")
        rc, out, err = self.cli("l2", "plan", "deb", "--hosts", "h1", "--label", "t", "--notes", self.notes)
        self.assertEqual(rc, 2)
        self.assertIn("not the overlay", err)
        self.make_clone()
        write(os.path.join(tree, "untracked.py"), "x")
        rc, out, err = self.cli("l2", "plan", "deb", "--hosts", "h1", "--label", "t", "--notes", self.notes)
        self.assertEqual(rc, 2)
        self.assertIn("beyond the overlay", err)
        rc, out, err = self.cli("--host", "h1", "l2", "run", "deb", "--hosts", "h1", "--label", "t")
        self.assertEqual(rc, 2)
        self.assertIn("l2 pin only", err)

    def test_pin_takes_the_grind_world_as_work(self):
        w = self.init()
        write(os.path.join(self.tree, "testvm", "test2", "t2-host"), FAKE_T2_HOST, 0o755)
        log = os.path.join(self.t, "pin.json")
        rc, out, err = self.cli("l2", "pin", "linux", "haiku", "--label", "t", "--tree", self.tree,
                                extra={"RG_TEST_PIN_LOG": log, "T2_WORK": "/real/work", "T2_HOST_ROOT": self.hr})
        self.assertEqual(rc, 0, out + err)
        with open(log) as f:
            got = json.load(f)
        self.assertEqual(got["argv"], ["tool", "img", "pin", "linux", "haiku"])
        self.assertEqual(got["env"], {"T2_WORK": w.root, "T2_HOST_ROOT": w.t2_host_root, "T2_IMAGES": w.images})
        self.assertIn("pin linux: ok, link", out)
        rc, out, err = self.cli("l2", "pin", "linux", "--label", "t", "--tree", self.tree,
                                extra={"RG_TEST_PIN_LOG": log, "RG_TEST_PIN_STALE": "1"})
        self.assertEqual(rc, 1, out + err)
        self.assertIn("bins-stale", out)
        rc, out, err = self.cli("l2", "pin", "linux-arm64", "--label", "t", "--tree", self.tree)
        self.assertEqual(rc, 2)
        self.env["RG_REAL_HOST_ROOT"] = w.t2_host_root
        rc, out, err = self.cli("l2", "pin", "linux", "--label", "t", "--tree", self.tree, extra={"RG_TEST_PIN_LOG": log})
        self.assertEqual(rc, 2, out + err)
        self.assertIn("real t2 host root", err)


if __name__ == "__main__":
    unittest.main()
