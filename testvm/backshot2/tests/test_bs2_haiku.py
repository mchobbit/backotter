"""BackShot2's tier 1 for Haiku (A6; docs/design/bs2-all.md): haiku6 is a built source whose
cases run through ht1-bsd.sh's case mode (testvm/backshot2/ht1-bsd-bs2-haiku.sh), with no
preparation (sources.no_prep()): bs2-host source takes its corpus dump, a case's bko-holt is
Haiku's own (no HT_HOLT), its rows are keyed to Haiku's binaries too, bs2 plans its tier 1
(none at tier 2: BIOS), and the hooks do what the case asks and refuse what isn't built.
The hooks run in bash with every host tool (ssh, QEMU) stood in; nothing here reaches a host."""

import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
import corpus_cases as K  # noqa: E402
from test_bs2_hosts import load_bs2, load_host  # noqa: E402
from bs2lib import allrun as AR, case as C, sources as S, space as SP, tier1 as T1  # noqa: E402

BS2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(BS2)
HOOK = os.path.join(BS2, "ht1-bsd-bs2-haiku.sh")
BSD = os.path.join(TESTVM, "holttest1d", "ht1-bsd.sh")
HOST = os.path.join(BS2, "bs2-host")
sys.path.insert(0, os.path.join(TESTVM, "test2"))
from t2lib import keys  # noqa: E402

B = load_bs2()
G = "haiku6"


class Classes(unittest.TestCase):
    def test_built_through_the_case_mode(self):
        c = S.classify(G)
        self.assertEqual((c.status, c.piece), (S.BUILT, None), c)
        self.assertIn("ht1-bsd.sh's case mode", c.why)
        self.assertIn(G, S.built())
        self.assertIn(G, S.others())
        self.assertNotIn(G, S.tier0_only())
        self.assertTrue(S.no_prep(G))
        self.assertEqual(S.platform(G), "haiku")
        for g in ("debian13", "alpine324", "redox", "sculpt2610", "nosuch"):   # (the BSDs' and illumos' are no_prep() too)
            self.assertFalse(S.no_prep(g), g)
            self.assertEqual(S.platform(g), "linux", g)

    def test_seconds_and_space(self):
        # (HoltTest1's whole run: nothing reused.)
        wall = S.holt_rows()[G][0]
        self.assertEqual(S.secs(G, 1), (max(S.FLOOR_S, int(round(wall))), "est."))
        self.assertEqual(SP.estimate(G), (0, 1 << 20, "measured"))

    def test_planned_at_tier_1_not_skipped(self):
        self.assertIn(G, B.OTHER_SOURCES)
        self.assertNotIn(G, B.TIER0_SOURCES)
        self.assertEqual(B.n_of(20, G), 20)
        self.assertEqual(B.tier2_of(G, list(B.SOURCES)), 0)   # (BIOS)
        self.assertNotIn(G, B.UEFI)
        sk = AR.skipped(S.table())
        self.assertNotIn(G, {x["name"] for x in sk})
        cnt = AR.counts(list(B.SOURCES), B.tier2_of, B.ALPINE_SOURCES, B.TIER0_SOURCES)
        self.assertEqual(cnt[G], (AR.T0, AR.T1, 0))
        self.assertIn((G, 1, 0), B.jobs_of([G], 20))
        self.assertFalse([j for j in B.jobs_of([G], 20) if j[1] == 2])

    def test_driver_is_ht1(self):
        self.assertEqual(T1.driver(G, TESTVM, BS2), os.path.join(TESTVM, "holttest1d", "ht1.sh"))
        with open(os.path.join(TESTVM, "holttest1d", "ht1.sh")) as f:
            self.assertRegex(f.read(), r"(?m)^\s*freebsd\*.*\|haiku\*\)\n\s*exec .*/ht1-bsd\.sh")


class Host(unittest.TestCase):
    def setUp(self):
        self.H = load_host()
        self.tmp = tempfile.mkdtemp()
        for p in (mock.patch.object(self.H, "ROOT", f"{self.tmp}/root"), mock.patch.object(self.H, "WORK", f"{self.tmp}/w")):
            p.start()
            self.addCleanup(p.stop)
        self.addCleanup(shutil.rmtree, self.tmp)

    def test_holt_is_haikus_own(self):
        self.assertIsNone(self.H.holt_for(G))
        self.assertEqual(self.H.holt_for("debian13"), self.H.holt_bin())

    def test_bins_name_haikus_builds(self):
        hb, bb = f"{self.tmp}/hb", f"{self.tmp}/bb"
        for d, f, data in ((hb, "haiku/bko-holt", b"holt"), (bb, "haiku/rustic-bko", b"rustic")):
            os.makedirs(os.path.dirname(f"{d}/{f}"), exist_ok=True)
            with open(f"{d}/{f}", "wb") as fh:
                fh.write(data)
        with mock.patch.dict(os.environ, {"HT_HOLT_BIN": hb, "HT_BKO_BIN": bb}):
            b = self.H.bins(G)
            self.assertEqual(set(self.H.bins("debian13")), set(self.H.bins()))
        import hashlib
        self.assertEqual(b["haiku/bko-holt"], "sha256:" + hashlib.sha256(b"holt").hexdigest())
        self.assertEqual(b["haiku/rustic-bko"], "sha256:" + hashlib.sha256(b"rustic").hexdigest())
        self.assertIn("linux/bko-holt", b)
        self.assertNotIn("haiku/bko-holt", self.H.bins("debian13"))

    def test_source_takes_the_corpus_dump(self):
        d = self.H.source_dir(G)
        os.makedirs(d)
        a = mock.Mock(source=G, tools=False, drop_tools=False, force=False)
        with mock.patch.object(self.H.os, "geteuid", return_value=0), \
                mock.patch.object(self.H, "generation", return_value="gen:abc"), \
                mock.patch.object(self.H, "prepare_with_ht1", side_effect=AssertionError("no preparation")), \
                mock.patch("builtins.print") as pr:
            self.H.cmd_source(a)
            self.assertIn("no preparation", pr.call_args[0][0])
            with open(f"{d}/src.json") as f, open(os.path.join(S.CORPUS, G, "src.json")) as g:
                self.assertEqual(f.read(), g.read())
            with open(f"{d}/gen") as f:
                self.assertEqual(f.read(), "gen:abc\n")
            self.H.cmd_source(a)
            self.assertIn("ready (its corpus dump), at gen:abc", pr.call_args[0][0])
            # A corpus dump that changed under the same guest: copied again.
            with open(f"{d}/src.json", "w") as f:
                f.write("{}")
            self.H.cmd_source(a)
            self.assertIn("no preparation", pr.call_args[0][0])
            with open(f"{d}/src.json") as f, open(os.path.join(S.CORPUS, G, "src.json")) as g:
                self.assertEqual(f.read(), g.read())

    def test_tier1_passes_no_ht_holt(self):
        seen = {}

        def run(argv, env=None, **kw):
            seen["argv"], seen["env"] = argv, env
            return mock.Mock(returncode=2)
        with mock.patch.object(T1.subprocess, "run", side_effect=run), mock.patch.dict(os.environ, {"HT_HOLT": "/linux/bko-holt"}):
            T1.run_once({"source": G, "edits": []}, "c1", G, 1, "r1", 2943, BS2, TESTVM, f"{self.tmp}/root", None)
        self.assertNotIn("HT_HOLT", seen["env"])
        self.assertEqual(seen["env"]["HT_VARIANT"], "bs2")
        self.assertEqual(seen["argv"][:2], [os.path.join(TESTVM, "holttest1d", "ht1.sh"), G])
        with mock.patch.object(T1.subprocess, "run", side_effect=run):
            T1.run_once({"source": "debian13", "edits": []}, "c2", "debian13", 1, "r1", 2943, BS2, TESTVM, f"{self.tmp}/root", "/x/bko-holt")
        self.assertEqual(seen["env"]["HT_HOLT"], "/x/bko-holt")


class Blocks(unittest.TestCase):
    """ht1-bsd.sh's case mode is `# t2-only: bs2` blocks only, so no Test2 holt cell keys it."""

    def setUp(self):
        with open(BSD, "rb") as f:
            self.data = f.read()

    def test_every_bs2_line_is_in_a_bs2_block(self):
        glob, lines = None, []
        for line in self.data.decode().splitlines():
            m = re.match(r"^\s*#\s*t2-only:\s*(\S+)\s*$", line)
            if m:
                glob = m.group(1)
                continue
            if re.match(r"^\s*#\s*t2-only-end\s*$", line):
                glob = None
                continue
            if re.search(r"\bBS2_|\bbs2_|ht1-bsd-bs2", line) and glob != "bs2":
                lines.append(line)
        self.assertEqual(lines, [])
        self.assertGreaterEqual(self.data.count(b"# t2-only: bs2"), 7)

    def test_the_cells_key_nothing_of_it(self):
        bs2 = re.compile(rb"(?ms)^[ \t]*# t2-only: bs2\n.*?^[ \t]*# t2-only-end\n")
        without = bs2.sub(b"", self.data)
        for v in (None, "bigger", "oneshot", "img", "json", "espfmt", "img-espfmt"):
            self.assertEqual(keys.only_text(self.data, v), keys.only_text(without, v), v)
            self.assertNotIn(b"BS2_RUN", keys.only_text(self.data, v), v)
        self.assertIn(b"bs2_wrap", keys.only_text(self.data, "bs2"))
        self.assertTrue(fnmatch.fnmatchcase("bs2", "bs2"))

    def test_the_hooks_it_calls_are_defined(self):
        with open(HOOK) as f:
            hook = f.read()
        # (A hook ht1-bsd.sh calls only when `declare -F` finds it, bs2_targets, is optional.)
        optional = set(re.findall(rb"declare -F (bs2_[a-z_]+)", self.data))
        for fn in set(re.findall(rb"\b(bs2_[a-z_]+)\b", self.data)) - optional:
            self.assertRegex(hook, rf"(?m)^{fn.decode()}\(\) \{{", fn)

    def test_syntax(self):
        for f in (HOOK, BSD):
            r = subprocess.run(["bash", "-n", f], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


# The hooks with ht1-bsd.sh's helpers stood in: say/ok/bad as its own, each of ssh's
# (sshk, shk, put), QEMU's (resc_up, vm_down, size_of) and the rescuer's helpers logged to
# CALLS, sshk answering a snapshot list for `snapshots --json` and a listing for list_tree's.
STUBS = r'''
fails=0 hfails=0
say() { echo "$*" >> "$R/report.txt"; }
ok() { say "PASS $*"; }
bad() { say "FAIL $*"; fails=$((fails + 1)); }
harness() { bad "$*"; }
ht_die() { echo "die: $*" >&2; exit 2; }
calls() { echo "$*" >> "$R/calls"; }
resc_up() { calls "resc_up $*"; }
vm_down() { calls "vm_down $1"; }
rescuer_ready() { calls "rescuer_ready $1"; }
mount_script() { calls "mount_script $1 $2 $3"; echo "mkdir -p $3; mount -ro -t bfs /dev/disk/scsi/2/0/0/0 $3"; }
umount_script() { echo "unmount $2"; }
list_tree() { echo "LIST $1"; }
size_of() { echo "${SIZE:-17179869184}"; }
shk() { calls "shk $(cat | tr '\n' ';')"; }
put() { calls "put $(basename "$2") $3"; }
sshk() {
    shift; calls "sshk $*"
    case $* in
        *"snapshots --json"*) echo "${SNAPS_JSON:-[]}" ;;
        "LIST "*) echo "listing" ;;
        *"du -sh"*) printf '1M\t/boot/home/repo\n' ;;
    esac
}
'''


class Hooks(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.t)
        self.R = f"{self.t}/R"
        os.makedirs(f"{self.R}/dumps")
        os.makedirs(f"{self.R}/logs")
        os.makedirs(f"{self.R}/tmp")
        # A case of the corpus: one target 512 bytes bigger, three snapshots, the second restored.
        cs = [c for c in K.cases(G) if c["edits"] and c.get("snapshots")]
        self.case = dict(cs[0], name="h1")
        self.cpath = f"{self.t}/h1.case"
        C.write(self.cpath, self.case)
        shutil.copy(os.path.join(S.CORPUS, G, "src.json"), f"{self.R}/dumps/src.json")

    def bash(self, script, **env):
        e = dict(os.environ, **dict(dict(BS2_CASE=self.cpath, BS2_NAME="h1", BS2_HOST=HOST), **env))
        pre = f'R={self.R}; n=1; imgs=({self.t}/haiku6.qcow2); fw=(); rfw=(); s_resc=(); all_src=(--disk src-0); ' \
              f'RH=/boot/home; RESC={self.R}/rescuer.qcow2; rkey=/k; PHASES=(source backup rebuild verify); BACKUP_STATE=""\n'
        return subprocess.run(["bash", "-c", f'{STUBS}\n{pre}. "{HOOK}"\n{script}'], capture_output=True, text=True, env=e)

    def report(self):
        with open(f"{self.R}/report.txt") as f:
            return f.read()

    def calls(self):
        try:
            with open(f"{self.R}/calls") as f:
                return f.read()
        except OSError:
            return ""

    def test_refusals_at_the_start(self):
        for env, why in (({"BS2_TIER": "2"}, "tier 1 only"), ({"BS2_PREPARE": "1"}, "no preparation"),
                         ({"HT_RESUME": "1"}, "plain run"), ({"BS2_HOST": ""}, "needs BS2_CASE")):
            r = self.bash("echo sourced", **env)
            self.assertEqual(r.returncode, 2, (env, r.stdout))
            self.assertIn(why, r.stderr)

    def test_after_source_then_the_rebuilds_and_the_judges_args(self):
        r = self.bash('bs2_after_source; echo "fails=$fails"\n'
                      'bs2_dump_as drifted\n'
                      'grow=0; bs2_grow; echo "grow=$grow"\n'
                      'echo \'[{"snapshots": [{"id": "c3", "time": "2026-12-20T10:03:00Z"}, {"id": "a1", "time": "2026-12-20T10:01:00Z"},'
                      ' {"id": "b2", "time": "2026-12-20T10:02:00Z"}]}]\' > $R/bs2-snapshots.json\n'
                      'map=(--map a=b); repo=(--repo x --snapshot latest:/mnt/src); bs2_load_args; '
                      'echo "repo=${repo[*]}"; echo "map=${map[*]}"\n'
                      'grow=(); bs2_judge_args; echo "judge=${grow[*]}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("fails=0", r.stdout)
        self.assertIn("PASS the case's 1 edits applied to the fresh dump (targets 17179869696", self.report())
        self.assertIn("grow=512", r.stdout)
        self.assertIn("repo=--repo x --snapshot b2:/mnt/src", r.stdout)   # (the second, by time)
        self.assertIn("map=--map a=b", r.stdout)
        self.assertIn("judge=--expect --grow 512", r.stdout)
        with open(f"{self.R}/dumps/src.json") as f, open(f"{self.R}/dumps/drifted.json") as g:
            self.assertEqual(json.load(f), json.load(g))
        with open(f"{self.R}/dumps/live.json") as f, open(os.path.join(S.CORPUS, G, "src.json")) as g:
            self.assertEqual(json.load(f), json.load(g))

    def test_grow_refuses_a_smaller_or_uneven_target(self):
        r = self.bash("bs2_after_source; grow=0; bs2_grow; echo rc=$? grow=$grow", SIZE=str(17179869696 + 4096))
        self.assertIn("rc=1 grow=0", r.stdout)
        self.assertIn("FAIL bs2: a target smaller than its disk", self.report())
        with open(f"{self.R}/bs2-info.sh", "w") as f:
            f.write("BS2_SNAPS=1 BS2_RESTORE=0\nBS2_CONTENT=0\nBS2_TARGETS=(17179869696 17179870208)\n")
        r = self.bash("n=2; imgs+=(x); grow=0; bs2_grow; echo rc=$? grow=$grow")
        self.assertIn("rc=1 grow=0", r.stdout)
        self.assertIn("grow its disks by different amounts", self.report())

    def test_info_is_checked(self):
        for bad_line, why in (("BS2_SNAPS=0 BS2_RESTORE=0", "BS2_SNAPS '0'"), ("BS2_SNAPS=2 BS2_RESTORE=2", "BS2_RESTORE '2'"),
                              ("BS2_SNAPS='1+1' BS2_RESTORE=0", "BS2_SNAPS '1+1'"), ("BS2_TARGETS=(1 2)", "2 targets for 1 disks"),
                              ("BS2_TARGETS=(x)", "a target of 'x' bytes"), ("BS2_CONTENT=7", "BS2_CONTENT '7'")):
            with open(f"{self.R}/bs2-info.sh", "w") as f:
                f.write(f"BS2_SNAPS=1 BS2_RESTORE=0\nBS2_TARGETS=(17179869184)\nBS2_CONTENT=0\n{bad_line}\n")
            r = self.bash('bs2_info_load; echo "rc=$? why=$BS2_WHY"')
            self.assertIn("rc=1", r.stdout, bad_line)
            self.assertIn(why, r.stdout, bad_line)

    def test_content_drift_is_a_fail_and_nothing_runs(self):
        c = dict(self.case, content={"recipe": "none", "seed": 3})
        C.write(self.cpath, c)
        stub = f"{self.t}/host"
        with open(stub, "w") as f:   # (bs2-host apply stood in: a case with content; python3 runs it)
            f.write("import shutil, sys\nshutil.copy(sys.argv[3], sys.argv[4])\n"
                    "print('BS2_TARGETS=(17179869184)\\nBS2_SNAPS=1 BS2_RESTORE=0\\nBS2_CONTENT=1')\n")
        r = self.bash('bs2_plain_backup() { echo PLAIN-BACKUP; }\n'
                      'bs2_after_source; bs2_phase_backup; echo "state=$BACKUP_STATE fails=$fails"', BS2_HOST=stub)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("PLAIN-BACKUP", r.stdout)
        self.assertIn("state=failed fails=1", r.stdout)
        self.assertIn("FAIL bs2: content drift isn't built for Haiku", self.report())
        self.assertIn("note: backup not run: bs2: content drift", self.report())
        # A run from backup on: the backup's own FAIL.
        r = self.bash('bs2_plain_backup() { echo PLAIN-BACKUP; }\nPHASES=(backup rebuild verify); '
                      'bs2_phase_backup; echo "state=$BACKUP_STATE fails=$fails"', BS2_HOST=stub)
        self.assertIn("state=failed fails=1", r.stdout)

    def test_snapshot_rounds(self):
        js = json.dumps([{"snapshots": [{"id": f"s{i}", "time": f"2026-12-20T10:0{i}:00Z"} for i in range(3)]}])
        r = self.bash('bs2_plain_backup() { say "== backup"; BACKUP_STATE=ok; calls PLAIN-BACKUP; }\n'
                      'bs2_after_source; bs2_phase_backup; echo "state=$BACKUP_STATE fails=$fails"; bs2_snapshot',
                      SNAPS_JSON=js)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("state=ok fails=0", r.stdout)
        self.assertIn("s1:/mnt/src", r.stdout)
        calls = self.calls()
        self.assertEqual(calls.count("PLAIN-BACKUP"), 1)
        self.assertEqual(calls.count("backup --set-atime yes /mnt/src"), 2)   # (snapshots 2 and 3)
        self.assertEqual(calls.count("sshk LIST /mnt/src"), 1)                # (at snapshot 1, the restored one)
        self.assertIn("put r1 /mnt/src/srv/bs2/rounds/r1", calls)
        self.assertIn("put r2 /mnt/src/srv/bs2/rounds/r2", calls)
        self.assertIn("put changing /mnt/src/srv/bs2/rounds/changing", calls)
        self.assertIn("mount -t bfs /dev/disk/scsi/2/0/0/0 /mnt/src", calls)   # (read-write, for the changes)
        self.assertIn("mount_script " + f"{self.R}/dumps/src.json", calls)
        with open(f"{self.R}/dumps/src.json") as f, open(f"{self.R}/dumps/live.json") as g:
            self.assertEqual(f.read(), g.read())   # (the backup mounts the source by its own dump)
        with open(f"{self.R}/src.listing") as f:
            self.assertEqual(f.read(), "listing\n")
        rep = self.report()
        self.assertIn("PASS rustic-bko backup 3 of 3", rep)
        self.assertIn("PASS 3 snapshots in the repository; load restores s1:/mnt/src", rep)

    def test_snapshot_rounds_short_of_snapshots_fail(self):
        js = json.dumps([{"id": "s0", "time": "2026-12-20T10:00:00Z"}])
        r = self.bash('bs2_plain_backup() { say "== backup"; BACKUP_STATE=ok; }\n'
                      'bs2_after_source; bs2_phase_backup; echo "state=$BACKUP_STATE fails=$fails"', SNAPS_JSON=js)
        self.assertIn("state=failed fails=1", r.stdout)
        self.assertIn("lists 1 snapshots, the case took 3", self.report())

    def test_ht1_bsd_rebuild_takes_the_case(self):
        # ht1-bsd.sh's own phase_rebuild and load_step (cut out of it), run with the hooks: its
        # locals grow, map and repo are what the hooks set (bash's dynamic scope), so the target
        # is the case's size and the restore takes the case's snapshot.
        with open(BSD) as f:
            text = f.read()
        fns = "".join(re.search(rf"(?ms)^{n}\(\) \{{.*?^\}}\n", text).group(0) for n in ("load_step", "phase_rebuild"))
        js = json.dumps([{"id": f"s{i}", "time": f"2026-12-20T10:0{i}:00Z"} for i in range(3)])
        with open(f"{self.R}/bs2-snapshots.json", "w") as f:
            f.write(js)
        more = r'''
VARIANT="" BS2_RUN=1 PLAT=haiku IMG=0 JSON_RUN="" RESCUE="" RESCUE_UI="" RESCUE_FAILED="" HT_QUICK=1 HT_STARTED=t0 HOLT=/h RUSTIC=/r
RHOLT=$RH/bko-holt RARCH=$RH/rustic-bko RREPO=$RH gimg=${imgs[0]} dst=($R/dst-0.qcow2) all_dst=(--disk $R/dst-0.qcow2)
s_decoy=() RN=(scsi_0_0_0 scsi_2_0_0 scsi_3_0_0)
backup_failed() { return 1; }; ht_qemus() { :; }; sleep() { :; }; geli_provs() { :; }; sr_vols() { :; }
qemu-img() { calls "qemu-img $*"; }; vm_wait() { return 0; }; rescuer_fma() { :; }; kept_or_down() { calls kept_or_down; }
rdev() { echo "/dev/disk/$(tr _ / <<<"${RN[$1]}")"; }; rraw() { echo "$(rdev "$1")/raw"; }
ht_load_try() { shift 3; calls "load ${*: -1}"; }
ht_status_read() { printf '%s\n' "partition done" "format done" "mount done" "restore done" "boot done" "close done" > "$1"; }
touch $RESC
'''
        r = self.bash(f"{more}\n{fns}\nbs2_after_source; bs2_dump_as drifted; phase_rebuild; echo fails=$fails")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("fails=0", r.stdout, self.report())
        calls = self.calls()
        self.assertIn(f"qemu-img create -q -f qcow2 {self.R}/dst-0.qcow2 17179869696", calls)   # (the case's target)
        restore = [l for l in calls.splitlines() if l.startswith("load ") and "--only restore" in l]
        self.assertEqual(len(restore), 1, calls)
        self.assertIn("--snapshot s1:/mnt/src", restore[0])
        self.assertIn("load /boot/home/layout.json --map scsi_2_0_0=scsi_2_0_0 --erase scsi_2_0_0", restore[0])
        self.assertIn(f"put src.json /boot/home/layout.json", calls)   # (dumps/src.json: the drifted layout)
        rep = self.report()
        self.assertIn("note: rebuild: targets of the case's sizes (17179869696 bytes: each disk + 512)", rep)
        self.assertIn("note: load takes the drifted layout, the case's options (none) and the snapshot s1:/mnt/src", rep)
        for s in ("partition", "format", "restore", "close"):
            self.assertIn(f"PASS load {s} (exit 0)", rep)

    def test_ht1_bsd_judge_takes_the_case(self):
        # The verify's hook sits between its grow and the judge.py that reads it.
        with open(BSD) as f:
            text = f.read()
        self.assertRegex(text, r'(?m)^    local grow=\(\); .*\n    # t2-only: bs2\n    \[\[ -z \$BS2_RUN \]\] \|\| bs2_judge_args\n'
                               r'    # t2-only-end\n    if python3 "\$HERE/judge.py" "\$\{grow\[@\]\}" "\$R/dumps/src.json"')

    def test_wrap(self):
        r = self.bash('phase_source() { echo SRC; }; phase_backup() { echo BK; }; '
                      'phase_rebuild() { echo "RB $(cmp -s $R/dumps/src.json $R/dumps/drifted.json && echo drifted)"; }; '
                      'phase_verify() { echo VF; }\n'
                      f': > $R/logs/manifest.txt; bs2_wrap\n'
                      'phase_source; phase_rebuild; bs2_phase_backup() { echo BS2-BACKUP; }; phase_backup; '
                      'rm $R/dumps/drifted.json; phase_verify; echo "fails=$fails"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("SRC\n", r.stdout)
        self.assertIn("RB drifted", r.stdout)
        self.assertIn("BS2-BACKUP", r.stdout)
        self.assertNotIn("VF", r.stdout)
        self.assertIn("fails=1", r.stdout)
        rep = self.report()
        self.assertIn("== verify\nFAIL bs2: the case's layout for the verify: no dumps/drifted.json", rep)
        self.assertIn("through ht1-bsd.sh's case mode for Haiku", rep)
        with open(f"{self.R}/logs/manifest.txt") as f:
            m = f.read()
        self.assertIn(f"ht1-bsd-bs2-haiku.sh", m)
        self.assertIn(f"bs2-case ", m)


if __name__ == "__main__":
    unittest.main()
