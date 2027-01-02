"""A restore run again in the same boot: bko-stick-restore and bs1-restore on a
backup that kept its LUKS2 headers, where bko-holt load refuses to assemble over
an earlier restore (holt/src/load/keptwipe.rs) unless the partition stage wipes
the disk first.

Each script's own lines run, from its planning step on, against a bko-holt that
keeps the disk's state in a file and refuses as load does, in keptwipe.rs's and
status.rs's own words and codes.rs's own codes (read from them, so a change
fails here).  PATH holds the fakes and a few plain tools only: nothing here can
reach a disk, a pool or an array."""

import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    raise unittest.SkipTest("the restore scripts' tests don't run as root")

REPO = Path(__file__).resolve().parent.parent.parent.parent
BIN = REPO / "stick" / "layer" / "usr" / "local" / "bin"
STICK = BIN / "bko-stick-restore"
LIB = BIN / "bko-stick-lib"
BS1 = REPO / "testvm" / "realworld" / "backshot1"
BS1_RESTORE = BS1 / "bs1-restore"
BS1_COMMON = BS1 / "bs1-common"
LOAD_SRC = REPO / "holt" / "src" / "load"
BASH = shutil.which("bash")
# bko-stick-restore's own lines want the rescue image's bash (4.4: its arrays,
# empty ones under set -u) and GNU tee (-p) and paste (stdin with no file);
# bs1-restore's keep to bash 3.2 and either's tools.
BASH44 = shtools.bash(4, 4)
GNU = {n: shtools.gnu(n) for n in ("tee", "paste")}
TOOLS = ("awk", "cat", "cp", "cut", "date", "env", "grep", "head", "mkdir", "mktemp", "paste", "python3", "rm", "sed",
         "sort", "tail", "tee", "tr", "wc")

PLAN = ""                               # a run of load with no stage: the plan
JSON = "--json"                         # and as JSON
PART = "--only partition"
PART_W = "--only partition --commit"
RESTORE_W = "--through restore --commit"
CLOSE_W = "--through close --commit"
SNAPS_W = "--through snapshots --commit"
LET_GO = "--only close --commit"
STATUS = "--only status"

FAKE_HOLT = r'''
import json, os, sys
T = os.environ["FAKE_T"]
P = T + "/disk.json"
d = json.load(open(P))
a = sys.argv[1:]
assert a[0] == "load", a
def opt(n):
    return a[a.index(n) + 1] if n in a else None
only, through, commit = opt("--only"), opt("--through"), "--commit" in a
erased = [a[i + 1] for i, x in enumerate(a) if x == "--erase"]
assert erased == ["/dev/vdb"], a
said = " ".join(x for x in ("--only " + only if only else "", "--through " + through if through else "",
                            "--commit" if commit else "", "--json" if "--json" in a else "") if x)
open(T + "/calls", "a").write("load " + said + "\n")
STAGES = ["partition", "assemble", "format", "mount", "restore", "boot", "snapshots", "close"]
todo = [only] if only else STAGES[: STAGES.index(through) + 1] if through else STAGES
partition = only == "partition" or (not only and not (d["table"] and d["recorded"]))
remakes = "assemble" in todo and not d["open"]
code = json.load(open(T + "/codes"))
problems = [(code["Other"], x) for x in d["other_problems"]]
blank = not d["table"] and not d["holds"]
if d["kept"] and remakes and not blank and not partition and not d["emptied"]:
    problems.append((code["RemakeAfterRestore"], open(T + "/refusal").read()))
# Another backup's copy is never copied over.  A closed array doesn't show it: load says so
# when the restore stage's turn comes.
another = open(T + "/another").read() if d["another"] and d["holds"] and "restore" in todo and not partition else ""
if another and (d["open"] or not d["array"]):
    problems.append((code["OtherSnapshot"], another))
if "--json" in a and only != "status":
    assert not only and not through, a
    # bs1-restore's: its key files are private copies (key_file_unsafe otherwise).
    if "--archiver" in a:
        pw = opt("--password-file")
        assert "/rundir/load-keys." in pw and not os.stat(pw).st_mode & 0o077, pw
    # Whose copy that is, where load is sure of it.
    of = "3a91f0c2" if "of snapshot 3a91f0c2" in another else None
    problems = [{"code": c, "text": x, "disk": "vda", "target": "vdb", "snapshot": of} if c == code["OtherSnapshot"]
                else {"code": c, "text": x} for c, x in problems] + list(d["json_problems"])
    # J19's, over a restore begun this session, its assemble and format made
    # anew with no partition first.
    if d["started"] and not partition:
        problems += [{"code": "remake_after_restore", "text": "vda -> /dev/vdb: %s would make what it makes anew there" % s,
                      "disk": "vda", "target": "vdb", "stage": s} for s in ("assemble", "format")]
    print(json.dumps({"format": "bko-holt-plan", "ok": not problems, "exit": 4 if problems else 0, "disks": [
        {"source": {"name": "vda"}, "target": {"node": "vdb", "will_erase": partition}}], "problems": problems}))
elif not only and not through:
    print("# bko-holt load plan for layout.json\n#\n# Disks:\n#   vda (16 GiB) -> /dev/vdb")
    if problems:
        print("#\n# Problems (%d): nothing can be written until they're fixed" % len(problems))
        for _, x in problems:
            print("#   - " + x)
    print("\n# ---- partition ----\nwipefs --all /dev/vdb\n\n# Nothing was written.")
elif problems:
    for _, x in problems:
        print("bko-holt load: " + x, file=sys.stderr)
if problems:
    sys.exit(4)
# Snapshots the restore stage couldn't make (exit 7), as load has them.
lacks = json.load(open(T + "/lacks")) if os.path.exists(T + "/lacks") else []
d["ended"] = through in ("snapshots", "close") or bool(d.get("ended")) and "restore" not in todo
if os.path.exists(T + "/lacks-after") and d["ended"]:
    lacks = json.load(open(T + "/lacks-after"))
failed = [x for x in lacks if x.get("state") not in ("not-in-backup", "not-made-yet")]
if d["ended"]:
    failed = [x for x in lacks if x.get("state") != "not-in-backup"]
if only == "status" and "--json" in a:
    print(json.dumps({"format": "bko-holt-status", "snapshots_missing": [] if os.path.exists(T + "/unnamed") else lacks}))
elif only == "status":
    print("close      done" if failed and not d["mounted"] else "close      to do")
    print("next: mount" if failed else "next: nothing; every stage is done")
if not commit or only == "status":
    if only == "partition":
        print("# ---- partition ----\n" + d["partition_plan"])
    sys.exit(0)
rc = 0
# What load prints and logs of each stage (load.log's dd: the disk zeroed).
os.makedirs(T + "/holt-run/log", exist_ok=True)
log = open(T + "/holt-run/log/load.log", "a")
for s in todo:
    if through and (s == "partition" and not partition or s == "restore" and d["holds"] == "a whole restore" and not another):
        print("# ---- %s: done already" % s)
    else:
        print("# ---- %s ----" % s)
        log.write("==== stage %s\n" % s)
        if s == "partition" and not os.path.exists(T + "/no-dd"):
            log.write("wipefs --all /dev/vdb\ndd if=/dev/zero of=/dev/vdb bs=1M count=4 conv=fsync\n")
    if s == "partition" and partition:
        assert not d["open"] and not d["mounted"], "the disk is busy"
        d.update(table=True, recorded=True, holds="", another=False, emptied=d["kept"], started=False)
    elif s == "assemble" and not d["open"]:
        if d["kept"]:
            assert not d["holds"], "a restore was cleared"
        d.update(open=True, holds=d["holds"] if d["array"] else "")
    elif s == "mount":
        d.update(mounted=True, emptied=False)
    elif s == "restore" and another:
        print("bko-holt load: " + another, file=sys.stderr)
        rc = 4
        break
    elif s == "restore" and not d["holds"] == "a whole restore":
        d["started"] = True
        if os.path.exists(T + "/fail-copy"):
            os.unlink(T + "/fail-copy")
            d["holds"] = "half a restore"
            rc = 1
            break
        d["holds"] = "a whole restore"
        rc = 7 if failed else 0
    elif s == "snapshots":
        rc = 7 if failed else 0
    elif s == "close":
        d.update(open=False, mounted=False)
        rc = 1 if os.path.exists(T + "/close-fails") else 7 if through and failed else 0
json.dump(d, open(P, "w"))
sys.exit(rc)
'''

# The disk as the fakes' state has it; wipefs of the whole disk blanks it.
FAKES = {
    "lsblk": r'''case "$*" in
    "-dnro NAME,TYPE") printf 'vdb disk\nsdz disk\n' ;;
    "-lnpo NAME,TYPE /dev/vdb") printf '/dev/vdb disk\n/dev/vdb1 part\n' ;;
    "-dno SERIAL /dev/vdb") echo SER1 ;;
    "-dno MODEL /dev/vdb") echo "Fake disk" ;;
    "-dno SIZE /dev/vdb") echo 16G ;;
esac''',
    "findmnt": r'''grep -q '"mounted": true' "$FAKE_T/disk.json"''',
    "wipefs": r'''echo "wipefs $*" >>"$FAKE_T/calls"
[ "$*" != "--all /dev/vdb" ] || python3 -c 'import json, os
p = os.environ["FAKE_T"] + "/disk.json"
d = json.load(open(p))
assert not d["open"] and not d["mounted"]
d.update(table=False, holds="")
json.dump(d, open(p, "w"))' ''',
    "umount": r'''echo "umount $*" >>"$FAKE_T/calls"''',
    "blockdev": ":", "udevadm": ":", "dmesg": ":", "sync": ":",
}


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def function(path, name):
    """NAME's definition in the script at PATH, on one line or several."""
    m = re.search(rf"^{name}\(\) \{{(?: [^\n]*\}}\n|.*?^\}}\n)", Path(path).read_text(), re.M | re.S)
    assert m, f"no {name}() in {path}"
    return m.group(0)


def lines(path, first, last=None):
    """The script's lines from FIRST to the end of LAST (or to its end)."""
    t = Path(path).read_text()
    assert t.count(first) == 1 and (last is None or t.count(last) == 1), (path, first, last)
    return t[t.index(first):t.index(last) + len(last) if last else None]


def refusals():
    """keptwipe.rs's texts for a container it won't have cleared, filled in."""
    text = (LOAD_SRC / "keptwipe.rs").read_text()
    again = re.search(r'format!\("(to start again, run [^"]*)"\)', text).group(1)
    why = re.search(r'"(this session has gone on to mount [^"]*)"', text).group(1)
    out = []
    for m in re.findall(r'"(\{src\} -> \{path\}: assemble would clear [^"]*)"', text):
        m = m.replace("{start_again}", again).replace("{why}", why)
        m = m.replace("{src}", "vda").replace("{path}", "/dev/vdb").replace("{}", "vda3 (/dev/vdb3)")
        assert "{" not in m, m
        out.append(m)
    assert len(out) == 2, out
    return out


def another_backups():
    """status.rs's texts for a disk that holds another backup's copy, filled in: one with a serial of its
    own, and one whose serial another disk has too."""
    text = (LOAD_SRC / "status.rs").read_text()
    m, = re.findall(r'"(\{src\} -> \{path\}: the copy this session\'s restore began on it is [^"]*)"', text)
    that, = re.findall(r'"(give --snapshot [^"]*)"', text)
    own, twin = re.search(r'\nfn of_other\(.*?"([^"]*)".*?"([^"]*)"', text, re.S).groups()
    out = []
    for of, that in ((own.replace("{}", "3a91f0c2"), that.replace("{of}", "3a91f0c2")), (twin, "")):
        x = m
        for k, v in (("src", "vda"), ("path", "/dev/vdb"), ("of", of), ("given", "b70d52e4"), ("that", that)):
            x = x.replace("{%s}" % k, v)
        assert "{" not in x, x
        out.append(x)
    return out


def codes():
    """codes.rs's codes for these."""
    text = (LOAD_SRC / "codes.rs").read_text()
    return {x: re.search(rf'^ +{x} => "(\w+)",$', text, re.M).group(1)
            for x in ("OtherSnapshot", "RemakeAfterRestore", "Other")}


@unittest.skipUnless(BASH, "needs bash")
class Base(unittest.TestCase):
    SHELL = BASH

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-retry-"))
        self.addCleanup(shutil.rmtree, t, True)
        for d in ("bin", "holt", "work", "run"):
            (t / d).mkdir()
        for tool in TOOLS:
            (t / "bin" / tool).symlink_to(GNU.get(tool) or shutil.which(tool))
        for name, body in FAKES.items():
            exe(t / "bin" / name, f"#!{BASH}\n{body}\n")
        (t / "holt.py").write_text(FAKE_HOLT)
        exe(t / "holt" / "bko-holt", f'#!{BASH}\nexec python3 "{t}/holt.py" "$@"\n')
        (t / "refusal").write_text(refusals()[0])
        (t / "another").write_text(another_backups()[0])
        (t / "codes").write_text(json.dumps(codes()))
        (t / "run" / "layout.json").write_text("{}")
        (t / "run" / "repo-password").write_text("pw\n")
        self.disk(kept=True, table=True, recorded=False, emptied=False, open=False, mounted=False,
                  holds="the old system", another=False, array=False, other_problems=[],
                  partition_plan="wipefs --all /dev/vdb", started=False, json_problems=[])

    def disk(self, **kw):
        p = self.t / "disk.json"
        d = json.loads(p.read_text()) if p.exists() else {}
        d.update(kw)
        p.write_text(json.dumps(d))
        return d

    def fail_copy(self):
        (self.t / "fail-copy").write_text("")

    def bash(self, script, stdin=""):
        """Runs SCRIPT: its result, and load's runs, by their stages."""
        (self.t / "calls").write_text("")
        exe(self.t / "s.sh", script)
        r = subprocess.run([self.SHELL, str(self.t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60,
                           env={"PATH": str(self.t / "bin"), "FAKE_T": str(self.t), "LC_ALL": "C"})
        self.calls = (self.t / "calls").read_text().splitlines()
        self.assertNotIn("Traceback", r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stdout + r.stderr)
        return r, [c[5:] for c in self.calls if c.startswith("load ")]


@unittest.skipUnless(BASH44 and all(GNU.values()), "needs bash 4.4 or newer and GNU tee and paste, as the rescue "
                     "image has: on a Mac, Homebrew's bash and coreutils")
class Stick(Base):
    """bko-stick-restore from its plan to its end, finish included."""

    SHELL = BASH44

    def go(self, answer="ERASE", dry=False):
        t, kept = self.t, self.disk()["kept"]
        shutil.rmtree(t / "work")
        (t / "work").mkdir()
        own = "".join(function(STICK, n) for n in ("say", "run", "targets_text", "kept_refusal", "another_refusal", "finish", "src_words", "printable",
                                                     "esp_gone", "esp_words", "espcopy_words", "mkinitfs_words", "left_out_words",
                                                     "accept_empty_screen", "accept_empty_confirm", "luks_defaults_confirm", "lacking_words"))
        own += re.search(r"^ESPCOPY=.*\n", STICK.read_text(), re.M).group(0)       # as the script starts them
        own += "".join(function(LIB, n) for n in ("step", "die", "confirm_word", "load_through", "lacking", "load_ended", "late_list", "late_compare", "late_words"))
        return self.bash(f"""set -uo pipefail
WORK={t}/work LOG={t}/work/run.log BIN={t}/holt STACKSPY={BIN}/bko-stick-stacks TGT=/mnt/bko-target CFG={t}/cfg BK={t}/bk PROBE={t}/probe PWF={t}/pw
STEP=starting RESULT=FAIL REASON= DRY={'yes' if dry else 'no'} ERASING=no LOADED=no REDO=no TO_MENU=no BK_MNT=no OWN_MNT=no PW_OURS=no
ANY=no BKPART=p4 BKDISK= STICK=sdz MID=m MREL=m HOST=h OS=Deepin SNAP_ID=1 SNAP_WHEN=now SNAP_BYTES=1 SNAPARG=1:/
PARTIAL_N= HEALED=no BUILT_DEGRADED=no ROOTMETA=no ONLY_DISK=yes REPO=/r PW=/p LAYOUT={t}/run/layout.json
DEG_LINES=() TOKENS=() KEYSAID=() OTHER=() EXCLUDED=() DISKS=() SRCS=(vda) TARGETS=(vdb) LEAVE_OUT=() LEFT_IMGS=() ACCEPT=() ACC_WORDS=() ACC_HOW=() LUKSDEF=() LACKING=() UNNAMED=no LATER=0 PARTS=snapshots LATE_RC=0 LATE_WORDS= nh={2 if kept else 0}
LOAD=("$BIN/bko-holt" load "$LAYOUT" --map vda=/dev/vdb --erase /dev/vdb --only-disk vdb)
{own}
snap_text() {{ :; }}
os_of() {{ return 1; }}
meta_compare() {{ cp "$7" {t}/compared-without 2>/dev/null; [[ ! -e {t}/differs ]]; }}
late_snapshots() {{
    echo "late $1" >>{t}/calls
    [[ $1 != list ]] || return 0
    [[ ! -e {t}/late-term ]] || kill -TERM $$
    cat {t}/late-words
    return "$(cat {t}/late-rc)"
}}
trap finish EXIT
{lines(STICK, 'step "planning the restore"')}""", answer + "\n" if answer else "")

    ASKS = STATUS + " --json"       # whether snapshots are missing
    FIRST = [PLAN, RESTORE_W, ASKS, CLOSE_W, STATUS]
    AGAIN = [PLAN, PART, PART_W, RESTORE_W, ASKS, CLOSE_W, STATUS]
    EARLIER = "A restore from earlier in this boot, finished or not, is on them."

    def test_first_run_as_before(self):
        for kept in (True, False):
            self.disk(kept=kept, table=True, recorded=False, holds="the old system")
            r, load = self.go()
            self.assertEqual((r.returncode, load), (0, self.FIRST), r.stdout + r.stderr)
            self.assertNotIn(self.EARLIER, r.stdout)
            self.assertFalse((self.t / "work" / "plan-erase.txt").exists())

    def test_copy_fails_then_again(self):
        self.fail_copy()
        r, load = self.go()
        self.assertEqual((r.returncode, load), (2, [PLAN, RESTORE_W, LET_GO]), r.stdout + r.stderr)
        self.assertEqual(self.disk()["holds"], "half a restore")
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.AGAIN), r.stdout + r.stderr)
        self.assertEqual(self.disk()["holds"], "a whole restore")
        # The person is told before ERASE is asked for.
        self.assertIn(self.EARLIER, r.stdout)
        self.assertIn("the plan is to erase it first", r.stdout)

    def test_after_a_finished_restore_only_with_erase_typed(self):
        self.go()
        for answer in ("no", "erase", ""):
            r, load = self.go(answer)
            self.assertEqual((r.returncode, load), (1, [PLAN, PART]), r.stdout + r.stderr)
            self.assertIn(self.EARLIER, r.stdout)
            self.assertIn("Nothing was changed", r.stdout)
            self.assertEqual(self.disk()["holds"], "a whole restore")
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.AGAIN), r.stdout + r.stderr)

    # What load's status says of two snapshots it couldn't restore.
    LACKS = [{"path": "/.bko-holt/btrfs/U/.snapshots/7/snapshot", "at": "/.snapshots/7/snapshot", "gone": ["/.snapshots/7/info.xml"],
              "text": "the btrfs snapshot @/.snapshots/7/snapshot"},
             {"path": "/.bko-holt/btrfs/U/@old", "at": None, "gone": [], "text": "the btrfs snapshot @old\nin two lines"}]
    # One that the backup hasn't got.
    ABSENT = {"path": "@old", "state": "not-in-backup", "at": "/old", "gone": ["/info.xml"], "text": "@old: the backup hasn't got it"}

    def lacks(self, lacks=None):
        (self.t / "lacks").write_text(json.dumps(lacks or self.LACKS))

    def test_a_snapshot_that_the_backup_hasnt_got(self):
        """No failure of load's (exit 0), but the tree lacks the file beside it that was
        in the backup: the comparison is told."""
        self.lacks([self.ABSENT])
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.FIRST), r.stdout + r.stderr)
        self.assertIn("RESULT: PASS", r.stdout)
        self.assertEqual(json.loads((self.t / "compared-without").read_text())["snapshots_missing"], [self.ABSENT])
        # Beside one that failed: only that one is named as such.
        self.lacks([self.ABSENT, self.LACKS[0]])
        r, _ = self.go()
        self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
        self.assertNotIn(self.ABSENT["text"], (self.t / "work" / "RESULT").read_text())

    # Two that load makes after boot, as its status has them before it.
    LATE = [{"path": f"@s/{n}", "state": "not-made-yet", "at": f"/s/{n}", "gone": [], "text": f"@s/{n}: not made yet"} for n in (8, 9)]

    # The comparison comes between load's stages snapshots and close.
    WITH_LATE = [PLAN, RESTORE_W, ASKS, SNAPS_W, ASKS, LET_GO, STATUS]

    def late(self, after=(), rc=0, words="Of 2 btrfs snapshot(s)"):
        self.lacks(self.LATE)
        for name, text in (("lacks-after", json.dumps(after)), ("late-rc", str(rc)), ("late-words", words + "\n")):
            (self.t / name).write_text(text)

    def test_snapshots_that_load_makes_after_boot(self):
        """They aren't there when the tree is compared: the comparison is told.  The backup's list of
        them is kept before the boot stage, which wipes the password, and compared before close: what
        a passphrase typed here opened couldn't be opened again."""
        self.late()
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.WITH_LATE), r.stdout + r.stderr)
        self.assertLess(self.calls.index("late list"), self.calls.index("load " + SNAPS_W))
        self.assertEqual(self.calls[-4:], ["load " + self.ASKS, "late compare", "load " + LET_GO, "load " + STATUS])
        self.assertIn("Of 2 btrfs snapshot(s)", r.stdout.split("RESULT: PASS")[1])
        self.assertNotIn("not made yet", r.stdout)
        self.assertEqual(json.loads((self.t / "compared-without").read_text())["snapshots_missing"], self.LATE)

    def test_a_late_snapshot_that_differs_or_cant_be_compared(self):
        """One that isn't as in the backup is a failed check; one that couldn't be compared is only said."""
        for rc, want, result in ((1, 3, "RESULT: FAIL: btrfs snapshots aren't as in the backup"), (2, 0, "RESULT: PASS")):
            self.late(rc=rc, words="what was found")
            r, _ = self.go()
            self.assertEqual(r.returncode, want, r.stdout + r.stderr)
            self.assertIn(result, r.stdout)
            self.assertIn("what was found", r.stdout)

    def test_where_not_all_are_snapshots(self):
        """What no mount of a btrfs showed ("rest" in load's status) comes after boot too: the texts say subvolumes."""
        late = self.LATE + [{"path": "@data", "state": "not-made-yet", "at": "/.bko-holt/btrfs/U/@data", "text": "@data: not restored yet", "rest": True}]
        self.late(rc=1)
        self.lacks(late)
        r, _ = self.go()
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("the backup's list of the 3 btrfs subvolumes that load makes after boot", r.stdout)
        self.assertIn("RESULT: FAIL: btrfs subvolumes aren't as in the backup", r.stdout)
        self.lacks([dict(late[2], state="incomplete")])
        r, _ = self.go()
        self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
        self.assertIn("RESULT: PARTIAL: the system is restored and starts, but not all its btrfs subvolumes are", r.stdout)

    def test_a_stop_during_their_comparison(self):
        """Nothing stays open, and the system is said to be restored."""
        self.late()
        (self.t / "late-term").write_text("")
        r, load = self.go()
        self.assertEqual((r.returncode, load), (3, self.WITH_LATE[:-1]), r.stdout + r.stderr)
        self.assertFalse(self.disk()["open"] or self.disk()["mounted"])
        self.assertIn("were erased and restored, and their boot loader set up", r.stdout)

    def test_no_late_snapshots(self):
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.FIRST), r.stdout + r.stderr)
        self.assertNotIn("late list", self.calls)
        self.assertNotIn("after boot", r.stdout)

    def test_a_snapshot_that_load_could_not_make_after_boot(self):
        """Named, one that load never came to as well."""
        self.late([dict(self.LATE[0], state="incomplete", text="@s/8: failed"), self.LATE[1]])
        r, load = self.go()
        self.assertEqual((r.returncode, load), (5, [PLAN, RESTORE_W, self.ASKS, SNAPS_W, self.ASKS, self.ASKS, LET_GO, STATUS]), r.stdout + r.stderr)
        for x in ("@s/8: failed", "@s/9: not made yet"):
            self.assertIn("missing snapshot: " + x, (self.t / "work" / "RESULT").read_text())
        self.assertIn("Of 2 btrfs snapshot(s)", r.stdout)

    def test_missing_snapshots_that_status_cant_name(self):
        """What the comparison finds then may be theirs: no failed check, but said."""
        self.lacks()
        for f in ("unnamed", "differs"):
            (self.t / f).write_text("")
        r, load = self.go()
        self.assertEqual((r.returncode, load[-1]), (5, STATUS), r.stdout + r.stderr)
        self.assertIn("compare-unexpected.txt", r.stdout)
        self.assertIn("can't tell", r.stdout)

    def test_when_another_try_erases_the_finished_system(self):
        """The same boot, and nothing that load has to make again: it goes on.  Else the
        restore starts over, and that is said."""
        self.lacks()
        for kept in (False, True):
            self.disk(kept=kept, table=True, recorded=False, holds="the old system")
            r, _ = self.go()
            self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
            self.assertIn("erases the finished system too, and starts over", r.stdout)
            self.assertEqual("before this PC restarts" in r.stdout, not kept, r.stdout)

    def test_missing_snapshots_dont_stop_boot(self):
        """Load's exit 7 (docs/design/btrfs-snapshots.md): the live system is
        restored, so its boot loader is set up and it is checked, and the run
        ends non-zero with the names."""
        self.lacks()
        r, load = self.go()
        status = STATUS + " --json"
        self.assertEqual((r.returncode, load), (5, [PLAN, RESTORE_W, status, CLOSE_W, status, STATUS]), r.stdout + r.stderr)
        self.assertIn("RESULT: PARTIAL: the system is restored and starts, but not all its btrfs snapshots are", r.stdout)
        self.assertNotIn("won't start as they are", r.stdout)
        result = (self.t / "work" / "RESULT").read_text()
        self.assertTrue(result.startswith("PARTIAL\n"), result)
        self.assertIn("\nmissing snapshot: the btrfs snapshot @old in two lines\n", result)
        for x in self.LACKS:
            self.assertIn("  " + x["text"], r.stdout)
        # The comparison is told what the tree lacks for them.
        self.assertEqual(json.loads((self.t / "compared-without").read_text())["snapshots_missing"], self.LACKS)

    def test_missing_snapshots_and_a_difference(self):
        """What the comparison found is still a failed check, with the names."""
        self.lacks()
        (self.t / "differs").write_text("")
        r, _ = self.go()
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("RESULT: FAIL: the restored files differ", r.stdout)
        self.assertIn("  " + self.LACKS[0]["text"], r.stdout)

    def test_missing_snapshots_and_no_boot_loader(self):
        """Any other failure stays one: after 7 at the restore stage too."""
        self.lacks()
        (self.t / "close-fails").write_text("")
        r, _ = self.go()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("RESULT: FAIL: bko-holt load's close stage failed (exit 1)", r.stdout)

    def test_dry_run_writes_nothing(self):
        self.go()
        before = self.disk()
        r, load = self.go(answer="", dry=True)
        self.assertEqual((r.returncode, load), (0, [PLAN, PART]), r.stdout + r.stderr)
        self.assertIn(self.EARLIER, r.stdout)
        self.assertIn("Dry run: nothing was written.", r.stdout)
        self.assertEqual(self.disk(), before)

    def test_no_kept_header_as_before(self):
        self.disk(kept=False)
        self.fail_copy()
        self.go()
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.FIRST), r.stdout + r.stderr)

    def test_an_assemble_that_left_one_open(self):
        (self.t / "refusal").write_text(refusals()[1])
        self.disk(recorded=True)
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.AGAIN), r.stdout + r.stderr)

    def test_another_backup_is_erased_first(self):
        """A backup, then another one, in one boot: load won't copy it over the first, however it says so."""
        for text in another_backups():
            (self.t / "another").write_text(text)
            self.disk(kept=False)
            self.go()
            self.disk(another=True)
            r, load = self.go(answer="", dry=True)
            self.assertEqual((r.returncode, load), (0, [PLAN, JSON, PART]), r.stdout + r.stderr)
            r, load = self.go()
            self.assertEqual((r.returncode, load), (0, [PLAN, JSON] + self.AGAIN[1:]), r.stdout + r.stderr)
            self.assertIn(self.EARLIER, r.stdout)
            self.assertEqual((self.disk()["holds"], self.disk()["another"]), ("a whole restore", False))

    def test_another_backup_that_an_array_gives_back(self):
        """The plan can't see it: load stops when it has made the array again, before the copy."""
        for text in another_backups():
            (self.t / "another").write_text(text)
            self.disk(kept=False, array=True)
            self.go()
            self.disk(another=True)
            r, load = self.go()
            self.assertEqual((r.returncode, load),
                             (0, [PLAN, RESTORE_W, JSON, LET_GO, PART_W, RESTORE_W, self.ASKS, CLOSE_W, STATUS]),
                             r.stdout + r.stderr)
            self.assertEqual((self.disk()["holds"], self.disk()["another"]), ("a whole restore", False))

    def test_any_other_problem_still_refuses(self):
        self.go()
        self.disk(other_problems=["vda3: no key for it"])
        r, load = self.go()
        self.assertEqual((r.returncode, load), (1, [PLAN, JSON]), r.stdout + r.stderr)
        self.assertIn("vda3: no key for it", r.stdout)
        self.assertEqual(self.disk()["holds"], "a whole restore")
        self.disk(kept=False, another=True)
        r, load = self.go()
        self.assertEqual((r.returncode, load), (1, [PLAN, JSON]), r.stdout + r.stderr)

    def test_an_erase_that_names_another_disk_is_refused(self):
        self.go()
        self.disk(partition_plan="wipefs --all /dev/sdz")
        r, load = self.go()
        self.assertEqual((r.returncode, load), (1, [PLAN, PART]), r.stdout + r.stderr)
        self.assertIn("the plan touches /dev/sdz", r.stdout)


class Bs1(Base):
    """bs1-restore from its plan to the restore; --erase-serial is checked
    before any of it, on every run."""

    def go(self, plan_only=False, load_wipes=False):
        t = self.t
        shutil.rmtree(t / "work")
        (t / "work").mkdir()
        own = "".join(function(BS1_COMMON, n) for n in ("say", "step", "die", "run", "must", "load_through", "lacking"))
        return self.bash(f"""set -uo pipefail
ATTEMPT={t}/work LOG={t}/work/restore.log RUN={t}/run BIN={t}/holt HERE={t} STEP=starting
FREEBSD= FIT= REFORMAT=() ONLY_DISK=yes PLAN_ONLY={'yes' if plan_only else 'no'} WIPED=no ERASE=SER1
LACKING=() UNNAMED=no LATER=0 PARTS=snapshots LOAD_WIPES={'yes' if load_wipes else 'no'} RUNDIR={t}/rundir HOLT_RUN={t}/holt-run
REPO=/r SNAP=/ disk=vdb drive=sdz stick=sdz bystanders=
layout_is_uefi() {{ return 1; }}
layout_keys() {{ :; }}
archiver_for() {{ echo rustic-bko; }}
on_disk() {{ return 1; }}
{own}{function(BS1_RESTORE, "kept_refusal")}{function(BS1_RESTORE, "remake_refusal")}{function(BS1_RESTORE, "load_wiped")}
{re.search(r"^LOAD_WIPES_PY='.*?^'$", BS1_RESTORE.read_text(), re.M | re.S).group(0)}
{re.search(r"^SOURCE_DISK_PY='.*?^'$", BS1_RESTORE.read_text(), re.M | re.S).group(0)}
{lines(BS1_RESTORE, 'step "planning the restore"', 'bko-holt load skipped what it had to redo: $skipped"' + chr(10) + 'fi')}
echo "WIPED=$WIPED"
""")

    def let_go(self):
        """What load's close leaves: nothing open (its boot stage aside)."""
        self.disk(open=False, mounted=False)

    ASKS = STATUS + " --json"
    FIRST = [PLAN, RESTORE_W, ASKS]
    AGAIN = [PLAN, PART, PART_W, RESTORE_W, ASKS]
    WIPES = ["wipefs --all /dev/vdb1", "wipefs --all /dev/vdb"]

    def wipes(self):
        return [c for c in self.calls if c.startswith("wipefs")]

    def test_first_run_as_before(self):
        for kept in (True, False):
            self.disk(kept=kept, table=True, recorded=False, holds="the old system")
            r, load = self.go()
            self.assertEqual((r.returncode, load, self.wipes()), (0, self.FIRST, self.WIPES), r.stdout + r.stderr)
            self.let_go()

    def test_copy_fails_then_again(self):
        self.fail_copy()
        r, load = self.go()
        self.assertEqual((r.returncode, load), (1, [PLAN, RESTORE_W]), r.stdout + r.stderr)
        self.let_go()
        r, load = self.go()
        self.assertEqual((r.returncode, load, self.wipes()), (0, self.AGAIN, self.WIPES), r.stdout + r.stderr)
        self.assertEqual(self.disk()["holds"], "a whole restore")
        # The erase is planned before the wipe, and run after it.
        self.assertLess(self.calls.index("load " + PART), self.calls.index(self.WIPES[0]))
        self.assertLess(self.calls.index(self.WIPES[1]), self.calls.index("load " + PART_W))

    def test_after_a_finished_restore(self):
        self.go()
        self.let_go()
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.AGAIN), r.stdout + r.stderr)

    def test_erase_serial_is_checked_first(self):
        t = BS1_RESTORE.read_text()
        gate = t.index('if [[ $ERASE != "$INTERNAL_SERIAL" ]]; then')
        self.assertLess(gate, t.index('"${LOAD[@]}"'))

    def test_plan_only_writes_nothing(self):
        self.go()
        self.let_go()
        before = self.disk()
        r, load = self.go(plan_only=True)
        self.assertEqual((r.returncode, load, self.wipes()), (0, [PLAN, PART], []), r.stdout + r.stderr)
        self.assertIn("plan only: nothing has been erased", r.stdout)
        self.assertIn("a restore without --plan-only erases it first", r.stdout)
        self.assertEqual(self.disk(), before)

    def test_no_kept_header_as_before(self):
        self.disk(kept=False)
        self.fail_copy()
        self.go()
        self.let_go()
        r, load = self.go()
        self.assertEqual((r.returncode, load), (0, self.FIRST), r.stdout + r.stderr)

    # --- with --load-wipes: load lets go of the disk and wipes it, not the script ---

    def test_load_wipes_first_run(self):
        for kept in (True, False):
            self.disk(kept=kept, table=True, recorded=False, holds="the old system")
            r, load = self.go(load_wipes=True)
            # (The disk holds a system and load has no record of it: --erase wipes it.)
            self.assertEqual((r.returncode, load, self.wipes()), (0, [PLAN, "--json", RESTORE_W, self.ASKS], []), r.stdout + r.stderr)
            self.assertIn("WIPED=yes", r.stdout)
            self.let_go()

    def test_load_wipes_over_this_boots_restore(self):
        """The kept headers' refusal: load --only partition wipes, then the
        rest, whose partition stage is then rightly done already."""
        for fail in (False, True):
            self.disk(kept=True, table=True, recorded=False, emptied=False, holds="the old system")
            if fail:
                self.fail_copy()
            r, _ = self.go(load_wipes=True)
            self.assertEqual(r.returncode, int(fail), r.stdout + r.stderr)
            self.let_go()
            r, load = self.go(load_wipes=True)
            self.assertEqual((r.returncode, load, self.wipes()), (0, self.AGAIN, []), r.stdout + r.stderr)
            self.assertIn("# ---- partition: done already", r.stdout)
            self.assertIn("WIPED=yes", r.stdout)
            self.assertEqual(self.disk()["holds"], "a whole restore")
            self.let_go()

    def test_load_wipes_plan_only_writes_nothing(self):
        self.go()
        self.let_go()
        before = self.disk()
        r, load = self.go(plan_only=True, load_wipes=True)
        self.assertEqual((r.returncode, load, self.wipes()), (0, [PLAN, PART], []), r.stdout + r.stderr)
        self.assertIn("load --only partition wipes /dev/vdb", r.stdout)
        self.assertEqual(self.disk(), before)

    def test_load_wipes_needs_a_partition_stage_to_run(self):
        self.go()
        self.let_go()
        self.disk(partition_plan="# (nothing to do)")
        r, load = self.go(load_wipes=True)
        self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN, PART], []), r.stdout + r.stderr)
        self.assertIn("has no partition stage to run (plan-erase.txt); nothing has been erased", r.stdout)

    def test_load_wipes_the_wipe_has_to_show_in_loads_log(self):
        self.go()
        self.let_go()
        (self.t / "no-dd").write_text("")
        r, load = self.go(load_wipes=True)
        self.assertEqual((r.returncode, load), (1, self.AGAIN), r.stdout + r.stderr)
        self.assertIn("its log doesn't show /dev/vdb zeroed", r.stdout)

    REMADE = [PLAN, "--json", PART, PART_W, RESTORE_W, ASKS]

    def keys_left(self):
        """The --json plan's private key copies left in RUNDIR."""
        d = self.t / "rundir"
        return sorted(p.name for p in d.iterdir() if p.name.startswith("load-keys.")) if d.exists() else []

    def test_load_wipes_over_this_boots_restore_without_kept_headers(self):
        """No kept header: the text plan passes over a restore that began on
        the disk earlier in this boot, finished or not, and load's --json plan
        refuses it for that alone (remake_after_restore, its table recorded:
        no partition stage).  The way on is the kept headers': load --only
        partition planned, then run after the checks, then the rest."""
        self.disk(kept=False)
        for fail in (False, True):
            self.disk(table=True, recorded=False, emptied=False, holds="the old system", started=False)
            if fail:
                self.fail_copy()
            r, _ = self.go(load_wipes=True)
            self.assertEqual(r.returncode, int(fail), r.stdout + r.stderr)
            self.let_go()
            r, load = self.go(load_wipes=True)
            self.assertEqual((r.returncode, load, self.wipes()), (0, self.REMADE, []), r.stdout + r.stderr)
            self.assertIn("load won't make it anew without wiping it", r.stdout)
            self.assertIn("load --only partition wipes /dev/vdb", r.stdout)
            self.assertIn("# ---- partition: done already", r.stdout)
            self.assertIn("WIPED=yes", r.stdout)
            self.assertNotIn("the partition stage wipes /dev/vdb", r.stdout)
            self.assertEqual(self.disk()["holds"], "a whole restore")
            self.assertEqual(self.keys_left(), [])
            codes = {p["code"] for p in json.loads((self.t / "work" / "plan.json").read_text())["problems"]}
            self.assertEqual(codes, {"remake_after_restore"})
            self.let_go()

    def test_load_wipes_remake_plan_only_writes_nothing(self):
        self.disk(kept=False)
        self.go()
        self.let_go()
        before = self.disk()
        r, load = self.go(plan_only=True, load_wipes=True)
        self.assertEqual((r.returncode, load, self.wipes()), (0, [PLAN, "--json", PART], []), r.stdout + r.stderr)
        self.assertIn("a restore without --plan-only erases it first", r.stdout)
        self.assertEqual(self.disk(), before)

    def test_load_wipes_remake_and_anything_else_still_refuses(self):
        """Another problem in the --json plan beside remake_after_restore:
        refused as before, nothing planned, nothing erased."""
        self.disk(kept=False)
        self.go()
        self.let_go()
        before = self.disk()
        for other in ({"code": "key_file_unsafe", "text": "/k/pw: its directory is 755", "name": "pw"},
                      {"code": "remake_after_restore", "text": "vda -> /dev/sdz: format would make it anew",
                       "disk": "vda", "target": "sdz", "stage": "format"},
                      {"code": "other", "text": "something else"}):
            self.disk(json_problems=[other])
            r, load = self.go(load_wipes=True)
            self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN, "--json"], []), (other, r.stdout + r.stderr))
            self.assertIn("load's --json plan failed (exit 4, plan.json); nothing has been erased", r.stdout)
            self.assertNotIn("load won't make it anew", r.stdout)
            self.assertFalse((self.t / "work" / "plan-erase.txt").exists())
            self.assertEqual(self.keys_left(), [])
            self.disk(json_problems=[])
            self.assertEqual(self.disk(), before)

    def test_load_wipes_partition_plan_refused_after_remake(self):
        """The erase's own plan is checked as the kept headers' is: one that
        names another disk stops before anything is erased."""
        self.disk(kept=False)
        self.go()
        self.let_go()
        self.disk(partition_plan="wipefs --all /dev/sdz")
        r, load = self.go(load_wipes=True)
        self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN, "--json", PART], []), r.stdout + r.stderr)
        self.assertIn("the plan touches /dev/sdz; nothing has been erased", r.stdout)

    def test_load_wipes_a_recorded_table_alone_still_refuses(self):
        """load wrote the table this boot, but no restore began on it: no
        remake_after_restore, and the --json plan says its partition stage
        wouldn't run (will_erase false): refused, as before."""
        self.disk(kept=False)
        self.go()
        self.let_go()
        self.disk(started=False)
        r, load = self.go(load_wipes=True)
        self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN, "--json"], []), r.stdout + r.stderr)
        self.assertIn("the partition stage would not run", r.stdout)

    def test_any_other_problem_still_refuses(self):
        self.go()
        self.let_go()
        self.disk(other_problems=["vda3: no key for it"])
        for load_wipes in (False, True):
            r, load = self.go(load_wipes=load_wipes)
            self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN] + [JSON] * load_wipes, []), r.stdout + r.stderr)
            self.assertIn("the restore plan found problems (exit 4); nothing has been erased", r.stdout)

    def test_another_backup_stops_it_and_load_wipes_starts_over(self):
        """load won't copy over another backup's restore from this boot: nothing is erased.  --load-wipes asks for
        that; not where load names no snapshot: files copied by hand, or maybe another disk's."""
        for text, named in zip(another_backups(), (True, False)):
            (self.t / "another").write_text(text)
            self.disk(kept=False, table=True, recorded=False, holds="the old system", started=False, another=False)
            r, _ = self.go()
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.let_go()
            before = self.disk(another=True)
            r, load = self.go()
            self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN], []), r.stdout + r.stderr)
            self.assertIn("the restore plan found problems (exit 4); nothing has been erased", r.stdout)
            r, load = self.go(load_wipes=True)
            calls = self.REMADE if named else [PLAN, JSON]
            self.assertEqual((r.returncode, load, self.wipes()), (int(not named), calls, []), r.stdout + r.stderr)
            self.assertEqual(self.keys_left(), [])
            if named:
                self.assertEqual((self.disk()["holds"], self.disk()["another"]), ("a whole restore", False))
            else:
                self.assertIn("the restore plan found problems (exit 4); nothing has been erased", r.stdout)
                self.assertEqual(self.disk(), before)
            self.let_go()

    def test_an_erase_that_names_another_disk_is_refused(self):
        self.go()
        self.let_go()
        self.disk(partition_plan="wipefs --all /dev/sdz")
        r, load = self.go()
        self.assertEqual((r.returncode, load, self.wipes()), (1, [PLAN, PART], []), r.stdout + r.stderr)
        self.assertIn("the plan touches /dev/sdz", r.stdout)


class Words(Base):
    """kept_refusal reads what load prints, the same in both scripts."""

    def test_loads_own_words(self):
        plan = (LOAD_SRC / "plan.rs").read_text()
        self.assertIn(r'''"#\n# Problems ({}): nothing can be written until they're fixed\n"''', plan)
        self.assertIn(r'format!("#   - {x}\n")', plan)

    def test_one_function(self):
        self.assertEqual(function(STICK, "kept_refusal"), function(BS1_RESTORE, "kept_refusal"))
        for n in ("load_through", "lacking", "load_ended", "lacking_removed"):
            self.assertEqual(function(LIB, n), function(BS1_COMMON, n))
        for n in ("late_list", "late_compare", "late_words", "late_snapshots"):
            self.assertEqual(function(LIB, n), function(BS1_RESTORE, n))

    def test_lacking_removed(self):
        """Of rustic-bko diff's lines, those of a snapshot that failed: what the
        restored tree lacks, and what is kept of it; and load's own list of them
        (KDE Linux mounts its btrfs's top level at /); no other path."""
        doc, diff = self.t / "lacking.json", self.t / "diff.txt"
        doc.write_text(json.dumps({"own_files": ["/.bko-holt-state"], "snapshots_missing": [
            {"path": "@s/7", "state": "incomplete", "at": "/s/7", "gone": ["/i/7.xml"], "kept_at": "/top/.bko-holt-unfinished-7", "text": "t"},
            {"path": "@s/8", "state": "not-in-backup", "at": "/s/8", "gone": ["/i/8.xml"], "kept_at": None, "text": "t"}]}))
        ours = ['-    "s/7"', '-    "s/7/etc/a b"', '-    "i/7.xml"', '-    "i/8.xml"',
                '+    ".bko-holt-state"', '+    "top/.bko-holt-unfinished-7"', '+    "top/.bko-holt-unfinished-7/etc"']
        others = ['-    "s/70"', '+    ".bko-holt-x"', '+    "etc/.bko-holt-state"', '+    "top/x"', 'M    "s/7/etc"', '-    "etc/s/7"', "Others: 1 new, 2 removed"]
        diff.write_text("\n".join(ours + others) + "\n")
        text = function(LIB, "lacking") + function(LIB, "lacking_removed")
        for f, want in ((doc, len(ours)), (self.t / "none.json", 0)):
            r, _ = self.bash(text + f'lacking_removed "{f}" "{diff}"\n')
            self.assertEqual((r.returncode, r.stdout), (0, f"{want}\n"), r.stderr)

    def test_lacking_removed_what_no_mount_showed(self):
        """What the backup has of a btrfs that no mount showed never comes into the tree, missing or not:
        each of its lines once.  The directory above only where its own images' count hasn't it."""
        doc, diff = self.t / "lacking.json", self.t / "diff.txt"
        doc.write_text(json.dumps({"snapshots_missing": [
            {"path": "/", "state": "incomplete", "at": "/.bko-holt/btrfs/U", "gone": [], "text": "t", "rest": True}]}))
        row = ['-    ".bko-holt/btrfs/"', '-    ".bko-holt/btrfs/U/"', '-    ".bko-holt/btrfs/U/f"', '-    ".bko-holt/btrfs/V/f"']
        above, images = ['-    ".bko-holt/"'], ['-    ".bko-holt/rawpart/"', '-    ".bko-holt/rawpart/a.img"']
        others = ['+    ".bko-holt/btrfs/V/g"', '-    ".bko-holt/btrfsx"', 'M    ".bko-holt/btrfs/V/h"']
        text = function(LIB, "lacking") + function(LIB, "lacking_removed")
        for what, want in ((row + others, 4), (row + above + others, 5), (row + above + images, 4), (above, 0)):
            diff.write_text("\n".join(what) + "\n")
            r, _ = self.bash(text + f'lacking_removed "{doc}" "{diff}"\n')
            self.assertEqual((r.returncode, r.stdout), (0, f"{want}\n"), (what, r.stderr))

    def test_no_script_stops_at_missing_snapshots(self):
        """Load's exit 7 isn't a failure to stop at, after either stage: each
        script goes by load_through, and judges the end by load_ended."""
        holt = re.search(r"^pub const EXIT_SNAPSHOTS: u8 = (\d+);", (LOAD_SRC / "mod.rs").read_text(), re.M).group(1)
        self.assertIn(f"[[ $rc -eq {holt} ]] || return", function(LIB, "load_through"))
        for path in (STICK, BS1_RESTORE, BIN / "bko-realworld-1a"):
            text = path.read_text()
            self.assertNotIn("--through restore --commit", text, path)
            self.assertNotIn("--through close --commit", text, path)
            self.assertRegex(text, r'load_through restore "\$\w+"')
            self.assertRegex(text, r'load_through close "\$\w+" \|\| die ')
            self.assertRegex(text, r'&& load_ended "\$\w+/status.txt" \|\|\n    die ')
            # The snapshots that come after boot: listed before it, compared before close.
            order = [text.index(x) for x in ("\nlate_list ", " load_through snapshots ", "\nlate_compare ", "\nload_through close ")]
            self.assertEqual(order, sorted(order), path)
            self.assertRegex(text, r"\n\[\[ \$LATE_RC -(eq 0|ne 1) \]\] \|\|\s+die ")
            self.assertRegex(text, r"\[\[ \$\{#LACKING\[@\]\} -eq 0 \]\] \|\| *\n? *(die |\{ RESULT=PARTIAL .*exit 5; \})")

    def test_kept_refusal(self):
        kept, left_open = refusals()
        other = "vda3: no key for it"
        for problems, count, want in (([kept], 1, 0), ([kept, left_open], 2, 0), ([kept, other], 2, 1),
                                      ([other], 1, 1), ([], 0, 1),
                                      # A problem of two lines hides what follows it: not only that one.
                                      ([kept + "\nmore", other], 2, 1)):
            text = "# Disks:\n#   vda -> /dev/vdb\n"
            if count:
                text += f"#\n# Problems ({count}): nothing can be written until they're fixed\n"
                text += "".join(f"#   - {p}\n" for p in problems)
            text += "#\n# Notes:\n#   - a note\n\n# ---- partition ----\n"
            (self.t / "plan.txt").write_text(text)
            r, _ = self.bash(function(STICK, "kept_refusal") + f'kept_refusal "{self.t}/plan.txt"\n')
            self.assertEqual(r.returncode, want, (problems, r.stderr))

    def test_remake_code(self):
        """remake_refusal reads load's own code and fields (codes.rs, status.rs)."""
        codes = (LOAD_SRC / "codes.rs").read_text()
        self.assertIn('RemakeAfterRestore => "remake_after_restore"', codes)
        self.assertIn('OtherSnapshot => "other_snapshot"', codes)
        status = (LOAD_SRC / "status.rs").read_text()
        self.assertIn("Problem::new(ProblemCode::RemakeAfterRestore, text)", status)
        self.assertIn('.with("target", tgt)', status)
        self.assertIn('.with("snapshot", snap)', status)
        by_hand = (LOAD_SRC / "anew.rs").read_text()
        self.assertRegex(by_hand, r"""ProblemCode::OtherSnapshot, text\)
 +\.with\("disk", src\)
 +\.with\("target", tgt\)
 +\.with\("snapshot", Value::Null\)""")

    def test_remake_refusal(self):
        def remake(target="vdb", stage="format"):
            return {"code": "remake_after_restore", "text": "t", "disk": "vda", "target": target, "stage": stage}
        another = {"code": "other_snapshot", "text": "t", "disk": "vda", "target": "vdb", "snapshot": "3a91f0c2"}
        plan = {"format": "bko-holt-plan", "ok": False, "exit": 4}
        for doc, want in (({**plan, "problems": [remake()]}, 0),
                          ({**plan, "problems": [another]}, 0), ({**plan, "problems": [another, remake()]}, 0),
                          ({**plan, "problems": [{**another, "snapshot": None}]}, 1),
                          ({**plan, "problems": [{**another, "target": "sdz"}]}, 1),
                          ({**plan, "problems": [remake(stage="assemble"), remake()]}, 0),
                          ({**plan, "problems": [remake(), {"code": "other", "text": "no key"}]}, 1),
                          ({**plan, "problems": [{"code": "key_file_unsafe", "text": "755"}]}, 1),
                          ({**plan, "problems": [remake(target="sdz")]}, 1),
                          ({**plan, "problems": [remake(target="/dev/vdb")]}, 1),
                          ({**plan, "problems": [{k: v for k, v in remake().items() if k != "target"}]}, 1),
                          ({**plan, "problems": []}, 1), (plan, 1),
                          ({**plan, "format": "bko-holt-error", "problems": [remake()]}, 1),
                          ([remake()], 1), ("garbage", 1), (None, 1)):
            f = self.t / "plan.json"
            if doc is None:
                f.unlink(missing_ok=True)
            else:
                f.write_text(doc if isinstance(doc, str) else json.dumps(doc))
            r, _ = self.bash(function(BS1_RESTORE, "remake_refusal") + f'remake_refusal "{f}" vdb\n')
            self.assertEqual(r.returncode, want, (doc, r.stderr))
            self.assertEqual(r.stdout + r.stderr, "", doc)


if __name__ == "__main__":
    unittest.main()
