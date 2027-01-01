"""SticTest1's checks judge only what the step they judge wrote (script audit issue 15, 2026-12-23):
a recorder or a comparison that dies, an earlier restore's record still there or none at all, is a
FAIL that names it, never a PASS (nor a LIMIT, which is filed as one).

mint22, mx25, pop24 and zorin18: inner.sh's own run_fs with its judge().  qubes43 and sculpt2610:
check.sh's own restores and comparisons.  Backups, restores and file systems are stand-ins, and so
is fsmeta.py's record (it needs Linux and the fixture's metadata): it writes a made-up record, or
dies where the test says and where its tree isn't there, as the real one does.  Its compare is the
real one.  What a check says then goes through its own check.sh's summary and rows_stic's judge:
the verdict its Test2 cell gets.

GentooCompression: gentoo-btrfs's LIMIT for how one file's data is stored, which hides nothing else.
JudgePy: the judge.py's that read what inner.sh's comparison of the source after its backups left.
CrashedJudge: the guests whose inner.sh ends with judge.py, which may crash or say nothing: a FAIL, not
fewer needs.
OwnDumps: void-musl, aerynos, haiku6 and openbsd8, which compare listings of their own.
FaultLists: artix-dinit and artix-s6, whose guest keeps a list of its faults that check.sh fetches:
one that didn't come back whole says nothing of the needs it doesn't name.  ArchLog: arch, whose
check.sh reads the faults from the guest's log.
FatRecords: chimera-uefi's restores onto vfat, with the FAT attributes in a record of their own.
Killed: chimera, chimera-zfs, cachyos, omarchy, nixos2605 and guix15 when the program that compares is
killed without a word (exit 137): not "no difference".
RootPoolNames: ubuntu24 and ubuntu26-zfs, whose root pool may refuse the name that isn't UTF-8.
Sockets: the guests that look for a socket node in the snapshots' listings with a grep of their own,
which none could find (found by the script audit, 2026-12-23): the listings quote a node's type.
Roundtrip: the illumos and FreeBSD guests, whose check.sh gives each section that roundtrip.sh says
failed to a need: one that no need looked for was lost, and the check passed."""

import json
import os
import re
import shutil
import socket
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
           "atime": dict(SOURCE, link=entry("symlink", target="zeros", atime=2)),
           "over": dict(RESTORED, **{"hidden-dir/new": file("cc")}),
           "over-immutable": dict(RESTORED, **{"immutable-dir/new": file("cc")}),
           "over-lost": dict({k: v for k, v in RESTORED.items() if k != "sub/lost"}, **{"immutable-dir/new": file("cc")})}

# python3 as the scripts call it.  FAULTS, one a line: "record OUT N FAULT" or "compare AFTER N FAULT"
# (the Nth call for that file, * for each): dies (a traceback, exit 1), killed, or one of RECORDS.
PYTHON3 = "declare -A RECORDS=(" + " ".join(f"[{k}]='{json.dumps(v)}'" for k, v in RECORDS.items()) + ")\n" + r'''
python3() {
    local cmd=${2:-} of=${4:-} n c f k w what=""
    [[ $1 != "$ST/fatattr.py" ]] || { fatattr "$2" "$3"; return; }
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
fixture() { mkdir -p "$1/anc1/anc2/data"; printf '%s\n' xattr-user xattr-trusted acl-access cap-made projid socket >"$1/.made"; }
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
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            (d / "w/repos").mkdir(parents=True)
            env = dict(os.environ, ST=str(d / "st"), W=str(d / "w"), PY=sys.executable, FSMETA=str(TESTVM / "compare/fsmeta.py"),
                       FAULTS="\n".join(faults), FILTER=filter, HELD=held, NOTREE=notree)
            r = subprocess.run([BASH, "-c", "set -uo pipefail\n" + PYTHON3 + script + 'echo "inner: done"\n'], env=env, cwd=d,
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
    # ... and those of the others that load fsmeta.py.
    LOADS = dict(ARGV, **{g: lambda l, top: [l] for g in (
        "anduinos2", "biglinux", "garuda", "gentoo", "gentoo-btrfs", "gentoo-systemd", "pikaos4", "pikaos4-luks", "proxmox9", "proxmox9-mirror",
        "truenas25", "uc24", "vanilla3", "void-zbm")})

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

    def test_judges_without_load_module(self):
        """Python 3.15 (Kinoite 45's) has no loader.load_module(): each judge.py loads fsmeta.py without it, and
        runs to its end on an empty log dir (kinoite45 runs kinoite44's, fedora44-arm64 fedora44-uefi's)."""
        gone = ("import importlib.machinery, runpy, sys\n"
                "for c in importlib.machinery.SourceFileLoader.__mro__:\n"
                "    if 'load_module' in vars(c): del c.load_module\n"
                "assert not hasattr(importlib.machinery.SourceFileLoader, 'load_module')\n"
                "sys.argv = sys.argv[1:]\n"
                "runpy.run_path(sys.argv[0], run_name='__main__')\n")
        for g, argv in self.LOADS.items():
            with self.subTest(g), tempfile.TemporaryDirectory() as d:
                for p in (ST1 / g / "judge.py", TESTVM / "compare/fsmeta.py"):
                    shutil.copy(p, d)
                os.makedirs(os.path.join(d, "top/btrfs"))
                r = subprocess.run([sys.executable, "-B", "-c", gone, os.path.join(d, "judge.py"), *argv(os.path.join(d, "top/btrfs"), os.path.join(d, "top"))],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                self.assertIn("FAIL", [st for st, _, _ in RS.parse_lines(r.stdout)])     # (it prints its needs last)

    def test_nothing_calls_load_module(self):
        for p in sorted(ST1.glob("*/*.py")) + sorted(ST1.glob("*/*.sh")):
            self.assertNotIn(".load_module(", p.read_text(encoding="utf-8"), p)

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


@unittest.skipUnless(BASH, "no bash 4.4 here")
class CrashedJudge(unittest.TestCase):
    """The check.sh and the end of the inner.sh of each guest whose needs a judge.py in the guest judges, where
    that judge crashed or said nothing (p4t1 on kinoite45, 2026-12-28: three crashed judges, and a PASS).  The
    guest is a stand-in: its programs run here, on a made-up judge.py that does what the test says for each file
    system it is called for ("": a guest with one judge for all)."""
    JUDGE = """import json, os, sys
fs, here = (sys.argv[2:] or [""])[0], os.path.dirname(os.path.abspath(__file__))
for d in sys.argv[1:2] + sys.argv[3:]: os.listdir(d)
does, of = json.load(open(os.path.join(here, "does.json"))).get(fs, "ok"), f"[{fs}] " if fs else ""
if does == "raise": raise AttributeError("no load_module")
if does != "silent":
    print(f"PASS {of}hard links: same")
    print(f"{'FAIL' if does == 'fails' else 'LIMIT'} {of}birth times: gone")
sys.exit(3 if does == "stops" else 0)
"""
    LIB = """vm_boot() { :; }
vm_halt() { :; }
vm_put() { :; }
vm_ssh() {
    case $1 in
    "mkdir -p "* | "tar -C "*) ;;
    "bash "*/inner.sh*) [[ -z ${INNER_SAID:-} ]] || echo "$INNER_SAID"; [[ -z ${INNER_RC:-} ]] || return "$INNER_RC"; bash "$IN_GUEST/end.sh" ;;
    *) bash -c "$1" ;;
    esac
}
"""
    # This machine's own programs that a check mustn't run here (aeon packs its python3 for the guest).
    TOOLS = {"qemu-img": ":", "ldd": ":", "sleep": ":", "timeout": 'shift; exec "$@"', "uname": "echo aarch64",
             "tar": f'case $2 in /usr/lib | */ship | */ship/*) exit 0 ;; esac; exec {shutil.which("tar")} "$@"'}
    # Each guest's file systems, in its judges' order, and whose inner.sh and judge.py it runs if not its own.
    GUESTS = dict(dict.fromkeys(("anduinos2", "biglinux", "garuda", "gentoo", "gentoo-btrfs", "gentoo-systemd", "pikaos4", "pikaos4-luks", "proxmox9",
                                 "proxmox9-mirror", "rocky10", "rocky10-lvm", "truenas25", "uc24", "vanilla3", "void-zbm"), ("",)),
                  **dict.fromkeys(("aeon", "leap16", "microos"), ("btrfs", "vfat")), **dict.fromkeys(("fedora44", "tumbleweed"), ("btrfs", "ext4")),
                  **dict.fromkeys(("fedora44-uefi", "fedora44-arm64"), ("btrfs", "xfs", "vfat")),
                  **dict.fromkeys(("kinoite44", "kinoite45"), ("btrfs", "ext4", "vfat")))
    OWNER = {"kinoite45": "kinoite44", "fedora44-arm64": "fedora44-uefi"}
    # Those whose check.sh judges the passes that a timed-out inner.sh finished.
    LATE = ("fedora44-uefi", "fedora44-arm64", "kinoite44", "kinoite45")

    def end(self, guest):
        """GUEST's inner.sh from its judges on, with what it set for them.  No more than that may run here: the rest
        makes file systems and changes the guest it's in."""
        inner = text(guest, "inner.sh")
        at = re.search(r"^(?:judged\(\) \{|[^#\n]*python3 \$B/judge\.py )", inner, re.M).start()
        end = "".join(re.findall(r"^(?:FSS=|trap ).*\n", inner[:at], re.M)) + inner[at:]
        self.assertLess(end.count("\n"), 15, guest)
        self.assertNotRegex(end, r"/dev/|/usr/|\b(?:mkfs|mount|umount|install|rm|dd|ln|chmod)\b", guest)
        return end

    def check(self, guest, does, need_filter="", inner_rc="", said="", done=()):
        """([(status, need, detail)], exit status, rows_stic's verdict) of GUEST's check.sh.  INNER_RC: how inner.sh
        ended before its judges, having SAID something or not, with the file systems DONE."""
        with tempfile.TemporaryDirectory() as d:
            root, owner = Path(d), self.OWNER.get(guest, guest)
            here, bk, tools = root / "testvm/stictest1" / guest, root / "guest", root / "tools"
            for p in (here, here.parent / owner, root / "testvm/compare", bk / "logs", tools, root / "bin"):
                p.mkdir(parents=True, exist_ok=True)
            for fs in self.GUESTS[guest]:
                (bk / "logs" / fs).mkdir(exist_ok=True)
                (bk / "logs" / fs / "status").write_text("done 0\n" if fs in done else "")
            (bk / "judge.py").write_text(self.JUDGE)
            (bk / "does.json").write_text(json.dumps(does))
            (root / "testvm/vm-lib.sh").write_text(self.LIB)
            (root / "testvm/compare/verdict.py").write_text("import json\nprint(json.dumps({'verdict': 'PASS'}))\n")
            for n, body in self.TOOLS.items():
                (tools / n).write_text(f"#!/bin/sh\n{body}\n")
                (tools / n).chmod(0o755)

            def moved(t):      # (and nothing here may signal this machine's own programs)
                for old, new in (("/root/bk", bk), ("/var/lib/bko-stic", bk), ("/mnt/bkw/logs", bk / "logs"), ("/mnt/bko-ram", root / "ram"), ("pkill", "true")):
                    t = t.replace(old, str(new))
                return t
            (bk / "end.sh").write_text(f"set -u\nB={bk} L={bk}/logs L0={bk}/logs LB={bk}/logs\n" + moved(self.end(owner)))
            (here / "check.sh").write_text(moved(text(guest, "check.sh")))
            env = {k: v for k, v in os.environ.items() if k not in ("STC_LOGS", "STC_SCRATCH_DIR", "FSS", "VM_PID")}
            env.update(HOME=d, BKO_TESTVM=str(root / "testvm"), BKST_INNER="1", IN_GUEST=str(bk), INNER_RC=inner_rc, INNER_SAID=said,
                       PATH=f"{tools}:{os.path.dirname(BASH)}:{os.environ['PATH']}")
            r = subprocess.run([BASH, str(here / "check.sh"), str(root / "bin"), "1", "t", need_filter], env=env, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=120)
            logs, = (root / "backotter-work/stictest1" / guest / "logs").glob("t-*")
            if inner_rc or not does:
                self.assertIn(f"inner exit {inner_rc or 0}\n", (logs / "check.out").read_text(), r.stderr)
            if not inner_rc:      # (what follows the judges still runs, whatever they did)
                self.assertTrue((logs / self.GUESTS[guest][0] / "status").exists(), (logs / "tar.err").read_text())
        lines = RS.parse_lines(r.stdout)
        return lines, r.returncode, RS.judge(lines, r.returncode)[0]

    def each(self, cases):
        """CASES(guest, file systems) of every guest, [(check's arguments, what the test wants)], side by side:
        [(guest, file systems, arguments, wanted, *what check() gave)]."""
        runs = [(g, fss, how, want) for g, fss in self.GUESTS.items() for how, want in cases(g, fss)]
        with ThreadPoolExecutor(os.cpu_count() or 4) as ex:
            return [r + got for r, got in zip(runs, ex.map(lambda r: self.check(r[0], **r[2]), runs))]

    def harness(self, lines):
        """The file systems that a "FAIL harness" line says weren't judged, in order ("": the one judge)."""
        return [m[1] or "" for st, need, detail in lines if (st, need) == ("FAIL", "harness")
                for m in [re.match(r"(?:\[(\w+)\] )?(?:judge\.py |no result from )", detail)] if m]

    def need(self, fs, name):
        return f"[{fs}] {name}" if fs else name

    def nonroot(self, fss):
        return "PASS", self.need(fss[0], "non-root backup and restore (uid 4321)")

    def test_judges_that_ran_keep_their_meaning(self):
        def cases(g, fss):
            for last, code, said in (("LIMIT", 0, "PASS"), ("FAIL", 1, "FAIL")):
                needs = [(st, self.need(fs, n)) for fs in fss for st, n in (("PASS", "hard links"), (last if fs == fss[-1] else "LIMIT", "birth times"))]
                yield {"does": {fss[-1]: "fails"} if code else {}}, (needs + [self.nonroot(fss)], code, said)
        for g, fss, how, want, lines, code, said in self.each(cases):
            with self.subTest(g, **how):
                self.assertEqual(([x[:2] for x in lines], code, said), want)

    def test_a_crashed_or_silent_judge_fails(self):
        def cases(g, fss):
            more = [{fss[1]: "raise"}, {fss[-1]: "silent"}] if len(fss) > 1 else []
            for does in [dict.fromkeys(fss, "raise"), {fss[0]: "silent"}, {fss[0]: "stops"}] + more:
                yield {"does": does}, list(does)
        for g, fss, how, want, lines, code, said in self.each(cases):
            with self.subTest(g, **how):
                self.assertEqual((self.harness(lines), code, said), (want, 1, "HARNESS"), lines)
                self.assertEqual(lines[-1][:2], self.nonroot(fss))

    def test_a_need_filter(self):
        def cases(g, fss):
            hard, harness = [("PASS", self.need(fs, "hard links")) for fs in fss], ("FAIL", "harness")
            yield {"does": {}, "need_filter": f"{fss[-1]}.*hard"}, (hard[-1:], 0)
            yield {"does": {}, "need_filter": "no such need"}, ([harness], 1)      # ("no results")
            yield {"does": {fss[-1]: "raise"}, "need_filter": "hard links"}, (hard[:-1] + [harness], 1)
            yield {"does": {}, "inner_rc": "255", "need_filter": "uid 4321"}, ([harness] * len(fss) + [self.nonroot(fss)], 1)
        for g, fss, how, want, lines, code, _ in self.each(cases):
            with self.subTest(g, **how):
                self.assertEqual(([x[:2] for x in lines], code), want)

    def test_an_inner_sh_that_never_reached_its_judges(self):
        """Gone with the connection (255), stopped by itself (2), or out of time (124), in some guests after its first
        file system's pass, which is judged then."""
        def cases(g, fss):
            late = {"inner_rc": "124", "done": fss[:1]}
            yield {"does": {}, "inner_rc": "255"}, (list(fss), False)
            yield {"does": {}, "inner_rc": "2", "said": "FAIL harness: no work disk"}, (list(fss) if fss[0] else [], False)      # (one judge: that FAIL will do)
            yield {"does": {}, **late}, (list(fss[1:]), True) if g in self.LATE else (list(fss), False)
            if g in self.LATE:
                yield {"does": {fss[0]: "raise"}, **late}, (list(fss), False)
        for g, fss, how, (want, judged), lines, code, said in self.each(cases):
            with self.subTest(g, **how):
                self.assertEqual((self.harness(lines), code, said), (want, 1, "HARNESS"), lines)
                self.assertEqual(("PASS", self.need(fss[0], "hard links"), "same") in lines, judged)


@unittest.skipUnless(BASH, "no bash 4.4 here")
class OwnDumps(unittest.TestCase):
    DUMP = ".|directory|755|\n./own|directory|755|\n./own/plain|regular file|600|\n"
    LOST = DUMP.replace("./own/plain|regular file|600|\n", "")
    # restic's cat blob of the two directories above the backed-up path.
    RESTIC = """#!/bin/sh
case " $* " in
    *" snapshots "*) echo '[{"tree": "t"}]' ;;
    *" t ") echo '{"nodes": [{"name": "mnt", "subtree": "u"}]}' ;;
    *) echo '{"nodes": [{"name": "bkosrc2", "uid": 4321, "gid": 4322, "mtime": "2024-03-04T05:06:07.111111111Z"}]}' ;;
esac
"""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, str(self.d))

    def bash(self, script, **env):
        r = subprocess.run([BASH, "-c", script], cwd=self.d, env=dict(os.environ, C=str(self.d), **env),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
        return r.stdout, r.stderr

    def fails(self, out):
        return sorted({n for st, n, _ in RS.parse_lines(out) if st == "FAIL"})

    def test_void_and_aerynos_judge_the_dumps(self):
        # The guest's own counts say 0 throughout: they leave out a path that's gone.
        (self.d / "restic").write_text(self.RESTIC)
        (self.d / "restic").chmod(0o755)
        log = "".join(f"RESTORE {d} 0 0\nOVER {d} 0 0\n" for d in ("rr", "uu", "ru", "ur"))
        (self.d / "inner.log").write_text(log)
        names = ["src"] + [d + o for d in ("rr", "uu", "ru", "ur") for o in ("", "-over")]
        for g in ("void-musl", "aerynos"):
            over = {"void-musl": "Restore over an existing tree with immutable/append-only files (Linux, btrfs + ext4)",
                    "aerynos": "Restore over an existing tree with immutable/append-only files (changed immutable, appended append-only, on f2fs)"}[g]
            for what, dumps, want in (("good", {}, []), ("lost by a restore over it", {"rr-over": self.LOST}, [over]),
                                      ("no dump after it", {"ur-over": ""}, [over]), ("no dump at all", {n: "" for n in names}, ["harness"])):
                with self.subTest(g, what=what):
                    for n in names:
                        (self.d / (n + ".dump")).write_text(dumps.get(n, self.DUMP))
                    r = subprocess.run([sys.executable, "-B", str(ST1 / g / "judge.py"), str(self.d / "restic"), str(self.d)],
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
                    self.assertEqual((self.fails(r.stdout), r.returncode), (want, int(bool(want))), r.stdout + r.stderr)

    def test_void_and_aerynos_non_root(self):
        for g in ("void-musl", "aerynos"):
            t = text(g, "inner.sh")
            script = (shtools.bash_function(t, "R") + "a=0 b=0 c=0 e=0 W=w; : >nr-r.out; : >nr-u.out\n"
                      + re.search(r"^dump \$N/dst-r [^\n]*\n(.*?)^for d in rr ", t, re.M | re.S)[1])
            for what, dumps, first, want in (("good", {}, "", "PASS"), ("a lost file", {"nr-r": self.LOST}, "", "FAIL"),
                                             ("no dump of rustic's", {"nr-u": ""}, "", "FAIL"),
                                             ("no dump at all", dict.fromkeys(("nr-src", "nr-r", "nr-u"), ""), "", "FAIL"),
                                             ("a diff that dies", {}, "diff() { return 2; }\n", "FAIL")):
                with self.subTest(g, what=what):
                    for n in ("nr-src", "nr-r", "nr-u"):
                        (self.d / (n + ".dump")).write_text(dumps.get(n, self.DUMP))
                    out, err = self.bash(first + script)
                    self.assertEqual(re.findall(r"^RESULT Non-root [^|]*\|(\w+)\|", out, re.M), [want], out + err)

    def test_haiku_comparison_that_dies_leaves_a_line(self):
        t = text("haiku6", "guest.sh")
        self.assertEqual(re.findall(r"^python3 ck\.py (?:cmp|anc) .*", t, re.M), [])      # all go through it
        self.assertEqual(sorted(re.findall(r"^compare (\S+) ", t, re.M)),
                         sorted(f"cmp-{n}.txt" for n in ("ancestors", "nonroot", "restore1", "restore2", "restore3", "restore4", "source")))
        for dies, want in ((0, "contents\tx\n"), (1, "contents\tx\nharness\tcmp-source.txt: ck.py cmp ended with 1\n")):
            _, err = self.bash(shtools.bash_function(t, "compare") + f"OUT=. ; python3() {{ printf 'contents\\tx\\n'; return {dies}; }}\n"
                               'compare cmp-source.txt cmp a b source ""')
            self.assertEqual((self.d / "cmp-source.txt").read_text(), want, err)

    def test_haiku_verdicts(self):
        summary = re.findall(r"<<'EOF'\n(.*?)\nEOF\n", text("haiku6", "check.sh"), re.S)[-1]     # check.sh's last program
        good = {f"cmp-{n}.txt": "" for n in ("ancestors", "nonroot", "restore1", "restore2", "restore3", "restore4", "source")}
        good.update({"exits.txt": "".join(f"EXIT {k} 0\n" for k in ("backup", "restore1", "restore2", "restore3", "restore4", "nr-backup", "nr-restore", "check")),
                     "limits.json": "{}", "naming.txt": "checked\t9 nodes\n", "same-tree.txt": "same tree 1\n", "tree-diff.txt": "{}",
                     "sockets.txt": "made\nskipped\n", "warnings.txt": "", "mknod.txt": "mknod exit 0\n"})
        anc = "ancestor directories' metadata (mode, owner, mtime, attributes)"
        for what, change, want in (("good", {}, []), ("no comparison", {"cmp-ancestors.txt": None}, [anc]),
                                   ("one that died", {"cmp-ancestors.txt": "harness\tcmp-ancestors.txt: ck.py anc ended with 1\n"}, [anc]),
                                   ("no restore's", {"cmp-restore3.txt": None}, ["harness"])):
            with self.subTest(what):
                log = self.d / what.replace(" ", "-")
                log.mkdir()
                for n, body in dict(good, **change).items():
                    if body is not None:
                        (log / n).write_text(body)
                r = subprocess.run([sys.executable, "-S", "-c", summary, str(log), ""], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   universal_newlines=True, timeout=600)
                self.assertEqual((self.fails(r.stdout), r.returncode), (want, int(bool(want))), r.stdout + r.stderr)
                if change:
                    self.assertRegex(r.stdout, "no cmp-|ended with 1")

    def test_openbsd_node_comparisons(self):
        # guest.sh's three needs of the node listings, in a dir for its /tmp.  NONE: the listing that
        # can't be made (then the last one's difference file must not speak for it).
        t = text("openbsd8", "guest.sh")
        rt = (TESTVM / "compare/rt-common.sh").read_text(encoding="utf-8")
        script = (shtools.bash_function(t, "res") + shtools.bash_function(rt, "rt_node_diff") + "rt_awk=awk R=restic; : >/tmp/src.lst\n"
                  + 'rt_nodes() { [ "$2 $3" != "$NONE" ] || return 1; printf ".\\tuid=%s\\nconsole\\trdev=0\\n" "$([ "$2 $3" = "$ODD" ] && echo 1 || echo 0)"; }\n'
                  + t[t.index("ndiff() {"):t.index('need="Sockets skipped')])
        anc, same, rdev = ("Ancestor directories of a backup path stored with their real metadata, the same by both tools",
                           "Cross-tool snapshot identity for the fixture on FFS2", "Same repository format")    # (cut at its ": ")
        for none, odd, want in (("", "", []), ("", "/root/repo-rustic /mnt", [anc]), ("/root/repo-rustic /mnt", "", [anc, same]),
                                ("/root/repo-restic /dev", "", [rdev])):
            with self.subTest(none=none, odd=odd):
                out, err = self.bash(script.replace("/tmp/", str(self.d) + "/"), NONE=none, ODD=odd)
                self.assertEqual((self.fails(out), len(RS.parse_lines(out))), (want, 3), out + err)

    def test_openbsd_no_listing_of_the_source(self):
        t = text("openbsd8", "guest.sh")
        guard = re.search(r"^for f in lst grp sum blk; do .*\n", t, re.M)
        self.assertTrue(guard, "nothing looks at the source's listings")
        for f, body in (("lst", "x\n"), ("grp", ""), ("sum", "x\n")):
            (self.d / f"src.{f}").write_text(body)
        out, err = self.bash(shtools.bash_function(t, "res") + guard[0].replace("/tmp/", str(self.d) + "/"))
        self.assertEqual(out, "FAIL harness: no record of the source (src.grp)\nFAIL harness: no record of the source (src.blk)\n", err)


@unittest.skipUnless(BASH, "no bash 4.4 here")
class FaultLists(unittest.TestCase):
    """check.sh's own guest part and checklist, over inner.sh's own comparison and end.  The guest is
    a scratch directory, and its restore a dump that is as the source's or lacks a line."""
    SOURCE = "./own\tmode\t644\n./own\town\t54321:54329\n"
    INNER = r'''
umount() { :; }; losetup() { :; }; chattr() { :; }
run_fs() {
    printf '%s' "$SOURCE" >$W/src-$1.dump
    printf '%s' "$RESTORED" >$W/dst.dump
    case $LOSS in
        "disk full") : >$W/dst.dump; chmod a-w $B/* ;;         # / takes no more; /run is no part of it
        unwritable) chmod a-w $FAILS ;;
    esac
    cmpdump $W/src-$1.dump $W/dst.dump "$1 restic-rustic" | need_of >>$FAILS
}
'''
    CHECK = r'''
vm_boot() { :; }; vm_put() { :; }; vm_halt() { :; }
vm_ssh() {
    case $1 in
        "bash "*) "$BASH" ${1#bash } ;;
        *fails) case $LOSS in
            fetch) return 255 ;;
            "end cut off") $1 | sed '$d'; return 255 ;;
            "cut short") $1 | head -c 5; return 255 ;;
            *) $1 ;;
        esac ;;
        *notes) $1 ;;
        *) return 1 ;;                                          # (the tools' copy; the dumps, for the log dir alone)
    esac 2>/dev/null
}
'''

    def run_check(self, guest, restored, loss=""):
        """(the needs that FAIL, rows_stic's verdict, the checklist)."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            for n in ("root/bko", "run", "var/tmp/bko", "logs"):
                (d / n).mkdir(parents=True)
            inner, check = (re.sub(r"(?<![\w$}/])/(?=(root/bko|run|var/tmp/bko)\b)", f"{d}/", text(guest, n)) for n in ("inner.sh", "check.sh"))
            (d / "root/bko/inner.sh").write_text(
                re.search(r"^B=/.*\n", inner, re.M)[0] + re.search(r"^W=.* FAILS=.*\n", inner, re.M)[0] + ": >$FAILS; : >$NOTES\n"
                + "".join(shtools.bash_function(inner, n) for n in ("note", "cmpdump", "need_of")) + self.INNER
                + re.search(r"^for fs in [^\n]*; do run_fs \$fs; done\n.*", inner, re.M | re.S)[0])
            script = ("set -uo pipefail; here=. BIN=. PORT=1 S=. WORK=. LOGS=$PWD/logs; STC_LOGS=$PWD\n"
                      "OUT=$LOGS/results.txt FAILS=$LOGS/fails NOTES=$LOGS/notes; : >$FAILS; : >$NOTES\n"
                      + self.CHECK + check[check.index('echo "== guest part'):])
            r = subprocess.run([BASH, "-c", script], cwd=d, env=dict(os.environ, SOURCE=self.SOURCE, RESTORED=restored, LOSS=loss),
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
            self.assertIn("== inner done", (d / "logs/inner.log").read_text(), r.stderr)
            lines = RS.parse_lines((d / "logs/results.txt").read_text())
        fails = sorted(n for st, n, _ in lines if st == "FAIL")
        return fails, RS.judge(lines, int(bool(fails)), limits_classed=LIMITS[guest])[0], lines

    def test_a_list_that_did_not_come_back_whole(self):
        lost = self.SOURCE.splitlines(True)[0]          # the owner is gone
        for g in ("artix-dinit", "artix-s6"):
            for restored, loss, want in ((self.SOURCE, "", ([], "PASS")),
                                         (lost, "", (["ownership"], "FAIL")),
                                         (lost, "fetch", (["harness"], "HARNESS")),
                                         (lost, "cut short", (["harness"], "HARNESS")),
                                         (self.SOURCE, "end cut off", (["harness"], "HARNESS")),
                                         (lost, "unwritable", (["harness"], "HARNESS")),
                                         # What the full disk cut short is a fault, and the list has it.
                                         (self.SOURCE, "disk full", (["modes-setid-sticky", "ownership"], "FAIL"))):
                with self.subTest(g, loss=loss, whole=restored == self.SOURCE):
                    fails, verdict, lines = self.run_check(g, restored, loss)
                    self.assertEqual((fails, verdict), want, lines)
                    self.assertGreater(len(lines), 25)


class GentooCompression(unittest.TestCase):
    """gentoo-btrfs's judge.py: a file compressed on its own (c, btrfs.compression) that comes back stored
    uncompressed is a LIMIT, classed in limits.json (the user, 2026-12-27), and nothing else is.  The
    listings are those of the runs of 2026-12-26 (cage and copland); the logs these rows don't read are
    left out, so only these rows, and the flags row, are looked at."""
    STORED = "files compressed one by one (c, btrfs.compression) are stored compressed again on a target mounted without compress="
    SOURCE = ("the source's compressed files are compressed, and its m and C files are stored uncompressed everywhere"
              " (FIEMAP encoded extents)")
    OPTIONS = ("btrfs per-file options (compression property zstd, zstd:5, lzo, zlib, dir inheritance; c, m, C nocow,"
               " dir inheritance)")
    CONTENTS, FLAGS, PROPERTY = ("contents, types, sizes, symlink targets, names", "inode flags (i, a, d, A, S, D; btrfs c, m, C)",
                                 "other xattrs (security.bko, btrfs.compression)")
    FILES = {"compress-zstd": "0x4 zstd", "compress-lzo": "0x4 lzo", "compress-zlib": "0x4 zlib", "compress-zstd-level": "0x4 zstd:5",
             "compress-dir": "0x4 zstd", "compress-dir/inherited": "0x4 zstd", "compress-flag": "0x4 zlib", "compress-immutable": "0x14 zlib",
             "nocompress": "0x400 -", "nocow": "0x800000 -", "nocow-dir": "0x800000 -", "nocow-dir/inherited": "0x800000 -"}
    TREE = "up1/up2/tree"

    def listing(self, compressed, **change):
        out = dict({f: f"{v} " + ("0/0" if f.endswith("-dir") else compressed if f.startswith("compress") else "0/1")
                    for f, v in self.FILES.items()}, **change)
        return "".join(f"{f} {v}\n" for f, v in out.items() if v)

    def record(self, **change):
        return {self.TREE: entry("dir"), f"{self.TREE}/compress-zstd": dict(file("aa", flags=4, xattrs={"btrfs.compression": "7a737464"}), **change)}

    def judge(self, source=None, restored=None, stored="0/1", opts="rw,noatime", ur=None):
        """{need: status} of the rows above, with the listings SOURCE and RESTORED (rr's; the other three
        directions' compressed files are STORED), targets mounted OPTS, and UR: rustic->restic's fsmeta record."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            for f in (ST1 / "gentoo-btrfs/judge.py", TESTVM / "compare/fsmeta.py"):
                shutil.copy(f, d)
            logs = d / "logs"
            logs.mkdir()
            (logs / "src.btrfs").write_text(self.listing("16/16") if source is None else source)
            (logs / "src.json").write_text(json.dumps(self.record()))
            for n in ("rr", "uu", "ru", "ur"):
                (logs / f"{n}.btrfs").write_text(restored if restored is not None and n == "rr" else self.listing(stored))
                (logs / f"{n}.json").write_text(json.dumps(ur if ur and n == "ur" else self.record()))
                (logs / f"mopts-{n}").write_text(f"/mnt/d{n} btrfs {opts},subvolid=256,subvol=/@\n/mnt/d{n}/efi vfat rw,relatime\n")
            r = subprocess.run([sys.executable, str(d / "judge.py"), str(logs)], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               universal_newlines=True, timeout=600)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = {n: st for st, n, _ in RS.parse_lines(r.stdout)}
        return {n: got[n] for n in (self.STORED, self.SOURCE, self.OPTIONS, self.CONTENTS, self.FLAGS, self.PROPERTY)}

    def check(self, want, **how):
        """The rows WANT names have its status; the others PASS, but for the stored row's LIMIT."""
        self.assertEqual(self.judge(**how), dict({self.STORED: "LIMIT", self.SOURCE: "PASS", self.OPTIONS: "PASS",
                                                  self.CONTENTS: "PASS", self.FLAGS: "PASS", self.PROPERTY: "PASS"}, **want))

    def test_classed(self):
        self.assertEqual([n for n in LIMITS["gentoo-btrfs"] if "compress" in n], [self.STORED])
        self.assertEqual([g for g, e in LIMITS.items() if self.STORED in e], ["gentoo-btrfs"])

    def test_stored_uncompressed(self):
        self.check({})

    def test_stored_compressed_everywhere(self):
        self.check({self.STORED: "PASS"}, stored="16/16")

    def test_what_the_limit_does_not_cover(self):
        for what, how in (("in part", {"restored": self.listing("0/1", **{"compress-lzo": "0x4 lzo 3/16"})}),
                          ("no record of one", {"restored": self.listing("0/1", **{"compress-lzo": ""})}),
                          ("a compress= mount", {"opts": "rw,noatime,compress=zstd:3"}),
                          ("a compress-force= mount", {"opts": "rw,compress-force=zstd"})):
            with self.subTest(what):
                got = self.judge(**how)
                self.assertEqual(got[self.STORED], "FAIL")
        self.check({self.SOURCE: "FAIL"}, source=self.listing("16/16", **{"compress-lzo": "0x4 lzo 0/1"}))
        for f in ("nocow", "nocompress"):
            self.check({self.SOURCE: "FAIL"}, restored=self.listing("0/1", **{f: self.FILES[f] + " 1/1"}))

    def test_wrong_flags_property_and_contents_still_fail(self):
        for f, v in (("compress-flag", "0x0 zlib 0/1"), ("compress-zstd", "0x4 - 0/1"), ("compress-zstd-level", "0x4 zstd 0/1"),
                     ("nocow", "0x0 - 0/1")):
            with self.subTest(f):
                self.check({self.OPTIONS: "FAIL"}, restored=self.listing("0/1", **{f: v}))
        for need, change in ((self.FLAGS, {"flags": 0}), (self.PROPERTY, {"xattrs": {}}), (self.CONTENTS, {"sha256": "bb"})):
            with self.subTest(need):
                self.check({need: "FAIL"}, ur=self.record(**change))


class ArchLog(unittest.TestCase):
    """check.sh's own verdicts on comparisons without a difference and a log that is whole or cut short."""
    COVERAGE = ("user-xattr", "capability", "acl", "immutable", "setuid/setgid/sticky", "hard-linked", "with holes", "fifo",
                "symlink", "dir", "atime != mtime", "file")
    LOG = ["fixture: socket made", *(f"EXIT {d} 0 MSG" for d in ("rr", "uu", "ru", "ur")), "ANCDIFF ", "ANCREAL restic=yes rustic=yes",
           "OVER ovr exits 0 0 0 MSG", "OVER ovu exits 0 0 0 MSG", "NONROOT exits backup 0 0 restore 0 0 MSG ",
           "BACKUPMSG ", "RESTOREMSG ", "SOCKBAD ", "== inner done"]

    def judge(self, log):
        """(rows_stic's verdict, the needs that FAIL)."""
        py = re.search(r"^python3 - \"\$LOGS\" .*<<'PY'\n(.*?)^PY\n", text("arch", "check.sh"), re.M | re.S)[1]
        with tempfile.TemporaryDirectory() as d:
            for n in ("rr", "uu", "ru", "ur", "ovr", "ovu", "nr-out-rr", "nr-out-uu"):
                Path(d, f"cmp-{n}.json").write_text(json.dumps({"paths": 9, "differences": {}, "coverage": dict.fromkeys(self.COVERAGE, 1)}))
            Path(d, "inner.log").write_text("\n".join(log) + "\n")
            r = subprocess.run([sys.executable, "-c", py, d, ".", "0"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
        lines = RS.parse_lines(r.stdout)
        return RS.judge(lines, r.returncode, limits_classed=LIMITS["arch"])[0], [n for st, n, _ in lines if st == "FAIL"]

    def test_a_log_cut_short(self):
        self.assertEqual(self.judge([*self.LOG, "inner exit 0"]), ("PASS", []))
        faults = [*self.LOG[:-4], "BACKUPMSG warning: x", "RESTOREMSG ", "SOCKBAD restic:1", self.LOG[-1], "inner exit 0"]
        self.assertEqual(self.judge(faults), ("FAIL", ["sockets skipped by both tools", "backups say nothing (no warnings or errors)"]))
        for end in (-4, -2, -1):        # after NONROOT, RESTOREMSG and SOCKBAD
            self.assertEqual(self.judge([*self.LOG[:end], "inner exit 255"]), ("HARNESS", ["check ran"]))


@unittest.skipUnless(BASH, "no bash 4.4 here")
class FatRecords(unittest.TestCase):
    """inner.sh's own loop over the four directions on vfat, with its fatcmp() and both comparisons."""
    STUBS = r'''
C=$ST R=restic U=rustic fs=vfat S=src-vfat EOPTS="" anc_src="" anc_fat=0x12; P=$MNT/$S/anc1/anc2/tree
mkimg() { mkdir -p "$MNT/$2$P"/{system,readonly,hidden}-dir; touch "$MNT/$2$P"/{readonly-attr,readonly-chmod,hidden,archive-cleared}; }
rmimg() { rm -rf "${MNT:?}/$1"; }; dirmeta() { :; }; fat() { :; }; restore() { :; }; sync() { :; }; mount() { :; }
fatattr() {  # ROOT OUT: FAT, one a line: "OUT FAULT"
    local json='{".": 18, "hidden": 34, "system-dir": 20}' f w what=""
    while read -r f w; do [[ $f != "${2##*/}" ]] || what=$w; done <<<"$FAT"
    [[ $2 != */ov-* ]] || json=${json%\}}', "hidden-dir/new": 32}'
    case $what in
        missing) return 137 ;;
        empty) : >"$2" ;;
        cut) printf '%s' "${json:0:20}" >"$2" ;;
        cleared) printf '%s' "${json/34/32}" >"$2" ;;
        *) printf '%s' "$json" >"$2" ;;
    esac
}
mkdir -p "$P"; python3 $C/fsmeta.py record $P $W/src-vfat.json
'''

    def run_loop(self, fat=(), faults=()):
        """{need: (status, detail)} of the four directions onto vfat."""
        t = text("chimera-uefi", "inner.sh")
        a = t.index("    [ $fs = vfat ] && python3 $C/fatattr.py $P $W/src-$fs.fattree.json\n    for d in RR UU RU UR; do\n")
        script = ("".join(shtools.bash_function(t, n) for n in ("pass", "fail", "oneline", "msgs", "fatcmp")) + self.STUBS
                  + t[a:t.index("    [ $fs = ext4 ] && chattr -R -i -a /mnt/$S", a)].replace("/mnt/", "$MNT/"))
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            (d / "w").mkdir()
            over = [f"record ov-vfat-{x}.json 1 over" for x in ("RR", "UU")]           # the file made since, which a restore leaves
            env = dict(os.environ, ST=str(d / "st"), W=str(d / "w"), MNT=str(d / "mnt"), PY=sys.executable,
                       FSMETA=str(TESTVM / "compare/fsmeta.py"), FAT="\n".join(fat), FAULTS="\n".join([*over, *faults]))
            r = subprocess.run([BASH, "-c", PYTHON3 + "set -u\n" + script], env=env, cwd=d,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
        got = {need: (st, detail) for st, need, detail in RS.parse_lines(r.stdout)}
        self.assertEqual(len(got), 14, r.stdout + r.stderr)
        return got

    def fails(self, got):
        return sorted(n for n, (st, _) in got.items() if st == "FAIL")

    def test_fat_attribute_records(self):
        self.assertEqual(self.fails(self.run_loop()), [])
        for what in ("cleared", "missing", "empty", "cut"):
            with self.subTest(what):
                got = self.run_loop([f"dst-vfat-UU.fattree.json {what}", f"ov-vfat-RR.fattree.json {what}"])
                needs = ["fat-attributes-UU", "restore-over-existing-vfat-RR"]
                self.assertEqual(self.fails(got), needs, got)
                for n in needs:
                    self.assertIn("1 differ, e.g. ['hidden 0x22->0x20']" if what == "cleared" else "no comparison", got[n][1])

    def test_a_comparison_of_a_restore_over_it_killed(self):
        got = self.run_loop(faults=["compare ov-vfat-UU.json 1 killed"])
        self.assertEqual(self.fails(got), ["restore-over-existing-vfat-UU"], got)


@unittest.skipUnless(BASH, "no bash 4.4 here")
class Killed(unittest.TestCase):
    """Each guest's own restores and comparisons, with stand-ins for the tools, the file systems and
    the recorders.  FAULTS, one a line: "FILE FAULT", for the restore whose record is FILE."""

    def bash(self, d, script, faults):
        r = subprocess.run([BASH, "-c", script], cwd=d, env=dict(os.environ, W=str(d / "w"), L=str(d / "l"), M=str(d / "m"), FAULTS="\n".join(faults)),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
        self.assertIn("section done", r.stdout, r.stderr[-2000:])
        return r.stdout

    def verdict(self, guest, lines):
        fails = sorted({n for st, n, _ in lines if st == "FAIL"})
        return RS.judge(lines, int(bool(fails)), limits_classed=LIMITS[guest])[0], fails

    # --- chimera and chimera-zfs: fsmeta.py -------------------------------------------------------

    def restores_over(self, guest, *faults):
        """(verdict, the needs that FAIL) of inner.sh's restores over the restored trees."""
        t = text(guest, "inner.sh")
        a = t.index("            restore $r $W/repo-$fs-$b /mnt/$D >$W/ov-$fs-$d.log 2>&1; rc=$?\n")
        b = re.compile(r"^            (?:# [^\n]*\n            )?else fail [^\n]*; fi\n", re.M).search(t, a).end()
        script = ("set -u\n" + PYTHON3 + "".join(shtools.bash_function(t, n) for n in ("pass", "fail", "oneline", "msgs"))
                  + "restore() { :; }; sync() { :; }; C=$ST fs=ext4 P= b=R r=tool ch=ok\n"
                  + 'mkdir -p "$W" "$M/D"; python3 $C/fsmeta.py record "$M/D" $W/src-ext4.json\nfor d in RR UU; do\n    D=D\n'
                  + t[a:b].replace("/mnt/", "$M/") + 'done\necho "section done"\n')
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            made = [f"record ov-ext4-{x}.json 1 over-immutable" for x in ("RR", "UU")]       # the file made since, which a restore leaves
            env = f"export ST='{d}/st' PY='{sys.executable}' FSMETA='{TESTVM}/compare/fsmeta.py'\n"
            lines = RS.parse_lines(self.bash(d, env + script, [*made, *faults]))
        self.assertEqual(len(lines), 2, lines)
        return self.verdict(guest, lines)

    def test_chimera(self):
        for g in ("chimera", "chimera-zfs"):
            for faults, want in (((), ("PASS", [])),
                                 (("record ov-ext4-RR.json 1 restored",), ("PASS", [])),          # not a difference at all
                                 (("record ov-ext4-UU.json 1 over-lost",), ("FAIL", ["restore-over-immutable-ext4-UU"])),
                                 (("compare ov-ext4-UU.json 1 killed",), ("FAIL", ["restore-over-immutable-ext4-UU"]))):
                with self.subTest(g, faults=faults):
                    self.assertEqual(self.restores_over(g, *faults), want)

    # --- cachyos and omarchy: cmp.pl ---------------------------------------------------------------

    PERL = r"""
perl() {  # /root/dump.pl TREE, or /root/cmp.pl A B with the script's own cmp.pl
    local f w what=""
    if [[ $1 == */dump.pl ]]; then printf '%s' "$SOURCE"; return; fi
    while read -r f w; do [[ $f != "${3##*/}" ]] || what=$w; done <<<"$FAULTS"
    case $what in
        killed) return 137 ;;
        lost) sed '$d' "$3" >"$3.lost"; command perl "$W/cmp.pl" "$2" "$3.lost" ;;
        *) command perl "$W/cmp.pl" "$2" "$3" ;;
    esac
}
mkvol() { mkdir -p "$M/$1-$2$M/$1-src/fx"/{flag-immutable-dir,flag-append-dir}; }; restore_() { :; }; rt_is_rustic() { :; }
stat() { echo "750 1234 5678 0"; }; chattr() { :; }; setfattr() { :; }; wc() { command wc "$@" | tr -d ' '; }     # (BSD's pads)
RESTIC=restic-bko RUSTIC=rustic-bko fs=ext4 SRC=$M/ext4-src; for x in rr uu ru ur over-rr over-uu; do : >$L/ext4-restore-$x.log; done
printf '%s' "$SOURCE" >$L/ext4-src.dump
"""
    # dump.pl's columns: the backed-up directory, and a path that one need (ownership_modes) goes by.
    DUMP = "".join("\t".join([p, *v, *["-"] * (17 - len(v))]) + "\n" for p, v in ((".", ["d", "755"]), ("mode-setuid", ["l", "4755"])))

    def own_dumps(self, guest, *faults):
        """(verdict, the needs that FAIL) of the four directions and the restores over two of them."""
        check = text(guest, "check.sh")
        a = check.index("    # Four directions into fresh file systems.\n")
        script = ("set -u\n" + 'mkdir -p "$W" "$L" "$M"\n' + f"SOURCE='{self.DUMP}'\n" + self.PERL + shtools.bash_function(check, "r")
                  + check[check.index("need_of() {"):check.index("\nrestore_() {")] + "\n" + shtools.bash_function(check, "sparse_check")
                  + check[a:check.index("    # Birth times", a)] + 'r "done PASS inner.sh"\necho "section done"\n')
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            (d / "w").mkdir()
            (d / "w/cmp.pl").write_text(re.search(r"<<'BKO_EOF_cmp'\n(.*?)^BKO_EOF_cmp$", check, re.M | re.S)[1])
            (d / "logs").mkdir()
            (d / "logs/inner.log").write_text(self.bash(d, script, faults))
            summary = re.findall(r"<<'PY'\n(.*?)\nPY\n", check, re.S)[-1]
            s = subprocess.run([sys.executable, "-S", "-c", summary, str(d / "logs"), "."], stdout=subprocess.PIPE, universal_newlines=True, timeout=600)
        verdict, fails = self.verdict(guest, RS.parse_lines(s.stdout))
        self.assertEqual(s.returncode, int(bool(fails)), s.stdout)
        return verdict, fails

    @unittest.skipUnless(shutil.which("perl"), "no perl here")
    def test_cachyos_and_omarchy(self):
        for g in ("cachyos", "omarchy"):
            for faults, want in (((), ("PASS", [])),
                                 (("ext4-ru.dump lost",), ("FAIL", ["ownership_modes"])),
                                 (("ext4-over-rr.dump lost",), ("FAIL", ["restore_over_immutable"])),
                                 (("ext4-ru.dump killed",), ("HARNESS", ["harness"])),
                                 (("ext4-over-uu.dump killed",), ("HARNESS", ["harness"]))):
                with self.subTest(g, faults=faults):
                    self.assertEqual(self.own_dumps(g, *faults), want)

    # --- nixos2605 and guix15: diff ----------------------------------------------------------------

    MANIFESTS = r"""
command -v gawk >/dev/null || gawk() { awk "$@"; }
diff() {
    local f w what=""
    while read -r f w; do [[ $f != "${2##*/}" ]] || what=$w; done <<<"$FAULTS"
    case $what in
        killed) return 137 ;;
        "cut short") printf '1c1'; return 137 ;;
        lost) command diff "$1" <(sed '$d' "$2") ;;
        *) command diff "$1" "$2" ;;
    esac
}
manifest() { printf '%s\n' 'anc/data/f|mode|644' 'anc/data/gnu/store/x|mode|444' 'anc/data/f|times|1'; }
storeman() { printf '%s\n' 'gnu/store|count|2' 'gnu/store|group|a b'; }
mkbch() { mkdir -p "$M/$1$M/src/anc/data"; }; mkscratch() { mkdir -p "$3"; }; restore() { :; }; sync() { :; }; stat() { echo same; }
RS=restic RU=rustic FS=ext4 PROJID=0 D=$M/src/anc/data T=$M/src/anc/data/tree DIRS="restic-restic rustic-rustic restic-rustic rustic-restic"
STORES=gnu/store NEEDS="content:contents
owner:owners"
mkdir -p "$D"; manifest >$L/src.man; storeman >$L/src.store
"""

    def manifests(self, guest, *faults):
        """(verdict, the needs that FAIL) of the source after its backups, the four directions, the
        restores over two of them and, on Guix, the stores."""
        t = text(guest, "inner.sh")
        fns = [n for n in ("res", "need_of", "mdiff", "instore", "notstore") if f"\n{n}() {{" in t]
        a = t.index(": >$L/all.diff\n")
        script = ("set -u\n" + 'mkdir -p "$W" "$L" "$M"\n' + self.MANIFESTS
                  + "".join(re.search(rf"^{n}\(\) {{.*?; }}\n", t, re.M | re.S)[0] for n in fns)     # (to the first line that ends in "; }")
                  + t[t.index("manifest $M/src >$L/src-after.man\n"):t.index("# --- same repository format")]
                  + t[a:t.index("# --- sockets ---", a)] + 'echo "section done"\n')
        with tempfile.TemporaryDirectory() as d:
            lines = RS.parse_lines(self.bash(Path(os.path.realpath(d)), script, faults))
        return self.verdict(guest, lines)

    def test_nixos_and_guix(self):
        source = "Backups leave the source alone"
        over = "Restore over existing immutable/append-only files (rustic)"
        store = "Store mtime 1, 0444/0555 modes, 0555 directories, contents (store-like tree and the real /gnu/store copy)"
        for g in ("nixos2605", "guix15"):
            for faults, want in (((), ("PASS", [])),
                                 (("restic-rustic.man lost",), ("FAIL", ["contents"])),
                                 (("restic-rustic.man killed",), ("FAIL", ["contents"])),
                                 (("restic-rustic.man cut short",), ("FAIL", ["contents"])),
                                 (("rustic-rustic.over.man killed",), ("FAIL", [over])),
                                 (("src-after.man killed",), ("FAIL", [source]))):
                with self.subTest(g, faults=faults):
                    self.assertEqual(self.manifests(g, *faults), want)
        # The stores' own facts: restic-bko's directions may lose hard links (a classed LIMIT), but not go unread.
        for faults, want in ((("restic-rustic.store lost",), ("PASS", [])), (("restic-rustic.store killed",), ("FAIL", [store]))):
            with self.subTest(faults=faults):
                self.assertEqual(self.manifests("guix15", *faults), want)


class RootPoolNames(unittest.TestCase):
    BOTH, REST = "real-examples non-UTF-8 names, empty and deep dirs", "real-examples empty and deep dirs"
    LIMIT = "real-examples non-UTF-8 names on the root pool"

    def judge(self, guest, refused, missing=()):
        """{need: status} and rows_stic's verdict of check.sh's own program on real.sh's log and
        comparisons, which name the paths MISSING."""
        check = text(guest, "check.sh")
        py = re.search(r'^python3 - "\$LOGS/real\.log" [^\n]*<<\'EOF\'\n(.*?)^EOF\n', check, re.M | re.S)[1]
        dirs = ("restic-restic", "rustic-rustic", "restic-rustic", "rustic-restic")
        log = [f"NEED-RESULT {k} 0" for k in ("backup-restic", "backup-rustic", "backup-restic-socketmsgs", "backup-rustic-socketmsgs", "nodes",
                                              *(f"{p}-{d}" for d in dirs for p in ("restore", "over", "socket-restored")))]
        if refused:         # as real.sh says it
            log.append(re.search(r'\|\| echo "(NEED-RESULT nonutf8 [^"]*)"', text("ubuntu24", "real.sh"))[1])
        with tempfile.TemporaryDirectory() as d:
            for n in ("src-after", *dirs, *(f"over-{x}" for x in dirs)):
                paths = {"missing": {"examples": list(missing)}} if missing and n != "src-after" else {}
                Path(d, f"diff-{n}.json").write_text(json.dumps({"differences": paths}))
            Path(d, "real.log").write_text("\n".join(log) + "\n")
            r = subprocess.run([sys.executable, "-S", "-c", py, str(Path(d, "real.log")), d, ""], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               universal_newlines=True, timeout=600)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        lines = RS.parse_lines(r.stdout)
        fails = any(st == "FAIL" for st, _, _ in lines)
        return {n: st for st, n, _ in lines}, RS.judge(lines, int(fails), limits_classed=LIMITS[guest])[0]

    def test_a_name_the_pool_refuses(self):
        for g in ("debian13-zfs", "ubuntu24", "ubuntu26-zfs"):
            with self.subTest(g):
                got, verdict = self.judge(g, refused=True)
                self.assertEqual((got.get(self.LIMIT), got.get(self.REST), self.BOTH in got, verdict), ("LIMIT", "PASS", False, "PASS"), got)
                got, _ = self.judge(g, refused=True, missing=["anc1/deep/a"])
                self.assertEqual(got.get(self.REST), "FAIL", got)

    def test_a_name_the_pool_took(self):
        for g in ("debian13-zfs", "ubuntu24", "ubuntu26-zfs"):
            with self.subTest(g):
                got, verdict = self.judge(g, refused=False)
                self.assertEqual((got.get(self.BOTH), self.LIMIT in got, self.REST in got, verdict), ("PASS", False, False, "PASS"), got)
                got, verdict = self.judge(g, refused=False, missing=["tree/bad-\udcff\udcfe-name"])
                self.assertEqual((got.get(self.BOTH), verdict), ("FAIL", "FAIL"), got)


@unittest.skipUnless(BASH, "no bash 4.4 here")
class Sockets(unittest.TestCase):
    """Each script's own listing and judging of the snapshots' sockets, on what rt_nodes prints."""
    # rt-common.sh's rt_nodes reads a snapshot of /src: a fifo, and a socket where SOCKET says so.
    RESTIC = r"""#!/bin/sh
case " $* " in
    *" snapshots "*) echo '[{"time":"x","tree":"aa"}]' ;;
    *" cat blob aa "*) echo '{"nodes":[{"name":"src","type":"dir","mode":2147484141,"uid":0,"gid":0,"subtree":"bb"}]}' ;;
    *" cat blob bb "*) echo '{"nodes":[{"name":"fifo","type":"fifo","mode":33554852,"uid":0,"gid":0}'"$SOCKET"']}' ;;
    *) exit 1 ;;
esac
"""
    SOCKET = ',{"name":"socket","type":"socket","mode":16777645,"uid":0,"gid":0}'
    # The fixture's listing from each tool's repository (any other path's has no socket); CUT's ends too early.
    STUBS = r'''
rt_nodes() { local t=${2##*[-/]}; local n=NODES_$t; [ "$3" = "$AT" ] || n=NODES_; printf '%s' "${!n}"; [ "$t" != "$CUT" ]; }
rt_awk=awk RS=restic R=restic RESTIC=restic W=$PWD/w M=$PWD/m L=$PWD/l
'''

    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as d:
            exe = Path(d, "restic")
            exe.write_text(cls.RESTIC)
            exe.chmod(0o755)
            cls.none, cls.socket = (subprocess.run(
                [BASH, "-c", '. "$0"; rt_nodes "$PWD/restic" "$PWD/repo" /src', str(TESTVM / "compare/rt-common.sh")], cwd=d,
                env=dict(os.environ, RT_TMP=d, SOCKET=x), stdout=subprocess.PIPE, universal_newlines=True, timeout=600, check=True).stdout
                for x in ("", cls.SOCKET))

    def script(self, guest):
        """(GUEST's lines from the listings to the need, the path of its fixture)."""
        if guest == "openbsd8":
            t = text(guest, "guest.sh")
            return (shtools.bash_function(t, "res") + shtools.bash_function(t, "ndiff") + "rt_node_diff() { :; }; D=/fixture\n"
                    + t[t.index("ndiff /usr/mdec"):t.index("# ---- four directions")].replace("/tmp/", "$L/"), "/fixture")
        t = text(guest, "inner.sh")
        if guest in ONLINE:
            a = t.index("    if nodes $W/repos/restic $P $W/n-restic")
            return ("".join(shtools.bash_function(t, n) for n in ("ck", "nodes")) + "rt_node_diff() { :; }; fs=ext4 S=$M/src P=/fixture FILTER=.\n"
                    + 'grep() { [[ $1 != -P ]] || return 1; command grep "$@"; }\nrun_fs() {\n' + re.search(r"^    m\(\) \{ .*\n", t, re.M)[0]
                    + t[a:t.index("    # The ancestors: anc1", a)] + "}\nrun_fs\n", "/fixture")
        a, b = t.index("# --- same repository format"), t.index("# --- sockets ---")
        return ("".join(shtools.bash_function(t, n) for n in ("res", "rt_nodes_pruned") if f"\n{n}() {{" in t) + ": >$L/all.diff\n"
                + t[a:t.index("if [ -s $L/nodes.restic ]", a)] + t[b:t.index("# --- one non-root run", b)], "/mnt")

    def judged(self, guest, restic, rustic, cut="", source=True):
        """[(status, detail)] of the need."""
        d = shtools.sock_dir(self)
        script, at = self.script(guest)
        for n in ("w", "l", "m/src/anc/data/root/bko-torture"):
            (d / n).mkdir(parents=True)
        (d / "m/src/.made").write_text("fifo\n" + "socket\n" * source)
        if source:
            with socket.socket(socket.AF_UNIX) as s:
                s.bind(str(d / "m/src/anc/data/root/bko-torture/socket"))
        r = subprocess.run([BASH, "-c", "set -u\n" + self.STUBS + script], cwd=d, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           env=dict(os.environ, NODES_=self.none, NODES_restic=restic, NODES_rustic=rustic, CUT=cut, AT=at),
                           universal_newlines=True, timeout=600)
        got = [l.split("\t")[1:] for l in r.stdout.splitlines() if l.startswith("CK\t")] or [(n, st, x) for st, n, x in RS.parse_lines(r.stdout)]
        got = [(st, x) for n, st, x in got if n.lower().startswith("sockets skipped")]
        self.assertEqual(len(got), 1, r.stdout + r.stderr)
        return got[0]

    def test_a_socket_node_or_no_listing(self):
        none, sock = self.none, self.socket
        self.assertEqual((sock[:len(none)], none.count("\n"), sock.count("\n")), (none, 2, 3))
        for g in ONLINE + ("debian12", "guix15", "nixos2605", "openbsd8"):
            for what, args, want in (("good", (none, none), "PASS"), ("restic's", (sock, none), "FAIL"), ("rustic's", (none, sock), "FAIL"),
                                     ("both", (sock, sock), "FAIL"), ("restic's empty", ("", none), "FAIL"), ("rustic's empty", (none, ""), "FAIL"),
                                     ("restic's cut short", (none, none, "restic"), "FAIL"), ("rustic's cut short", (none, none, "rustic"), "FAIL"),
                                     ("none in the source", (none, none, "", False), "FAIL")):
                if (g, what) == ("openbsd8", "none in the source"):
                    continue                    # guest.sh says so where it makes it
                with self.subTest(g, what=what):
                    st, detail = self.judged(g, *args)
                    self.assertEqual(st, want, detail)
                    if what.startswith(("restic's", "rustic's")) and sock not in args:
                        self.assertRegex(detail, "listing|can't decode")

    def test_no_guest_looks_for_a_type_without_its_quotes(self):
        for p in sorted(ST1.glob("*/*.sh")) + sorted(ST1.glob("*/*.py")):
            self.assertEqual(re.findall(r"\btype=(?:socket|fifo|file|dir|symlink|chardev|dev)\b.*", p.read_text(encoding="utf-8")), [], p)


@unittest.skipUnless(BASH, "no bash 4.4 here")
class Roundtrip(unittest.TestCase):
    """check.sh's needs of roundtrip.sh's verdicts, each direction's log being that last line."""
    ILLUMOS = ("omnios60", "oi2610")
    FREEBSD = ("freebsd14", "freebsd15", "freebsd15-geli", "ghostbsd26-zfs", "hardenedbsd15-zfs")
    DIRS = [d.replace("->", "-") for d in DIRECTIONS]
    CROSS = [d for d in DIRS if d in ("restic-rustic", "rustic-restic")]
    AGAIN = [d + "-again" for d in DIRS]
    NODES = "Both tools' snapshots node-identical (roundtrip tree)"
    ELSE = "Nothing else failed in roundtrip.sh"
    # illumos' sections that it skips where a tool lacks the feature: the need of each, and the runs that must have come to it.
    SID = "an attribute file's SID owner and group (illumos.xattr_meta owner_sid, group_sid)"
    OWNERS = "extended attributes' owners as the restore sets owners: none under --no-ownership, by name with their file (ForkAudit1 G5-01)"
    RESET = ("an ACL entry, system attributes and a ZFS project given after the backup are gone after a restore in place "
             "(aclmode=passthrough), and a second --exact sets nothing (ForkAudit1 G5-02, G5-08)")
    OVER = " (over an existing tree)"
    SKIPS = {SID: ("A named attribute file's SID owner and group, where both tools are rustic", ("rustic-rustic", "rustic-rustic-again")),
             OWNERS: ("Named attribute files' owners as the restore sets owners, where rustic restores", ("rustic-rustic", "restic-rustic")),
             RESET: ("An ACL entry, system attributes and a ZFS project given after the backup are gone", ("rustic-rustic", "restic-rustic"))}

    def skippable(self, run, lost=()):
        """What RUN's log says of those sections, in roundtrip.sh's words; LOST: the ones a tool has no feature for any more."""
        t = (TESTVM / "compare/illumos/roundtrip.sh").read_text(encoding="utf-8")
        title, why = re.search(r'echo "(== an attribute file.s SID owner and group)\$x(: skipped [^"]*)"', t).groups()
        old = re.search(r'g5_old="(skipped: [^"]*)"', t)[1].replace("$g5v", "0.12.0")
        restic = dict(zip((self.OWNERS, self.RESET), re.findall(r'echo "(skipped: restic-bko [^"]*)"', t)))
        out = []
        for x in ("",) if run in self.AGAIN else ("", self.OVER):
            ran = run in self.SKIPS[self.SID][1] and self.SID not in lost
            out += [f"== {self.SID}{x}", "identical (1 lines)"] if ran else [title + x + why]
            out += [f"== system attributes off by default (illumos.system_attributes){x}", "identical (6 lines)"]
        for s in () if run in self.AGAIN else (self.OWNERS, self.RESET):
            out += [f"== {s}"] + ([restic[s]] if run not in self.SKIPS[s][1] else [old] if s in lost else ["restore done.", "yes"])
        return "".join(line + "\n" for line in out)

    def titles(self, system):
        """What SYSTEM's roundtrip.sh and rt-common.sh's rt_snapshots can say failed: (in every
        direction, in the two with both tools, in --again)."""
        t = (TESTVM / "compare" / system / "roundtrip.sh").read_text(encoding="utf-8")
        named = re.findall(r'^ *(?:check|t=) ?"([^"]*)"', t, re.M) + re.findall(r'failed="\$failed; ([^$"][^"]*)"', t)
        if system == "freebsd":         # the listings it compares in a loop: "$t$x", each t by its name or that name
            arms = dict(re.findall(r'^ *([\w-]+)\) t="([^"]*)" ;;', t, re.M))
            words = " ".join(re.findall(r'checks="([^"]*)"', t)).replace("$checks", "").split()
            self.assertLess(set(arms), set(words))
            named = [n for n in named if n != "$t$x"] + [arms.get(w, w) + "$x" for w in words]
        both = [n[:-2] + x for n in named if n.endswith("$x") for x in ("", self.OVER)]
        self.assertEqual([n for n in named if "$" in re.sub(r"\$x$", "", n)], [])     # else a title is not what it says
        node = re.search(r'^ *rt_t="(snapshot nodes of )', (TESTVM / "compare/rt-common.sh").read_text(encoding="utf-8"), re.M)[1]
        return ([n for n in named if not n.endswith("$x")] + both, [node + "/root/bko-rt, restic-bko against rustic-bko"],
                [n[:-2] for n in named if n.endswith("$x")] + ["restore", "no message about the socket from either tool (backups, restores)"])

    def needs(self, guest, failed, last=None, said=None):
        """(the needs that FAIL, {need: detail}); FAILED: {run: its titles}, LAST: {run: its log's end},
        SAID: {run: its log of the sections in SKIPS}."""
        t = text(guest, "check.sh")
        needs = t[t.index("out=()\n"):t.index("# extra.sh\nex() {")]
        if guest in self.FREEBSD:
            needs += t[t.index("# roundtrip.sh's own cross-direction node comparison"):t.index('exk "Guest\'s real files')]
        with tempfile.TemporaryDirectory() as d:
            for run in self.DIRS + (self.AGAIN if guest in self.ILLUMOS else []):
                end = "roundtrip: " + ("FAIL: " + "; ".join(failed[run]) if run in failed else "PASS")
                skippable = (said or {}).get(run) or (self.skippable(run) if guest in self.ILLUMOS else "")
                Path(d, f"rt-{run}.log").write_text("== snapshot nodes of /root/bko-rt\nidentical\n" + skippable + (last or {}).get(run, end) + "\n")
            r = subprocess.run([BASH, "-c", 'set -uo pipefail; L=.\n' + "".join(re.findall(r"^DIRS=.*\n", t, re.M))
                                + needs + "printf '%s\\n' \"${out[@]}\"\n"],
                               cwd=d, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=600)
        self.assertEqual(r.stderr, "")
        lines = RS.parse_lines(r.stdout)
        return sorted({n for st, n, _ in lines if st == "FAIL"}), {n: x for _, n, x in lines}

    def test_the_illumos_sections_each_have_a_need(self):
        every, cross, again = self.titles("illumos")
        self.assertGreater((len(every), len(again)), (30, 10))
        self.assertEqual([n for n in every + cross + again if "; " in n], [])       # check.sh takes them apart there
        self.assertLess(set(self.SKIPS), set(every))
        for g in self.ILLUMOS:
            with self.subTest(g, title=None):
                self.assertEqual(self.needs(g, {})[0], [])
            with self.subTest(g, title="every one"):
                def judged(d, title):
                    return d in self.SKIPS.get(title.replace(self.OVER, ""), ("", (d,)))[1]
                fails, by = self.needs(g, {d: [n for n in (again if d in self.AGAIN else every + (cross if d in self.CROSS else [])) if judged(d, n)]
                                           for d in self.DIRS + self.AGAIN})
                self.assertEqual((set(by) - set(fails), len(by)), ({self.ELSE}, 18), by[self.ELSE])
            for title, runs, need in (*((s, runs, need) for s, (need, runs) in self.SKIPS.items()),
                                      (self.SID + self.OVER, ("rustic-rustic",), self.SKIPS[self.SID][0]),
                                      ("ZFS project IDs (illumos.zfs_project, SPEC2 5.4)", ("restic-restic",), "ZFS project IDs"),
                                      ("restore", ("restic-restic-again",), "Backup and restore exit 0"), (cross[0], ("rustic-restic",), self.NODES)):
                for run in runs:
                    with self.subTest(g, title=title, run=run):
                        fails, by = self.needs(g, {run: [title]})
                        self.assertEqual((len(fails), fails[0][:len(need)]), (1, need), fails)
                        self.assertIn(run, by[fails[0]])

    def test_an_illumos_section_skipped_though_the_tools_have_it(self):
        def judged(g, said, want):
            fails, by = self.needs(g, {}, said=said)
            self.assertEqual({s: by[n].split(":not judged: ")[0] for n in fails for s, (need, _) in self.SKIPS.items() if n.startswith(need)}, want)
            self.assertEqual(len(fails), len(want), fails)
            return by
        for g in self.ILLUMOS:
            for i in (0, 1):                    # each section skipped in one of its runs
                want = {s: runs[i] for s, (_, runs) in self.SKIPS.items()}
                by = judged(g, {run: self.skippable(run, [s for s in want if want[s] == run]) for run in want.values()}, want)
                self.assertEqual(sorted(x.split(":not judged: ")[1].split(" (")[0] for x in by.values() if ":not judged: " in x),
                                 ["an attribute file's SID owner and group: skipped"] + ["skipped: this rustic-bko"] * 2)
            # Skipped over the existing tree alone; told only at the section's end (0.12.0+backotter.1); not in the log at all.
            run, other = "rustic-rustic", "restic-rustic"
            ran = self.skippable(run)
            over = next(x for x in self.skippable(run, self.SKIPS).splitlines() if f"{self.OVER}: skipped" in x)
            half = ran.replace(f"== {self.SID}{self.OVER}\nidentical (1 lines)", over).replace("\nyes\n", "\nskipped: this rustic-bko\n", 1)
            gone = self.skippable(other).replace(f"== {self.RESET}\nrestore done.\nyes\n", "")
            by = judged(g, {run: half, other: gone}, {self.SID: run, self.OWNERS: run, self.RESET: other})
            self.assertIn(f"{other}:not judged: no such section in the log", by.values())
            # Nothing compared, and a section cut short.
            judged(g, {run: ran.replace("identical (1 lines)", "identical (0 lines)").replace("restore done.\nyes\n", "restore done.\n")},
                   dict.fromkeys(self.SKIPS, run))

    def test_an_illumos_section_no_need_looks_for(self):
        new = "a section added to it later"
        for g in self.ILLUMOS:
            # (The SID's is not looked for where restic backs up.)
            fails, by = self.needs(g, {"restic-rustic": ["restore", new, self.SID], "rustic-restic-again": [new, "sparse: none of --again's"]})
            self.assertEqual((fails, by[self.ELSE]), (["Backup and restore exit 0", self.ELSE], f"restic-rustic:{new}; restic-rustic:{self.SID}; "
                                                      f"rustic-restic-again:{new}; rustic-restic-again:sparse: none of --again's;"))
            # A run cut short after a line of its own that is no verdict has none.
            fails, by = self.needs(g, {}, {"rustic-rustic": "roundtrip: skipped (unsupported here): chmod S+vimmutable a"})
            self.assertEqual(set(by) - set(fails), {self.NODES, self.ELSE})
            self.assertEqual([by[n] for n in fails if not by[n].endswith("rustic-rustic:no-verdict")], [])

    def test_the_freebsd_sections_each_have_a_need(self):
        # Each need reads the four directions alike: a title in each tells whether one of them saw it.
        self.assertEqual(len({text(g, "check.sh").split("out=()\n")[1].split("json.dump(")[0] for g in self.FREEBSD}), 1)
        every, cross, _ = self.titles("freebsd")
        self.assertGreater(len(every), 30)
        self.assertEqual(self.needs(self.FREEBSD[0], {})[0], [])
        for i in range(0, len(every), 4):
            failed = {d: [title] for d, title in zip(self.DIRS, every[i:i + 4])}
            _, by = self.needs(self.FREEBSD[0], failed)
            for d, (title,) in failed.items():
                with self.subTest(title):
                    self.assertTrue([n for n, x in by.items() if f"{d}:" in x], by)
        for d in self.CROSS:
            self.assertEqual(self.needs(self.FREEBSD[0], {d: cross})[0], ["Snapshots node-identical (torture tree, roundtrip.sh rt_snapshots)"])


if __name__ == "__main__":
    unittest.main()
