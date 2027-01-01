"""ht1.sh and load's stage snapshots, which makes a system's other btrfs snapshots after boot
(docs/design/live-first.md): the stages the drivers run by load's plan, Go on's second question
after open, and HT_LACKS, HT_LATE_DAMAGE and HT_LATE_CUT with their scripts and preps
(testvm/holttest1d/README.md, "Late snapshots").  The drivers' own lines, over a fake load and
ssh.  No VM, no root, no host."""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))
import shtools  # noqa: E402
from t2lib import keys  # noqa: E402

HOLT = TESTS.parent.parent / "holttest1d"
HT1, LIB = HOLT / "ht1.sh", HOLT / "ht1-lib.sh"
BASH = shtools.bash(4, 4)
TODAY = "partition assemble format mount restore boot close".split()
PLAN = "".join(f"\n# ---- {s} ----\ntrue\n" for s in TODAY)
LATE_PLAN = PLAN.replace("\n# ---- close", "\n# ---- snapshots ----\ntrue\n\n# ---- close")


def function(path, name):
    m = re.search(rf"^{re.escape(name)}\(\) {{.*?^}}\n", path.read_text(), re.M | re.S)
    assert m, f"no function {name} in {path.name}"
    return m.group(0)


def between(path, first, last):
    """PATH's lines from the one that starts FIRST up to LAST."""
    text = path.read_text()
    at = text.index("\n" + first) + 1
    return text[at:text.index(last, at)]


STUBS = """set -uo pipefail
ok() { echo "PASS $*"; }; bad() { echo "FAIL $*"; }; harness() { echo "HARNESS $*"; }; say() { echo "$*"; }
kept_or_down() { echo DOWN; }; sleep() { :; }; gput() { echo "gput $3"; }
load_step() {
    local want=$1 name=$2; shift 2
    echo "$*" >> "$T/args"; echo "load $name -> $want"; echo "$name" > "$T/last"
}
vm_reboot() { echo "reboot ${REBOOT_SECS:-} ${2:+with: $2}"; echo booted > "$T/last"; }
# (Its boot ID is the same until the third time somebody asks after the cut began.)
boot_id() {
    local n=$(($(cat "$T/asked" 2>/dev/null) + 1)); echo $n > "$T/asked"
    [[ -n ${NO_CUT:-} || $n -le 3 ]] && echo old && return
    echo new; echo booted > "$T/last"
}
sshk() {
    case $* in
        *"setsid -f sh /root/late-cut.sh"*) echo "cut with: ${*: -1}" >> "$T/cuts" ;;
        *boot_id*"grep "*) boot_id; [[ -z ${NO_CUT:-} ]] || echo "late-cut: load ended, exit 0, before it filled its snapshot 3" ;;
        *boot_id*) boot_id ;;
        *"tail -n 2 /run/late-cut.log"*) echo "late-cut: load ended, exit 0, before it filled its snapshot 3" ;;
        *"--only plan"*) cat "$T/plan" ;;
        *"--only status --json"*) cat "$T/status-$(cat "$T/last")" ;;
        # (Run as it is, but for where its files are, as its checks of the key file matter.)
        *"--only open --json"*)
            PATH=$T/here:$PATH sh -c "$(sed "s#/mnt/share#$T/r/share#g; s#/run/#$T/run/#g" <<<"$2")" || return
            echo open > "$T/last" ;;
        *"--only status"*) echo "$(cat "$T/last" | sed 's/-.*//') done" ;;
    esac
}
R=$T/r S=$T/r/share HERE=$T/here rkey=k RHOLT=bko-holt RARCH=rustic SRC_MP=/src RUSTIC=$T/rustic
VARIANT= FIT= KFF= NEWPASS= JPASS= JSON_RUN=
"""


@unittest.skipUnless(BASH, "needs bash 4.4 or newer")
class Loop(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-late-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        for d in ("r/logs", "r/share", "here", "run"):
            (self.t / d).mkdir(parents=True)
        (self.t / "args").write_text("")
        # load's open stage under --json: as the real one, it refuses a key file that others can
        # read, or one in a folder that they can (holt-json.md, "Secrets").
        self.doc("here/bko-holt", """#!/bin/sh
echo "$*" > "$T/open-args"
for a; do case $a in *=/*)
    f=${a#*=}
    [ -n "$(find "$f" -type f -perm 600)" ] && [ -n "$(find "${f%/*}" -maxdepth 0 -perm 700)" ] || { echo '{"code":"key_file_unsafe"}'; exit 4; }
    cat "$f" > "$T/open-key" ;;
esac; done
""")
        (self.t / "here/bko-holt").chmod(0o755)
        self.doc("plan", LATE_PLAN)

    def doc(self, name, what):
        (self.t / name).write_text(what if isinstance(what, str) else json.dumps(what))

    def goes_on(self, after, stages, **more):
        """status --json after the stage AFTER: Go on with STAGES."""
        self.doc("status-" + after, {"resume": dict({"go_on": True, "why": [], "stages": stages}, **more), "all_done": False,
                                     "targets": [{"node": "vdb", "resumable": True}]})

    def run_loop(self, map="--map vda=vdb", **env):
        own = "".join(function(LIB, n) for n in ("ht_status_read", "ht_load_stages"))
        own += "".join(function(HT1, n) for n in ("goon_of", "resume_again", "resume_goon", "resume_reboot", "resume_rebooted",
                                                 "late_pack", "late_missing", "late_cut", "late_stage"))
        body = between(HT1, "    local repo=(--repo /mnt/share/repo", "    # The decoy was never a target")
        r = subprocess.run([BASH, "-c", STUBS + own + f"rebuild() {{\n    local map=({map})\n" + body + "}\nrebuild\n"],
                           capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"], "T": str(self.t)}, **env))
        self.assertEqual(r.stderr, "")
        self.args = (self.t / "args").read_text().splitlines()
        return [x[5:] for x in r.stdout.splitlines() if x.startswith("load ")], r.stdout

    def with_repo(self):
        return [a.split("--only ")[1].split()[0] for a in self.args if "--repo" in a]

    def test_an_older_bko_holt_gets_the_stages_it_always_had(self):
        self.doc("plan", PLAN)
        ran, out = self.run_loop()
        self.assertEqual(ran, [s + " -> 0" for s in TODAY], out)
        self.assertEqual(self.with_repo(), ["restore"])

    def test_the_stage_and_its_repository(self):
        ran, out = self.run_loop()
        self.assertEqual(ran, [s + " -> 0" for s in TODAY[:-1] + ["snapshots", "close"]], out)
        self.assertEqual(self.with_repo(), ["restore", "snapshots"])
        self.assertNotIn("FAIL", out)

    def test_through_the_stage(self):
        self.assertEqual(self.run_loop(HT_THROUGH="snapshots")[0][-1], "snapshots -> 0")

    def test_a_plan_that_no_ssh_answers(self):
        self.doc("plan", "")
        r = subprocess.run([BASH, "-c", "sleep() { :; }\n" + function(LIB, "ht_status_read") + function(LIB, "ht_load_stages")
                            + f'ht_load_stages "{self.t}/p" true; echo "rc=$?"'], capture_output=True, text=True)
        self.assertEqual(r.stdout, "rc=1\n")

    def test_go_on_asks_again_after_open(self):
        self.goes_on("close", ["open"], ask_again=True)
        self.goes_on("open-2", ["mount", "boot", "snapshots", "close"])
        self.goes_on("booted", ["open"], ask_again=True)
        self.goes_on("open", ["mount", "restore", "boot", "snapshots", "close"])
        ran, out = self.run_loop(HT_RESUME="1")
        want = TODAY[:5] + ["close"] + [s + "-2" for s in ("open", "mount", "boot", "snapshots", "close")]
        self.assertEqual(ran[:len(want)], [s + " -> 0" for s in want], out)
        self.assertEqual(ran[len(want):], [s + "-3 -> 0" for s in ("mount", "restore", "boot", "snapshots", "close")], out)
        self.assertNotIn("FAIL", out)

    def test_open_under_json_has_a_private_copy_of_the_key(self):
        """The share's own is for all to read, which load refuses there; every other call has that one."""
        key = self.t / "r/share/passphrase"
        key.write_text("a passphrase")
        key.chmod(0o644)
        self.goes_on("booted", ["open"], ask_again=True)
        self.goes_on("open", ["mount", "snapshots", "close"])
        ran, out = self.run_cut(map="--map vda=vdb --key-file root=/mnt/share/passphrase")
        self.assertEqual(ran[-3:], ["mount-2 -> 0", "snapshots-2 -> 0", "close-2 -> 0"], out)
        self.assertNotIn("FAIL", out)
        copy = self.t / "run/ht1-reopen"
        self.assertIn(f"--map vda=vdb --key-file root={copy}/passphrase --only open --json --commit", (self.t / "open-args").read_text())
        self.assertEqual((self.t / "open-key").read_text(), "a passphrase")
        self.assertFalse(copy.exists(), "the copy is gone")
        self.assertTrue(all("--key-file root=/mnt/share/passphrase " in a for a in self.args), self.args)

    def test_a_refused_open_fails_and_leaves_no_copy(self):
        (self.t / "r/share/passphrase").write_text("a passphrase")
        self.doc("here/bko-holt", "#!/bin/sh\necho '{\"code\":\"open_refused\"}'; exit 4\n")
        self.goes_on("booted", ["open"], ask_again=True)
        ran, out = self.run_cut(map="--map vda=vdb --key-file root=/mnt/share/passphrase")
        self.assertIn("FAIL after the rescuer's reboot, --only open --json --commit exits 4", out)
        self.assertIn('"code":"open_refused"', out)
        self.assertEqual(ran[-1], "boot -> 0")
        self.assertFalse((self.t / "run/ht1-reopen").exists())

    def test_go_on_that_only_says_ask_again(self):
        self.goes_on("close", ["open"], ask_again=True)
        self.goes_on("open-2", ["open"], ask_again=True)
        _, out = self.run_loop(HT_RESUME="1")
        self.assertIn("FAIL status --json, asked again after open, has no stages to go on with: open again", out)

    def missing(self, *paths):
        return {"snapshots_missing": [{"path": p, "state": "incomplete"} for p in paths] + [{"path": "@gone", "state": "not-in-backup"}]}

    def test_lacks(self):
        self.doc("status-snapshots", self.missing("@s/3", "@s/4"))
        ran, out = self.run_loop(HT_LACKS="@s/4 @s/3")
        self.assertEqual(ran[-2:], ["snapshots -> 7", "close -> 0"], out)
        self.assertNotIn("FAIL", out)
        self.assertEqual(self.with_repo(), ["restore", "snapshots"])
        ran, out = self.run_loop(HT_LACKS="@s/3")
        self.assertEqual(ran[-1], "snapshots -> 7", "it ends there")
        self.assertIn("FAIL status --json after the snapshots stage: missing should be @s/3: it names @s/3, @s/4", out)

    def test_damage_then_repair(self):
        self.doc("here/late-pack.py", "import sys\nprint(' '.join(sys.argv[1:]))\n")
        self.doc("status-snapshots", self.missing("@s/3"))
        self.doc("status-snapshots-again", self.missing())
        ran, out = self.run_loop(HT_LACKS="@s/3", HT_LATE_DAMAGE="/f")
        self.assertEqual(ran[-3:], ["snapshots -> 7", "snapshots-again -> 0", "close -> 0"], out)
        self.assertIn(f"note: repair {self.t}/r/share/repo {self.t}/r/late-pack {self.t}/rustic {self.t}/r/share/repo-password /src/f\n", out)

    def test_the_next_rebuild_starts_from_a_whole_backup(self):
        self.doc("here/late-pack.py", "import sys\nprint(sys.argv[1])\n")
        block = next(b for b in re.findall(r"^# t2-only: late\n(.*?)^# t2-only-end\n", HT1.read_text(), re.M | re.S) if "late_pack damage ||" in b)
        script = STUBS + function(HT1, "late_pack") + "rebuild() {\n" + block + "}\nrebuild\n"
        for kept, env, said in ((False, {}, ""), (False, {"HT_LATE_DAMAGE": "/f"}, "note: damage\n"),
                                (True, {"HT_LATE_DAMAGE": "/f"}, "note: damage\n"), (True, {}, "note: repair\n")):
            if kept:
                (self.t / "r/late-pack").mkdir(exist_ok=True)
            r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"], "T": str(self.t)}, **env))
            self.assertEqual((r.stdout, r.stderr), (said, ""), (kept, env))

    def run_cut(self, **env):
        (self.t / "asked").unlink(missing_ok=True)
        return self.run_loop(HT_LATE_CUT="3", **env)

    def test_a_cut_that_never_comes(self):
        """Load has ended, so the machine won't restart: it fails at once."""
        ran, out = self.run_cut(NO_CUT="1")
        self.assertIn("FAIL the cut in snapshot 3 never came: late-cut: load ended, exit 0", out)
        self.assertEqual((ran[-1], (self.t / "asked").read_text()), ("boot -> 0", "2\n"))

    def test_cut(self):
        self.goes_on("booted", ["open"], ask_again=True)
        self.goes_on("open", ["mount", "snapshots", "close"])
        ran, out = self.run_cut()
        self.assertEqual(ran[-4:], ["boot -> 0", "mount-2 -> 0", "snapshots-2 -> 0", "close-2 -> 0"], out)
        self.assertRegex((self.t / "cuts").read_text(), r"^cut with: setsid -f sh /root/late-cut.sh 3 bko-holt load .* --only snapshots --commit <.*\n$")
        self.assertNotIn("FAIL", out)
        for stages in (["mount", "restore", "boot", "snapshots", "close"], ["mount", "close"]):
            self.goes_on("booted", ["open"] + stages)
            ran, out = self.run_cut()
            self.assertIn("FAIL after the cut, Go on should make the other snapshots, without restore or boot", out)
            self.assertEqual(ran[-1], "boot -> 0")


class Settings(unittest.TestCase):
    BLOCK = next(b for b in re.findall(r"^# t2-only: late\n(.*?)^# t2-only-end\n", HT1.read_text(), re.M | re.S) if "exit 2" in b)

    def test_what_they_go_with(self):
        script = "set -uo pipefail\nVARIANT=${V-} RF_VARIANT= JSON_RUN= RESCUE= ROLOG= LUNREAD=\nht_t2_row() { echo row; }\n" + self.BLOCK + "ht_t2_row\n"
        for env, said in (({}, "row"), ({"HT_LACKS": "a b"}, None), ({"HT_LATE_CUT": "3"}, None), ({"HT_LACKS": "a", "V": "smaller"}, None),
                          ({"HT_LACKS": "a", "HT_LATE_DAMAGE": "/f"}, None),
                          ({"HT_LATE_CUT": "0"}, 2), ({"HT_LATE_CUT": "3;x"}, 2), ({"HT_LATE_DAMAGE": "/f"}, 2),
                          ({"HT_LACKS": "a", "HT_LATE_DAMAGE": "f"}, 2), ({"HT_LACKS": "a", "HT_LATE_DAMAGE": "/f", "HT_LATE_CUT": "3"}, 2),
                          ({"HT_LACKS": "a", "V": "oneshot"}, 2), ({"HT_LACKS": "a", "HT_RESUME": "1"}, 2), ({"HT_LATE_CUT": "3", "HT_THROUGH": "boot"}, 2)):
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"]}, **env))
            if said == 2:
                self.assertEqual((r.returncode, r.stdout), (2, ""), env)
            else:
                self.assertEqual((r.returncode, r.stdout), (0, "row\n" if said else ""), (env, r.stderr))
                self.assertEqual("no Test2 ledger row" in r.stderr, said is None, env)

    def test_the_other_drivers_refuse_them(self):
        for name in ("ht1-bsd.sh", "ht1-offline.sh"):
            [block] = re.findall(r"^# t2-only: late\n(.*?)^# t2-only-end\n", (HOLT / name).read_text(), re.M | re.S)
            for env in ({}, {"HT_LACKS": "a"}, {"HT_LATE_DAMAGE": "/f"}, {"HT_LATE_CUT": "3"}):
                r = subprocess.run(["bash", "-c", "set -uo pipefail\n" + block], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"]}, **env))
                self.assertEqual((r.returncode, "ht1.sh's alone" in r.stderr), (2, True) if env else (0, False), (name, env, r.stderr))

    def test_no_cell_keys_them(self):
        for word in (b"HT_LACKS", b"HT_LATE_DAMAGE", b"late_stage", b"late_pack"):
            for variant in (None, "smaller", "oneshot", "json", "bs2"):
                self.assertNotIn(word, keys.only_text(HT1.read_bytes(), variant), (word, variant))

    def test_the_preps_differ_by_the_size_alone(self):
        small, big = ((HOLT / "prep" / f"late-{n}.sh").read_text().split("set -eu\n")[1] for n in ("snaps", "big"))
        self.assertEqual(small.replace("MIB=128\n", "MIB=1024\n"), big)
        self.assertNotEqual(small, big)


class Cut(unittest.TestCase):
    """late-cut.sh, its reset a file and load a script that logs as load does."""

    def go(self, n, steps):
        with tempfile.TemporaryDirectory(prefix="ht1-cut-") as t:
            log, sysrq = os.path.join(t, "load.log"), os.path.join(t, "sysrq")
            # (A line of a real load.log, but for its tail.)
            fill = ('echo "RUSTIC_STRICT_EXIT=true /mnt/share/bko-holt btrfs-snapshot fill /run/bko-holt/btrfs/052e12b1 @/.snapshots/{0}/snapshot 270 --late '
                    '--from latest:/mnt/src/.snapshots/{0}/snapshot --read-back --run /usr/bin/rustic -r /mnt/share/repo --no-progress"; sleep 0.3; ')
            with open(log, "w") as f:
                f.write("==== stage restore\n" + fill.format("x") * 3 + "\n")
            skipped = "echo \"skipped (its snapshot isn't there): bko-holt btrfs-snapshot fill /top @s/9 279 --late\"; sleep 0.3; "
            load = "{ echo '==== stage snapshots'; " + skipped + "".join(fill.format(i) for i in range(steps)) + "} >> " + log
            r = subprocess.run(["sh", str(HOLT / "late-cut.sh"), str(n), "sh", "-c", load], capture_output=True, text=True,
                               env={"PATH": os.environ["PATH"], "LATE_LOG": log, "LATE_SYSRQ": sysrq}, timeout=30)
            return r.returncode, os.path.exists(sysrq) and Path(sysrq).read_text(), r.stdout

    def test_it_resets_in_that_snapshot(self):
        self.assertEqual(self.go(3, 4), (0, "b\n", ""))

    def test_a_stage_with_fewer(self):
        rc, sysrq, said = self.go(3, 2)
        self.assertEqual((rc, sysrq), (1, False))
        self.assertIn("load ended, exit 0, before it filled its snapshot 3", said)


FAKE_RUSTIC = r'''#!/usr/bin/env python3
import json, sys
a = sys.argv[sys.argv.index("cat") + 1:]
if a[0] == "tree":
    assert a[1] == "latest:/src/s/3", a
    print(json.dumps({"nodes": [{"name": "only.bin", "content": ["a", "b", "c"]}, {"name": "x", "content": ["z"]}]}))
else:
    print(json.dumps({"packs": [{"id": "11", "blobs": [{"id": "a"}, {"id": "z"}]}, {"id": "22", "blobs": [{"id": "b"}]},
                                {"id": "33", "blobs": [{"id": "c"}, {"id": "b"}]}]}))
'''


class Pack(unittest.TestCase):
    def go(self, how, path="/src/s/3/only.bin"):
        t = self.t
        return subprocess.run([sys.executable, "-I", str(HOLT / "late-pack.py"), how, f"{t}/repo", f"{t}/kept", f"{t}/rustic", "pw", path],
                              capture_output=True, text=True)

    def packs(self):
        return [(self.t / "repo/data" / p / p).stat().st_size for p in ("11", "22", "33")]

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-pack-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        for p, n in (("11", 900), ("22", 100), ("33", 300)):
            (self.t / "repo/data" / p).mkdir(parents=True)
            (self.t / "repo/data" / p / p).write_bytes(b"x" * n)
        (self.t / "repo/index").mkdir()
        (self.t / "repo/index/i").write_text("")
        (self.t / "rustic").write_text(FAKE_RUSTIC)
        (self.t / "rustic").chmod(0o755)

    def test_damage_and_repair(self):
        # The biggest of those with nothing else in them; a second run starts from a whole backup.
        for _ in range(2):
            r = self.go("damage")
            self.assertEqual((r.returncode, self.packs()), (0, [900, 100, 150]), r.stderr)
        self.assertEqual((self.go("repair").returncode, self.packs()), (0, [900, 100, 300]))
        r = self.go("damage", "/src/s/3/x")
        self.assertEqual((r.returncode, self.packs()), (1, [900, 100, 300]))
        self.assertIn("no pack holds only contents of /src/s/3/x", r.stderr)

    def test_a_run_that_was_stopped(self):
        # As it copied the pack: the half copy is never put back.
        (self.t / "kept.new").mkdir()
        (self.t / "kept.new/33").write_bytes(b"x")
        self.assertEqual((self.go("repair").returncode, self.packs()), (0, [900, 100, 300]))
        self.assertEqual((self.go("damage").returncode, self.packs()), (0, [900, 100, 150]))
        self.assertEqual((self.go("repair").returncode, self.packs()), (0, [900, 100, 300]))
        # As it took the folder away, its pack put back.
        (self.t / "kept").mkdir()
        self.assertEqual((self.go("damage").returncode, self.packs()), (0, [900, 100, 150]))


if __name__ == "__main__":
    unittest.main()
