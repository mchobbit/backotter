"""SticTest1's checks judge only what the step they judge wrote (script audit issue 15, 2026-12-23):
a recorder or a comparison that dies, an earlier restore's record still there or none at all, is a
FAIL that names it, never a PASS (nor a LIMIT, which is filed as one).

mint22, mx25, pop24 and zorin18: inner.sh's own run_fs with its judge().  qubes43 and sculpt2610:
check.sh's own restores and comparisons.  Backups, restores and file systems are stand-ins, and so
is fsmeta.py's record (it needs Linux and the fixture's metadata): it writes a made-up record, or
dies where the test says and where its tree isn't there, as the real one does.  Its compare is the
real one.  What a check says then goes through its own check.sh's summary and rows_stic's judge:
the verdict its Test2 cell gets.

JudgePy: the judge.py's that read what inner.sh's comparison of the source after its backups left."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
TESTVM = HERE.parent.parent
ST1 = TESTVM / "stictest1"
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))

import shtools  # noqa: E402
from t2lib import rows_stic as RS  # noqa: E402

BASH = shtools.bash()
LIMITS = json.loads((TESTVM / "test2" / "stic" / "limits.json").read_text(encoding="utf-8"))
ONLINE = ("mint22", "mx25", "pop24", "zorin18")
OFFLINE = ("qubes43", "sculpt2610")
DIRECTIONS = ("restic->restic", "restic->rustic", "rustic->restic", "rustic->rustic")     # as run_fs takes them


def entry(kind, **more):
    return dict({"type": kind, "mode": 0o644, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "xattrs": {}, "flags": 0, "projid": 0}, **more)


def file(sha, **more):
    return entry("file", size=3, blocks=8, sha256=sha, holes=False, hole_blocks=0, **more)


LINKS = ["hardlink-a", "hardlink-b"]
RESTORED = {".": entry("dir"), "sub": entry("dir"), "sub/lost": file("aa"), "zeros": file("00"), "link": entry("symlink", target="zeros"),
            "hardlink-a": file("bb", links=LINKS), "hardlink-b": file("bb", links=LINKS)}
SOURCE = dict(RESTORED, socket=entry("socket"))         # inner.sh's fixture has one, which no tool backs up
RECORDS = {"restored": RESTORED, "source": SOURCE, "lost": {k: v for k, v in RESTORED.items() if k != "sub/lost"},
           "atime": dict(SOURCE, link=entry("symlink", target="zeros", atime=2))}

# python3 as the scripts call it.  FAULTS, one a line: "record OUT N FAULT" or "compare AFTER N FAULT"
# (the Nth call for that file, * for each): dies (a traceback, exit 1), killed, or one of RECORDS.
PYTHON3 = r'''
python3() {
    local cmd=${2:-} of=${4:-} n c f k w what=""
    [[ $1 == "$ST/fsmeta.py" ]] || { "$PY" -S "$@"; return; }
    of=${of##*/}; printf x >>"$W/.$cmd-$of"; read -r n <"$W/.$cmd-$of"
    while read -r c f k w; do [[ $c == "$cmd" && $f == "$of" && ( $k == "${#n}" || $k == "*" ) ]] && what=$w; done <<<"$FAULTS"
    [[ $cmd != record || -d $3 ]] || what=dies
    case $what in
        killed) return 137 ;;
        dies) printf 'Traceback (most recent call last):\n  File "fsmeta.py", line 1, in main\nPermissionError: [Errno 13] Permission denied: %s\n' "'$3/x'" >&2; return 1 ;;
    esac
    if [[ $cmd == compare ]]; then "$PY" -S "$FSMETA" "${@:2}"; return; fi
    [[ -n $what ]] || case $of in before-*|after-backup-*) what=source ;; *) what=restored ;; esac
    printf '%s\n' "${RECORDS[$what]}" >"$4"
}
'''
# run_fs's world: each file system a directory, each backup and restore exits 0.
ONLINE_STUBS = r'''
RESTIC=restic RUSTIC=rustic NRRESTIC=restic NRRUSTIC=rustic
mkfs_of() { rm -rf "$W/$2"; mkdir -p "$W/$2"; }
unmount_of() { rm -rf "$W/$1"; }
fixture() { mkdir -p "$1/anc1/anc2/data"; printf '%s\n' xattr-user xattr-trusted acl-access cap-made projid >"$1/.made"; }
backup() { :; }; restore() { :; }; nodes() { echo node >"$3"; }; rt_node_diff() { :; }; rt_nodes() { printf 'a\tmtime=@0.0\tuid=0\n'; }
stat() { echo 0; }; dot() { echo "mode 755"; }; rt_dot_check() { :; }; id() { :; }; find() { printf '%s' "$HELD"; }
pyx() { :; }; mount() { :; }; sync() { :; }; chattr() { :; }; chown() { :; }; touch() { :; }; truncate() { :; }; mkfifo() { :; }; dd() { :; }
setpriv() { [[ $t == "$NOTREE" ]] || mkdir -p "$D/$t"; }     # tool $t's non-root restore, into $D/$t
# (A third of a run's processes: the fixture's list, and the node lines, which are no sparse files'.)
grep() { case $1 in -qx) [[ $'\n'$(<"$3")$'\n' == *$'\n'"$2"$'\n'* ]] ;; -P) return 1 ;; *) command grep "$@" ;; esac; }
'''
OFFLINE_STUBS = r'''
SCR=$W C=$ST S=$W/src RESTIC=tool RUSTIC=tool
mkfs_dst() { mkdir -p "$SCR/$1"; }; drop_dst() { rm -rf "$SCR/$1"; }; chown() { :; }
tool() { local a d; for a; do [[ $a != "$SCR/"*[a-z]2[a-z]* ]] || d=$a; done; [[ $d == "$SCR/$NOTREE" ]] || mkdir -p "$d$S"/{etc/default,boot,depot}; }
mkdir -p "$S"; python3 "$C/fsmeta.py" record "$S" "$SCR/before.json"
'''


def text(guest, name):
    return (ST1 / guest / name).read_text(encoding="utf-8")


@unittest.skipUnless(BASH, "no bash 4.4 here")
class Records(unittest.TestCase):
    def run_check(self, guest, faults=(), filter=".", held="", notree=""):
        """GUEST's comparisons with FAULTS: ([(need, status, detail)] of the check's own lines, what
        check.sh prints of them, rows_stic's verdict).  HELD: what a new file system held besides
        mkfs's own (inner.sh: not a fresh target).  NOTREE: the restore that exits 0 and writes nothing."""
        check = text(guest, "check.sh")
        if guest in ONLINE:
            t = text(guest, "inner.sh")
            own = [n for n in ("ck", "log", "need_of", "record", "compare", "judge", "nodot", "run_fs") if re.search(rf"^{n}\(\) {{", t, re.M)]
            script = (re.search(r'^ALLNEEDS=\(.*?"\)$', t, re.M | re.S)[0] + "\n" + "".join(shtools.bash_function(t, n) for n in own)
                      + ONLINE_STUBS + "run_fs ext4\n")
        else:
            a = check.index("restore() {  # TOOL REPO DST")
            script = shtools.bash_function(check, "ck") + OFFLINE_STUBS + check[a:check.index('\nck "', a)] + "\n"
        records = "declare -A RECORDS=(" + " ".join(f"[{k}]='{json.dumps(v)}'" for k, v in RECORDS.items()) + ")\n"
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            (d / "w/repos").mkdir(parents=True)
            env = dict(os.environ, ST=str(d / "st"), W=str(d / "w"), PY=sys.executable, FSMETA=str(TESTVM / "compare/fsmeta.py"),
                       FAULTS="\n".join(faults), FILTER=filter, HELD=held, NOTREE=notree)
            r = subprocess.run([BASH, "-c", "set -uo pipefail\n" + records + PYTHON3 + script + 'echo "inner: done"\n'], env=env, cwd=d,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, errors="replace", timeout=600)
            (d / "log").write_text(r.stdout)
            argv = ["0", "bin"] if guest in ONLINE else ["bin", filter]
            summary = re.findall(r"<<'PY'[^\n]*\n(.*?)\nPY\n", check, re.S)[-1]       # check.sh's last program
            s = subprocess.run([sys.executable, "-S", "-c", summary, str(d / "log"), str(d / "results.json"), *argv],
                               stdout=subprocess.PIPE, universal_newlines=True, timeout=600)
        self.assertIn("inner: done", r.stdout, r.stderr[-2000:])
        lines = [tuple(l.split("\t")[1:]) for l in r.stdout.splitlines() if l.startswith("CK\t")]
        self.assertTrue(all(len(l) == 3 for l in lines), lines)       # else the summary drops it
        return lines, s.stdout, RS.judge(RS.parse_lines(s.stdout), s.returncode, limits_classed=LIMITS[guest])[0]

    def each(self, *runs):
        """RUNS, [(guest, run_check's arguments)], side by side: [(guest, lines, summary, verdict)]."""
        with ThreadPoolExecutor(4) as ex:
            return [(g,) + got for (g, _), got in zip(runs, ex.map(lambda r: self.run_check(r[0], **r[1]), runs))]

    def status(self, lines, need, label=""):
        return [st for n, st, d in lines if n.startswith(need) and label in d]

    def judged(self, lines, direction):
        """How many needs judge() called PASS for one restore (then the detail is "FS DIRECTION", no more)."""
        return sum(st == "PASS" and d == f"ext4 {direction}" and not n.startswith((".", "restore ")) for n, st, d in lines)

    def said(self, lines, what):
        """A FAIL, of the need itself or of harness, has the text WHAT."""
        self.assertTrue([d for _, st, d in lines if st == "FAIL" and what in d], (what, [l for l in lines if l[1] != "PASS"]))

    def test_a_good_run_passes(self):
        for g, lines, summary, verdict in self.each(*((g, {}) for g in ONLINE + OFFLINE)):
            with self.subTest(g):
                self.assertEqual((verdict, [l for l in lines if l[1] == "FAIL"]), ("PASS", []), summary)
                if g in ONLINE:
                    self.assertEqual([self.judged(lines, d) for d in DIRECTIONS], [17] * 4)

    # --- inner.sh of mint22, mx25, pop24 and zorin18 ----------------------------------------------

    def test_a_dead_recorder_leaves_no_direction_the_last_one_s_record(self):
        # The first restore is good, the second lost a file and its recorder died of it.
        for g, lines, summary, verdict in self.each(*((g, {"faults": ["record after-ext4.json 2 dies"]}) for g in ONLINE)):
            with self.subTest(g):
                self.assertEqual(([self.judged(lines, d) for d in DIRECTIONS], verdict), ([17, 0, 17, 17], "HARNESS"), summary)
                self.said(lines, "ext4 restic->rustic: fsmeta.py record ended with 1: PermissionError: [Errno 13] Permission denied: ")
                self.said(lines, "ext4 restic->rustic: no comparison: fsmeta.py compare ended with 1: FileNotFoundError: ")

    def test_no_record_at_all(self):
        # (The source's record moved a symlink's own atime only: still a LIMIT.)
        faults = ["record after-ext4.json * killed", "record after-backup-ext4.json 1 atime"]
        for g, lines, summary, verdict in self.each(*((g, {"faults": faults}) for g in ONLINE)):
            with self.subTest(g):
                self.assertEqual([self.judged(lines, d) for d in DIRECTIONS], [0] * 4, summary)
                self.assertIn(verdict, ("HARNESS", "FAIL"), summary)
                self.said(lines, "ext4 rustic->rustic: fsmeta.py record ended with 137: ")
                self.assertEqual(self.status(lines, "backup leaves the source unchanged (atimes)"), ["LIMIT"])

    def test_each_other_comparison(self):
        over = ("restore over a changed tree (a hard-linked file changed)", "restore over existing immutable/append-only files")
        faults = ["record after-ext4.json 4 lost",              # a lost file its recorder sees, as ever
                  "compare after-ext4.json 3 killed", "compare after-backup-ext4.json 1 dies",
                  "compare after2-nodot.json 2 dies", "record after2-ext4.json 3 dies"]
        for g, lines, summary, verdict in self.each(*((g, {"faults": faults, "notree": "rustic"}) for g in ONLINE)):
            with self.subTest(g):
                self.assertEqual(([self.judged(lines, d) for d in DIRECTIONS], verdict), ([17, 17, 0, 16], "FAIL"), summary)
                self.assertEqual(self.status(lines, "contents, types, sizes", "ext4 rustic->rustic: missing 2 e.g. ['socket', 'sub/lost']"), ["FAIL"])
                self.said(lines, "ext4 rustic->restic: no comparison: fsmeta.py compare ended with 137: ")
                # A LIMIT here would be filed as a PASS: limits.json classes this need for three of them.
                self.assertEqual(self.status(lines, "backup leaves the source unchanged (atimes)"), ["FAIL"])
                self.assertEqual([self.status(lines, need) for need in over], [["PASS", "FAIL", "FAIL", "PASS"]] * 2)
                # rustic's non-root restore wrote nothing: restic's tree isn't judged again for it.
                self.assertEqual(self.status(lines, "non-root backup and restore"), ["FAIL"])
                self.said(lines, "ext4: rustic: no comparison: ")

    def test_a_target_that_held_something_and_a_filter(self):
        # Then judge() has nodot's copies, "." left out.  A NEED_FILTER (runs by hand) hides no fault.
        (_, lines, summary, verdict), = self.each(("mint22", {"faults": ["record after-ext4.json 2 dies"], "held": "data ", "filter": "^symlinks$"}))
        self.assertEqual(([self.judged(lines, d) for d in DIRECTIONS], verdict), ([1, 0, 1, 1], "HARNESS"), summary)
        self.assertEqual({n for n, _, _ in lines}, {"symlinks", "harness"})
        # The one run stands for all four: they judge with the same lines.
        for n in ("ck", "record", "compare", "judge", "nodot"):
            self.assertEqual(len({shtools.bash_function(text(g, "inner.sh"), n) for g in ONLINE}), 1, n)

    # --- check.sh of qubes43 and sculpt2610 -------------------------------------------------------

    def test_offline_restores(self):
        # Of the restores, the third (restic->rustic) and the one over rustic's own changed tree, by
        # after.json's Nth call: qubes43 restores over each tool's at once, sculpt2610 at the end.
        third, last, over = {"qubes43": 5, "sculpt2610": 3}, {"qubes43": 6, "sculpt2610": 4}, {"qubes43": 4, "sculpt2610": 6}
        for cmd, runs in (
                # The third wrote nothing and exits 0: its recorder dies, with the last tree's record there.
                ("record", [(g, {"notree": "restic2rustic", "faults": [f"record after.json {over[g]} dies"]}) for g in OFFLINE]),
                ("compare", [(g, {"faults": [f"compare after.json {third[g]} dies", f"compare after.json {over[g]} dies",
                                             f"record after.json {last[g]} lost"]}) for g in OFFLINE])):
            for g, lines, summary, verdict in self.each(*runs):
                with self.subTest(g, cmd=cmd):
                    self.assertEqual((self.status(lines, "metadata round trip"), self.status(lines, "restore over an existing changed tree"), verdict),
                                     (["PASS", "PASS", "FAIL", "PASS" if cmd == "record" else "FAIL"], ["PASS", "PASS", "PASS", "FAIL"], "FAIL"), summary)
                    self.said(lines, f"restic->rustic: no comparison: fsmeta.py {cmd} ended with 1")
                    self.said(lines, f"rustic: no comparison: fsmeta.py {cmd} ended with 1")
                    if cmd == "compare":
                        self.said(lines, "rustic->restic: missing                 1  e.g. 'sub/lost'")

    def test_offline_no_record_of_the_source(self):
        for g, lines, summary, verdict in self.each(*((g, {"faults": ["record before.json 1 killed"]}) for g in OFFLINE)):
            with self.subTest(g):
                self.assertEqual((self.status(lines, "metadata round trip"), verdict), (["FAIL"] * 4, "FAIL"), summary)


class JudgePy(unittest.TestCase):
    ATIMES = "backup leaves the source's metadata (atimes) alone"
    # judge.py's arguments: the file system's log dir and the one it is in.
    ARGV = dict({g: lambda l, top: [l, "btrfs", top] for g in ("aeon", "microos", "tumbleweed", "leap16")},
                **{g: lambda l, top: [top, "btrfs"] for g in ("fedora44", "fedora44-uefi", "kinoite44")},
                **{g: lambda l, top: [l] for g in ("rocky10", "rocky10-lvm")})

    def judge(self, guest, files):
        """GUEST's judge.py, beside fsmeta.py as in the guest, on a log dir that holds FILES and no
        more than it needs to run through: what it says of the needs, {need: (status, detail)}."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / "top/btrfs").mkdir(parents=True)
            for p in [*(ST1 / guest).glob("*.py"), TESTVM / "compare/fsmeta.py"]:
                shutil.copy(p, d)
            for n, body in dict({"env.txt": "Enforcing\n-\n-\n-\n-\n"}, **files).items():
                (d / "top/btrfs" / n).write_text(body)
            r = subprocess.run([sys.executable, "-B", str(d / "judge.py"), *self.ARGV[guest](str(d / "top/btrfs"), str(d / "top"))],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
        self.assertEqual((r.returncode, r.stderr), (0, ""), guest)
        return {re.sub(r"^\[btrfs\] ", "", need): (st, detail) for st, need, detail in RS.parse_lines(r.stdout)}

    def test_no_comparison_of_the_source_after_its_backups(self):
        for g in self.ARGV:
            for body, want in ((None, ("FAIL", '"no comparison (src-after.cmp.json)"')),
                               ('{"differences": {', ("FAIL", '"no comparison (src-after.cmp.json)"')),     # cut short
                               ('{"differences": {"atime": ["up1"]}}', ("FAIL", '{"atime": ["up1"]}')),
                               ('{"differences": {}}', ("PASS", "identical before and after both backups"))):
                with self.subTest(g, body=body):
                    self.assertEqual(self.judge(g, {"src-after.cmp.json": body} if body else {})[self.ATIMES], want)

    def test_btrfs_options_need_every_direction_s_listing(self):
        full = "nocow ---C--- -\ncompress-zstd -------- zstd\n"
        good = {f"{d}.btrfs": full for d in ("src", "rr", "uu", "ru", "ur")}
        for g in ("aeon", "microos", "tumbleweed", "leap16"):
            for files, want in ((good, "PASS"), (dict(good, **{"uu.btrfs": "", "ru.btrfs": full.splitlines()[0] + "\n"}), "FAIL")):
                with self.subTest(g, want=want):
                    (st, detail), = [v for k, v in self.judge(g, files).items() if k.startswith("btrfs per-file options")]
                    self.assertEqual(st, want, detail)
                    if want == "FAIL":
                        self.assertTrue(detail.endswith(": rustic->rustic: no full listing; restic->rustic: no full listing"), detail)


if __name__ == "__main__":
    unittest.main()
