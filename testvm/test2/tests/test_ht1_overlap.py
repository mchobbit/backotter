"""ht1.sh's two overlaps (script audit issue 35, 2026-12-23): the restored disk is recorded and
judged while its own boot runs, and the source is recorded while rustic-bko backs it up, where the
run's reservation holds both; else in turn, as before.

Each test runs ht1.sh's own phase_verify or phase_backup, with ht1-lib.sh's ht_overlap, ht_beside
and ht_join as they are, over a stand-in for all else: every other function of the driver does
nothing, vm-mount, fsmeta.py, judge.py and rustic-bko are small scripts, and the guest is a file
that says it is up.  A run at once and the same run in turn (HT_OVERLAP=0) must say the same PASS
and FAIL lines and come to the same verdict, whatever goes wrong in either part.  No VM, no root,
no host; ending a run that has a part beside it is ht1-lib-test.sh's (case 59, on a host).

    python3 -m unittest discover -s testvm/test2/tests -p test_ht1_overlap.py
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
sys.path[:0] = [str(TESTS), str(TESTS.parent)]
import shtools  # noqa: E402
from t2lib import rows_holt  # noqa: E402

shtools.gnu_first("date", "stat", "nproc", "comm", "sort")
HT1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
TU = (TESTVM / "holttest1d" / "ht1-tu.sh").read_text()
LIB = TESTVM / "holttest1d" / "ht1-lib.sh"
BASH = shtools.bash(5, 0)
REAL = ("say", "ok", "bad", "harness", "verify_need", "dst_stat", "dst_unwritten", "verify_tree", "phase_verify",
        "src_record_beside", "phase_backup")
GIB = 1048576


def function(name):
    m = re.search(rf"^{name}\(\) *{{(?:[^\n]*; }}$|.*?^}}$)", HT1, re.M | re.S)
    assert m, f"no {name}() in ht1.sh"
    return m.group(0)


STUBS = "\n".join(f"{n}() {{ :; }}" for n in sorted(set(re.findall(r"^(\w+)\(\) *{", HT1 + TU, re.M))))

DRIVER = r"""set -uo pipefail
D=$1 R=$1/r K=$1/r T=$1/testvm HERE=$1/testvm/holttest1d PHASE=$2
G=fake GV=fake RUN=r1 VARIANT=${T_VARIANT:-} PHASES=("$2") PORT=22222 fails=0 hfails=0 HARNESS_WHY=""
@STUBS@
@REAL@
. "@LIB@"
HT_MODE=ram RESERVED=2 HT_CG=x
ht_measure() { echo "1024 2048"; }
ht_reserved_mem() { [[ -z ${T_MEM:-} ]] || echo "$T_MEM"; }
[[ -z ${T_CPUS:-} ]] || nproc() { echo "$T_CPUS"; }
event() { echo "$*" >>"$D/events"; }
# The guest: up once T_WAITS (a file the other part makes) is there, 5 s at most.
vm_up() { event "boot of ${1##*/}"; : >"$D/booted"; [[ -z ${T_WRITES:-} ]] || echo x >>"$1"; }
vm_wait() { "$D/meet" "$D/recording"; event "SSH ${T_NOSSH:+never }answers"; [[ -z ${T_NOSSH:-} ]]; }
vm_down() { event "down"; }
ht_qemus() { :; }
port_note() { echo "port $1: nothing"; }
restored_journal() { event "journal, disk $([[ -e $D/mounted ]] && echo mounted || echo free)"; RJ_NOTE="no journal"; }
bootstate() { echo running; }
bootstate_same() { cmp -s "$1" "$2"; }
sshk() { case $2 in *"bko-holt dump"*) event "dump of the restored"; echo '{}' ;; *) echo "load log kept" ;; esac; }
for f in th_offline gnomeos_is steamos_is rf_health multi_esp; do eval "$f() { return 1; }"; done
tu_record_dst() { event "tree checks"; [[ -z ${T_SHELLERR:-} ]] || echo "$((  $(true) / 512 ))"; }
tu_verify() { event "slots, disk $([[ -e $D/mounted ]] && echo mounted || echo free)"; }
rawvol_unstage() { event "raw volumes unstaged"; }
detached="" gpass="" gkey=key ckey="" rkey=rkey GTPM="" GVFROM="" GVARS="" JSON_RUN="" RESCUE_FAILED="" ROLOG="" LUNREAD="" FIT="" JPASS=""
tinyhat=0 easyos=${T_EASYOS:-0} uefi=0 slack=0 n=1 mok=0 DELTA=0 GARCH=other BS2_CASE="" RAWPARTS_PY="" HEALTH=health MDSTAT="" NVBOOT=""
src=("$R/src-0.qcow2") dst=("$R/dst-0.qcow2") extra_src=() extra_dst=() fw=() VFW=() BS2_VFW=() BS2_FSMETA=() BS2_FSJUDGE=() BS2_JUDGE=() REFORMAT=() KEEP=() JPCT=()
S=$R/share SRC_MP=$D/mnt/src DST_MP=$D/mnt/dst RAWVOLSTAGE=$R/rawvol-stage RUSTIC=$D/rustic-bko BIN=$D/bin HT_MOUNTED=""
mkdir -p "$S"
echo "HoltTest1 fake, run r1, 2026-12-23T12:00:00Z, phases: ${PHASES[*]}" >"$R/report.txt"
for p in "${PHASES[@]}"; do ht_phase_start "$p"; "phase_$p"; ht_phase_end "$p"; done
ht_summary
say "RESULT: $([[ $fails == 0 ]] && echo PASS || echo "FAIL ($fails$( ((hfails < fails)) || echo "; harness: $HARNESS_WHY"))")"
[[ $fails == 0 ]]
""".replace("@STUBS@", STUBS).replace("@REAL@", "\n".join(function(n) for n in REAL)).replace("@LIB@", str(LIB))

# FILE: waits for it up to T_MEET s (0: not at all), so that two parts that run at once meet and
# two in turn don't; says which.
MEET = """#!/bin/sh
i=0
while [ "$i" -lt $((${T_MEET:-0} * 20)) ]; do [ -e "$1" ] && { echo "met ${1##*/}" >>"$D/events"; exit 0; }; sleep 0.05; i=$((i + 1)); done
echo "didn't meet ${1##*/}" >>"$D/events"
"""
MOUNT = """#!/bin/sh
echo "mount $1" >>"$D/events"
[ -z "${T_NOMOUNT:-}" ] || { : >"$D/recording"; exit 1; }
for l; do :; done; mkdir -p "$l"; : >"$D/mounted"
"""
UMOUNT = '#!/bin/sh\necho umount >>"$D/events"; rm -f "$D/mounted"\n'
FSMETA = """import json, os, resource, subprocess, sys
D = os.environ["D"]
def event(s): open(D + "/events", "a").write(s + "\\n")
if sys.argv[1] == "record":
    who = sys.argv[3].split("/")[-1][:3]
    event("record of " + who)
    n = len([x for x in open(D + "/events") if x == "record of %s\\n" % who])
    open(D + "/recording", "w").close()
    subprocess.run([D + "/meet", D + ("/booted" if who == "dst" else "/backing-up")])
    if str(n) in os.environ.get("T_NORECORD", "").split():
        sys.exit("MemoryError")
    open(sys.argv[3], "w").write("the record")
    open(D + "/limit", "w").write(str(resource.getrlimit(resource.RLIMIT_AS)[0]))
    event("recorded " + who)
"""
JUDGE = """import os, sys
if sys.argv[1] == "fs":
    open(os.environ["D"] + "/events", "a").write("judged\\n")
    if os.environ.get("T_FSDIFF"):
        print("DIFF etc/x: mode 644, not 600"); sys.exit(1)
print("0 differences")
"""
RUSTIC = """#!/bin/sh
case " $* " in *" init "*) exit 0 ;; esac
echo "backup" >>"$D/events"; : >"$D/backing-up"; "$D/meet" "$D/recording"
echo "backed up" >>"$D/events"; exit ${T_NOBACKUP:-0}
"""


@unittest.skipUnless(BASH, "no bash 5 here")
class Phase(unittest.TestCase):
    MEM = 4 * GIB   # KiB, the reservation's

    def run_phase(self, phase, **env):
        t = tempfile.TemporaryDirectory(prefix="ht1-overlap-")
        self.addCleanup(t.cleanup)
        d = Path(t.name).resolve()
        for p in ("r/.ht", "r/logs", "r/dumps", "r/tmp", "testvm/compare", "testvm/holttest1d", "bin"):
            (d / p).mkdir(parents=True)
        for p, text in (("meet", MEET), ("testvm/vm-mount", MOUNT), ("testvm/vm-umount", UMOUNT), ("rustic-bko", RUSTIC),
                        ("testvm/compare/fsmeta.py", FSMETA), ("testvm/holttest1d/judge.py", JUDGE)):
            (d / p).write_text(text)
            (d / p).chmod(0o755)
        (d / "r/dst-0.qcow2").write_text("the restored disk")
        (d / "r/dumps/src.json").write_text("{}")
        (d / "r/src-meta.json").write_text("x" * env.pop("T_RECORD", 1024))
        (d / "r/logs/source-bootstate.txt").write_text("running\n")
        (d / "r/logs/source-tu.txt").write_text("a transactional source\n")   # (tu_verify runs)
        anon = env.pop("T_ANON", 1572864)
        if anon:
            (d / "r/logs/phases.tsv").write_text("phase\tstart_utc\tseconds\tpeak_disk_kib\tpeak_anon_kib\n"
                                                 f"source\t2026-12-23T12:00:00Z\t60\t1024\t{anon}\n")
        if env.pop("T_RAWVOLS", None):
            (d / "r/rawvol-stage").mkdir()
        e = {"PATH": os.environ["PATH"], "D": str(d), "HT_WORK": str(d / "w"), "HT_RECORDS": str(d / "k"),
             "T_MEM": str(self.MEM), "T_CPUS": "512", **{k: str(v) for k, v in env.items() if v is not None}}
        if env.get("T_MEM", 0) is None:
            del e["T_MEM"]
        (d / "driver.sh").write_text(DRIVER)
        p = subprocess.run([BASH, str(d / "driver.sh"), str(d), phase], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           text=True, timeout=120, env=e)
        self.assertTrue((d / "events").exists(), p.stdout)
        r = type("Run", (), {})()
        r.exit, r.log, r.d = p.returncode, p.stdout, d
        r.report = (d / "r/report.txt").read_text()
        r.events = (d / "events").read_text().splitlines()
        r.said = sorted(x for x in r.report.splitlines() if x.startswith(("PASS ", "FAIL ", "note: ")))
        r.fails = [x[5:] for x in r.report.splitlines() if x.startswith("FAIL ")]
        r.overlap = [x for x in r.report.splitlines() if x.startswith("overlap: ")]
        r.result = r.report.splitlines()[-1]
        rep = rows_holt.parse_report(r.report)
        r.needs = rep["needs"]
        r.verdict = rows_holt.classify(rep, "pass" if r.exit == 0 else "fail", r.exit, r.exit)[0]
        r.files = sorted(str(x.relative_to(d)) for x in (d / "r").rglob("*") if x.is_file() and ".ht" not in x.parts)
        return r

    def both(self, phase, **env):
        """The same run at once and in turn: (at once, in turn), which must say and keep the same."""
        at = self.run_phase(phase, T_MEET=20, **env)
        turn = self.run_phase(phase, HT_OVERLAP=0, **env)
        self.assertRegex(at.overlap[0], ": yes ")
        self.assertRegex(turn.overlap[0], r": no, in turn \(HT_OVERLAP=0\)$")
        for f in ("said", "result", "exit", "needs", "verdict", "files"):
            self.assertEqual(getattr(at, f), getattr(turn, f), f"{f}\n{at.log}\n---\n{turn.log}")
        return at, turn


class Verify(Phase):
    def at_once(self, r):
        """The record and the boot ran at the same time: each saw the other begun before it ended."""
        self.assertIn("met booted", r.events, r.log)
        self.assertIn("met recording", r.events, r.log)

    def test_at_once(self):
        at, turn = self.both("verify")
        self.at_once(at)
        self.assertEqual(at.result, "RESULT: PASS")
        self.assertEqual({k: at.needs.get(k) for k in ("fsmeta", "boots-by-itself", "boot-state", "health", "dump-judge")},
                         dict.fromkeys(("fsmeta", "boots-by-itself", "boot-state", "health", "dump-judge"), "PASS"))
        # In turn, the disk is recorded, judged and let go before the boot begins.
        self.assertLess(turn.events.index("judged"), turn.events.index("boot of dst-0.qcow2"))
        # At once, what mounts the disk again or reads the record comes after both.
        for r in (at, turn):
            self.assertLess(r.events.index("judged"), r.events.index("slots, disk free"))
            self.assertLess(r.events.index("dump of the restored"), r.events.index("slots, disk free"))

    def test_files_differ(self):
        at, _ = self.both("verify", T_FSDIFF=1)
        self.at_once(at)
        self.assertEqual(at.fails, ["fsmeta: DIFF etc/x: mode 644, not 600 "])
        self.assertEqual((at.result, at.verdict), ("RESULT: FAIL (1)", "FAIL"))
        self.assertIn("PASS the dumps agree (0 differences)", at.said)   # (the boot's checks go on)

    def test_no_boot(self):
        at, _ = self.both("verify", T_NOSSH=1)
        self.at_once(at)
        self.assertEqual(len(at.fails), 1)
        self.assertRegex(at.fails[0], "^the restored disk boots by itself ")
        self.assertIn("PASS fsmeta: the files agree but for the boot stage's (0 differences)", at.said)
        self.assertIn("journal, disk free", at.events)   # (restored_journal mounts at the same place)

    def test_both_fail(self):
        at, _ = self.both("verify", T_NOSSH=1, T_FSDIFF=1)
        self.assertEqual((len(at.fails), at.result), (2, "RESULT: FAIL (2)"))

    def test_no_mount(self):
        at, _ = self.both("verify", T_NOMOUNT=1)
        self.assertEqual(at.fails, ["mount the restored disk"])
        self.assertIn("dump of the restored", at.events)

    def test_shell_error(self):
        """A shell error in the part beside is the harness's FAIL, never a PASS with its checks missing."""
        r = self.run_phase("verify", T_MEET=20, T_SHELLERR=1)
        self.at_once(r)
        self.assertEqual(len(r.fails), 1, r.log)
        self.assertRegex(r.fails[0], "^the part of the verify phase that ran beside the other ended early, exit [0-9]+")
        self.assertEqual((r.exit, r.verdict), (1, "HARNESS"))
        self.assertNotIn("fsmeta", r.needs)

    def test_disk_written(self):
        """A restored disk written to while it is recorded: no verdict on the restore."""
        r = self.run_phase("verify", T_MEET=20, T_WRITES=1)
        self.assertEqual(len(r.fails), 1, r.log)
        self.assertRegex(r.fails[0], r"^the restored disk was written to while .*dst-0\.qcow2: 19 bytes.*before: .*17 bytes")
        self.assertEqual(r.verdict, "HARNESS")

    def test_need(self):
        """The guest's memory in its source phase and a tenth, 64 MiB, and 8.5 times the source's record."""
        need = 1572864 * 11 // 10 + 65536 + 2048 * 17 // 2
        r = self.run_phase("verify", T_MEET=20, T_RECORD=2 * 1048576, T_MEM=need)
        self.assertRegex(r.overlap[0], r": yes \(1\.7 GiB of memory for both, 1\.7 GiB reserved; ")
        r = self.run_phase("verify", T_RECORD=2 * 1048576, T_MEM=need - 1)
        self.assertRegex(r.overlap[0], r": no, in turn \(both need 1\.7 GiB of memory, 1\.7 GiB reserved\)$")

    def test_in_turn(self):
        for env, why in ((dict(T_MEM=GIB), "both need 1.7 GiB of memory, 1.0 GiB reserved"),
                         (dict(T_MEM=None), "no reservation to hold both"),
                         (dict(T_ANON=0), "what it needs of memory isn't known"),
                         (dict(T_ANON="-"), "what it needs of memory isn't known"),
                         (dict(T_CPUS=0), None), (dict(T_VARIANT="bs2"), ""), (dict(T_EASYOS=1), "")):
            with self.subTest(env=env):
                r = self.run_phase("verify", **env)
                self.assertEqual(r.result, "RESULT: PASS", r.log)
                self.assertLess(r.events.index("judged"), r.events.index("boot of dst-0.qcow2"))
                if why == "":
                    self.assertEqual(r.overlap, [])   # (never asked: always in turn)
                elif why is None:
                    self.assertRegex(r.overlap[0], r": no, in turn \(no CPU free: load [0-9.]+ on 0 CPUs\)$")
                else:
                    self.assertEqual(r.overlap[0].split(": no, in turn ")[1], f"({why})")


class Backup(Phase):
    def test_at_once(self):
        at, turn = self.both("backup")
        self.assertIn("met backing-up", at.events, at.log)
        self.assertIn("met recording", at.events, at.log)
        self.assertEqual(at.result, "RESULT: PASS")
        self.assertEqual(at.events.count("record of src"), 1)
        self.assertLess(at.events.index("recorded src"), at.events.index("umount"))
        self.assertLess(turn.events.index("backed up"), turn.events.index("record of src"))
        for r in (at, turn):
            self.assertEqual((r.d / "r/src-meta.json.zst").read_text(), "the record")

    @unittest.skipUnless(sys.platform.startswith("linux"), "macOS has no limit on address space")
    def test_limit(self):
        """The record beside the backup has the reservation's memory less rustic-bko's 1.8 GiB, no more."""
        at, turn = self.both("backup")
        self.assertEqual((at.d / "limit").read_text(), str((self.MEM - 1887436) * 1024))
        self.assertEqual((turn.d / "limit").read_text(), "-1")

    def test_record_fails_beside(self):
        """One that fails beside the backup (out of its memory) is made again after it: no FAIL."""
        r = self.run_phase("backup", T_MEET=20, T_NORECORD="1")
        self.assertEqual((r.result, r.exit), ("RESULT: PASS", 0), r.log)
        self.assertIn("note: the source's record beside its backup failed (logs/fsmeta-src-beside.log): made again after it", r.said)
        self.assertRegex((r.d / "r/logs/fsmeta-src-beside.log").read_text(), "MemoryError\n$")
        self.assertEqual((r.d / "r/src-meta.json.zst").read_text(), "the record")
        self.assertLess(r.events.index("backed up"), len(r.events) - 1 - r.events[::-1].index("record of src"))

    def test_record_fails(self):
        r = self.run_phase("backup", T_MEET=20, T_NORECORD="1 2")
        self.assertEqual((r.fails, r.exit), (["fsmeta record of the source"], 1), r.log)

    def test_backup_fails(self):
        at, _ = self.both("backup", T_NOBACKUP=1)
        self.assertEqual(at.fails, ["rustic-bko backup (logs/backup.log)"])

    def test_raw_volumes(self):
        """Raw volumes staged for the backup aren't in the record: in turn, once they are gone."""
        r = self.run_phase("backup", T_RAWVOLS=1)
        self.assertEqual((r.result, r.overlap), ("RESULT: PASS", []), r.log)
        self.assertLess(r.events.index("raw volumes unstaged"), r.events.index("record of src"))

    def test_in_turn(self):
        r = self.run_phase("backup", T_MEM=2 * GIB)
        self.assertRegex(r.overlap[0], r": no, in turn \(both need 2\.3 GiB of memory, 2\.0 GiB reserved\)$")
        self.assertLess(r.events.index("backed up"), r.events.index("record of src"))


if __name__ == "__main__":
    unittest.main()
