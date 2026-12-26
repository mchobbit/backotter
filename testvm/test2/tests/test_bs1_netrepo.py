"""BackShot1's network repository (README.md, "Network repository"): bs1.conf's BACKUP_REPO, a base on a
REST server (rest-server --private-repos) under which each run's repository is made, with the REST
login's password in the drive's keys/rest-password.  bs1-rustic (the password into RUSTIC_REPOSITORY,
never an argument), bs1-common's repo_of, repo_new, archiver_for, backup_repo_check, rest_check (against
a fake REST server) and room_need, and the wiring in bs1-backup, bs1-restore, bs1-list, backshot1's
stage and bs1-qemu.py.  BACKUP_REPO unset changes nothing.  No root, no VM, no host."""

import base64
import http.server
import json
import os
import re
import socket
import stat
import subprocess
import tempfile
import shutil
import threading
import unittest
import urllib.parse
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
COMMON = (BS1 / "bs1-common").read_text()
WRAPPER = BS1 / "bs1-rustic"
# A password with what a URL's userinfo can't hold as it is.
PW = "s3cret:w@rd %/x"
PW_URL = "s3cret%3Aw%40rd%20%25%2Fx"
BASE = "rest:http://bs1@192.0.2.7:8432/bs1"


def bash_functions(text, *names):
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n}"
        out.append(m.group(0))
    return "\n".join(out)


def var(text, name):
    m = re.search(rf"^{name}='(.*?)'\n", text, re.M | re.S)
    assert m, f"no {name}"
    return m.group(0)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Wrapper(unittest.TestCase):
    """bs1-rustic: a rest: URL with a user and no password loses its argument, and rustic-bko gets it
    with the password in RUSTIC_REPOSITORY; anything else goes through as it came."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(subprocess.run, ["rm", "-rf", str(self.t)])
        self.out = self.t / "out.json"
        self.fake = self.t / "rustic-bko"
        exe(self.fake, "#!/usr/bin/env python3\nimport json, os, sys\n"
                       f"json.dump({{'argv': sys.argv[1:], 'env': os.environ.get('RUSTIC_REPOSITORY'), 'pid': os.getpid(),"
                       f" 'pw_env': [k for k in os.environ if k.startswith('BS1_PW')]}}, open({str(self.out)!r}, 'w'))\n"
                       "sys.stdout.buffer.write(os.environ.get('FAKE_OUT', '').encode())\n"
                       "sys.stderr.write(os.environ.get('FAKE_ERR', ''))\n"
                       "sys.exit(int(os.environ.get('FAKE_EXIT', '0')))\n")
        self.pwf = self.t / "rest-password"
        self.pwf.write_text(PW)       # no newline, as on the controller
        self.tmp = self.t / "tmp"
        self.tmp.mkdir()
        self.env = {**os.environ, "BS1_RUSTIC_EXE": str(self.fake), "BS1_REST_PASSWORD": str(self.pwf),
                    "TMPDIR": str(self.tmp)}
        self.env.pop("RUSTIC_REPOSITORY", None)

    def run_it(self, *args, shell=None):
        r = subprocess.run([*([shell] if shell else []), str(WRAPPER), *args], capture_output=True, text=True, env=self.env)
        got = json.loads(self.out.read_text()) if self.out.exists() else None
        if self.out.exists():
            self.out.unlink()
        return r, got

    def test_rest_url_into_the_environment(self):
        url = f"{BASE}/run1"
        for args in (["-r", url, "--password-file", "p", "snapshots"],
                     ["-P", "/run/bko-holt/archiver-profile.toml", "--repository", url, "--password-file", "p",
                      "--no-progress", "ls", "--json", "latest:/mnt/bs1-src/.bko-holt"],
                     ["--repo", url, "check"], [f"--repository={url}", "init"]):
            with self.subTest(args=args):
                r, got = self.run_it(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(list(self.tmp.iterdir()), [])     # the FIFO's directory gone
                want = [a for a in args if a != url and not a.endswith("=" + url)]
                want = [a for i, a in enumerate(want) if not (a in ("-r", "--repo", "--repository") and
                                                               args[args.index(a) + 1] == url)]
                self.assertEqual(got["argv"], want)
                self.assertEqual(got["env"], f"rest:http://bs1:{PW_URL}@192.0.2.7:8432/bs1/run1")
                # The password is in no argument.
                self.assertFalse(any(PW in a or PW_URL in a for a in got["argv"]))

    def test_https_and_a_newline(self):
        self.pwf.write_text(PW + "\n")
        r, got = self.run_it("-r", "rest:https://u@h.example/b/r", "snapshots")
        self.assertEqual(got["env"], f"rest:https://u:{PW_URL}@h.example/b/r")
        self.assertEqual(got["argv"], ["snapshots"])

    def test_left_as_it_is(self):
        for args in (["-r", "/mnt/bs1-backup/backshot1/runs/x/repo", "--password-file", "p", "snapshots"],
                     ["-r", "rest:http://host:8000/r", "snapshots"],              # no user: no login
                     ["-r", "rest:http://u:pw@host:8000/r", "snapshots"],         # its own password
                     ["--version"], ["ls", "-r", "x"]):
            with self.subTest(args=args):
                r, got = self.run_it(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual((got["argv"], got["env"]), (args, None))

    def test_posix_sh(self):
        # FreeBSD has no /bin/bash: the stick's /bin/sh runs it.  dash, bash --posix and the #!.
        self.assertEqual(WRAPPER.read_text().splitlines()[0], "#!/bin/sh")
        for sh in ("sh", "dash", "bash"):
            if not shutil.which(sh):
                continue
            with self.subTest(sh=sh):
                self.assertEqual(subprocess.run([sh, "-n", str(WRAPPER)]).returncode, 0)
                shell = [sh, "--posix"] if sh == "bash" else [sh]
                r = subprocess.run([*shell, str(WRAPPER), "-r", f"{BASE}/run1", "snapshots"],
                                   capture_output=True, text=True, env=self.env)
                self.assertEqual(r.returncode, 0, r.stderr)
                got = json.loads(self.out.read_text())
                self.assertEqual(got["argv"], ["snapshots"])
                self.assertEqual(got["env"], f"rest:http://bs1:{PW_URL}@192.0.2.7:8432/bs1/run1")
                # Every printable ASCII byte percent-encoded as Python's quote does it.
                every = "".join(chr(c) for c in range(32, 127))
                self.pwf.write_text(every)
                r = subprocess.run([*shell, str(WRAPPER), "-r", f"{BASE}/run1", "snapshots"],
                                   capture_output=True, text=True, env=self.env)
                self.assertEqual(json.loads(self.out.read_text())["env"],
                                 f"rest:http://bs1:{urllib.parse.quote(every, safe='')}@192.0.2.7:8432/bs1/run1")
                self.pwf.write_text(PW)

    def test_stderr_redacted_stdout_and_status_kept(self):
        # rustic-bko's errors may name the repository as it got it (choose.rs's "Could not load
        # the backend", rest.rs's URL that won't parse): the password goes out as ***, raw or
        # percent-encoded.  Its standard output (dump's bytes, ls's JSON) is untouched, its exit
        # status is the wrapper's, and it is the wrapper's process (exec'd: load's stop SIGINT to
        # the archiver's pid reaches it).
        err = (f"error: Could not load the backend `rest` at `http://bs1:{PW_URL}@192.0.2.7:8432/bs1/run1`\n"
               f"raw {PW} and again {PW}\nnothing to hide\n")
        out = f"stdout keeps {PW} and {PW_URL} as they are"
        self.env.update(FAKE_ERR=err, FAKE_OUT=out, FAKE_EXIT="7")
        p = subprocess.Popen([str(WRAPPER), "-r", f"{BASE}/run1", "snapshots"], stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, env=self.env)
        o, e = p.communicate()
        self.assertEqual(p.returncode, 7)
        self.assertEqual(o, out)
        self.assertNotIn(PW, e)
        self.assertNotIn(PW_URL, e)
        self.assertEqual(e, "error: Could not load the backend `rest` at `http://bs1:***@192.0.2.7:8432/bs1/run1`\n"
                            "raw *** and again ***\nnothing to hide\n")
        got = json.loads(self.out.read_text())
        self.assertEqual(got["pid"], p.pid)
        self.assertEqual(got["pw_env"], [])        # the filter's environment, not rustic-bko's
        self.assertEqual(list(self.tmp.iterdir()), [])
        # Not the case it's for: nothing filtered, as it came.
        self.env["FAKE_ERR"] = f"local {PW}\n"
        r, _ = self.run_it("-r", "/mnt/x/repo", "snapshots")
        self.assertEqual((r.returncode, r.stderr), (7, f"local {PW}\n"))

    def test_no_password_file(self):
        self.pwf.unlink()
        r, got = self.run_it("-r", f"{BASE}/run1", "snapshots")
        self.assertEqual(r.returncode, 1)
        self.assertIsNone(got)
        self.assertIn("needs the REST login's password", r.stderr)
        self.pwf.write_text("")
        r, got = self.run_it("-r", f"{BASE}/run1", "snapshots")
        self.assertEqual(r.returncode, 1)
        self.assertIsNone(got)

    def test_is_rustic_to_holt(self):
        # bko-holt load takes an archiver whose name has "restic" and not "rustic" for restic.
        name = WRAPPER.name
        self.assertFalse("restic" in name and "rustic" not in name)
        self.assertIn("rustic", name)
        self.assertTrue(os.access(WRAPPER, os.X_OK))


class Handler(http.server.BaseHTTPRequestHandler):
    """rest-server as rest_check sees it: user bs1 with PW, private repositories, one repository at
    /bs1/have."""

    def log_message(self, *a):
        pass

    def do_HEAD(self):
        want = "Basic " + base64.b64encode(f"bs1:{PW}".encode()).decode()
        if self.headers.get("Authorization") != want or not self.path.startswith("/bs1/"):
            self.send_response(401)
        elif self.path == "/bs1/have/config":
            self.send_response(200)
        elif self.path == "/bs1/broken/config":
            self.send_response(500)
        else:
            self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()


class Common(unittest.TestCase):
    FUNCS = ("py_out", "repo_of", "repo_new", "archiver_for", "backup_repo_check", "rest_check", "rustic_in",
             "room_need", "rawpart_bytes", "rawvol_list", "rawvol_bytes")

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(subprocess.run, ["rm", "-rf", str(self.t)])
        self.here = self.t / "backshot1"
        (self.here / "keys").mkdir(parents=True)
        self.pwf = self.here / "keys/rest-password"
        self.pwf.write_text(PW)
        self.run_dir = self.here / "runs/fedora-44-20261213-101010"
        self.run_dir.mkdir(parents=True)

    def sh(self, body, repo=""):
        pre = (f"set -uo pipefail\nHERE={self.here}\nBIN=$HERE/bin\nBACKUP_REPO={repo}\n"
               "REST_PASSWORD=$HERE/keys/rest-password\n"
               + var(COMMON, "REST_CHECK_PY") + var(COMMON, "RAWPARTS_PY") + var(COMMON, "RAWVOLS_PY")
               + "RAWVOL=.bko-holt/raw RO_MOUNTS=/run/bs1-ro\nspace_in_use() { echo \"1000000000 ${SKIPPED:-0}\"; }\n")
        script = pre + bash_functions(COMMON, *self.FUNCS) + "\n" + body + "\n"
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                              env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})

    def test_unset_changes_nothing(self):
        self.assertIn("BACKUP_REPO=${BACKUP_REPO:-}\n", COMMON)
        r = self.sh(f'repo_of {self.run_dir}; repo_new {self.run_dir}; archiver_for "$(repo_of {self.run_dir})"\n'
                    f'rustic_in {self.run_dir}; printf "%s\\n" "${{RUSTIC[@]}}"')
        self.assertEqual(r.stdout.splitlines(), [
            f"{self.run_dir}/repo", f"{self.run_dir}/repo", f"{self.here}/bin/rustic-bko",
            f"{self.here}/bin/rustic-bko", "-r", f"{self.run_dir}/repo", "--password-file",
            f"{self.run_dir}/repo-password", "--no-progress", "--no-cache"])

    def test_network(self):
        r = self.sh(f"repo_new {self.run_dir}", repo=BASE + "/")
        self.assertEqual(r.stdout, f"{BASE}/{self.run_dir.name}\n")
        # A run's own URL, whatever the conf says now.
        (self.run_dir / "repo-url").write_text(f"{BASE}/{self.run_dir.name}\n")
        for conf in ("", BASE):
            r = self.sh(f'repo_of {self.run_dir}; rustic_in {self.run_dir}; printf "%s\\n" "${{RUSTIC[@]}}"', repo=conf)
            self.assertEqual(r.stdout.splitlines()[:4], [
                f"{BASE}/{self.run_dir.name}", f"{self.here}/bs1-rustic", "-r", f"{BASE}/{self.run_dir.name}"])
        # A drive run stays on the drive with BACKUP_REPO set.
        (self.run_dir / "repo-url").unlink()
        r = self.sh(f'repo_of {self.run_dir}; archiver_for "$(repo_of {self.run_dir})"', repo=BASE)
        self.assertEqual(r.stdout.splitlines(), [f"{self.run_dir}/repo", f"{self.here}/bin/rustic-bko"])

    def test_backup_repo_check(self):
        for url, ok in ((BASE, True), (f"{BASE}/run", True), ("rest:https://bs1@nas.lan/bs1", True),
                        ("/mnt/x/repo", True),
                        ("rest:http://bs1:pw@192.0.2.7:8432/bs1", False),     # a password in it
                        ("rest:http://192.0.2.7:8432/bs1", False),            # no user
                        (BASE + "/", False), ("rest:http://bs1@192.0.2.7:8432", False),
                        ("sftp:me@host:/r", False), ("rest:ftp://bs1@h/x", False)):
            with self.subTest(url=url):
                r = self.sh(f'backup_repo_check "{url}"; echo "rc $?"')
                self.assertEqual(r.stdout.endswith("rc 0\n"), ok, r.stdout)
        self.pwf.write_text("")
        r = self.sh(f'backup_repo_check "{BASE}"; echo "rc $?"')
        self.assertIn("needs its password in", r.stdout)
        self.assertIn("rc 1", r.stdout)
        # Printable ASCII alone: the login takes nothing else (a NUL, a newline, a tab, UTF-8).
        for bad in (b"pass\0word", PW.encode() + b"\n", b"a\nb", b"tab\there", "pässword".encode(), b"\x7f"):
            with self.subTest(bad=bad):
                self.pwf.write_bytes(bad)
                r = self.sh(f'backup_repo_check "{BASE}"; echo "rc $?"')
                self.assertIn("has a byte that isn't printable ASCII", r.stdout)
                self.assertIn("rc 1", r.stdout)
        self.pwf.write_text(PW + "~ `!")
        r = self.sh(f'backup_repo_check "{BASE}"; echo "rc $?"')
        self.assertEqual(r.stdout, "rc 0\n")

    def test_rest_check(self):
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.server_close)
        self.addCleanup(srv.shutdown)
        port = srv.server_address[1]
        u = f"rest:http://bs1@127.0.0.1:{port}/bs1"
        r = self.sh(f'rest_check {u}/have; echo "rc $?"; rest_check {u}/none; echo "rc $?"')
        self.assertEqual(r.stdout.splitlines(), ["present", "rc 0", "absent", "rc 0"], r.stderr)
        r = self.sh(f'rest_check rest:http://bs1@127.0.0.1:{port}/other/x; echo "rc $?"')
        self.assertIn("refused the login of bs1 for /other/x (HTTP 401)", r.stdout)
        self.assertIn("rc 1", r.stdout)
        r = self.sh(f'rest_check {u}/broken; echo "rc $?"')
        self.assertIn("answered HTTP 500", r.stdout)
        self.pwf.write_text("wrong")
        r = self.sh(f'rest_check {u}/have; echo "rc $?"')
        self.assertIn("refused the login", r.stdout)
        self.assertNotIn("wrong", r.stdout)
        # Nothing listening.
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        free = s.getsockname()[1]
        s.close()
        r = self.sh(f'rest_check rest:http://bs1@127.0.0.1:{free}/bs1/x; echo "rc $?"')
        self.assertIn(f"the REST server at http://127.0.0.1:{free} does not answer", r.stdout)
        self.assertIn("rc 1", r.stdout)
        # A URL with no host, or a password file that can't be read: still a reason, not a blank.
        r = self.sh('rest_check rest:http:///bs1/x; echo "rc $?"')
        self.assertEqual(r.stdout, "rest:http:///bs1/x is no rest:http(s)://USER@HOST[:PORT]/PATH URL\nrc 1\n")
        self.pwf.unlink()
        r = self.sh(f'rest_check {u}/have; echo "rc $?"')
        self.assertRegex(r.stdout, r"^FileNotFoundError: .*rest-password'\nrc 1\n$")
        # The password goes in a header, read inside Python: never an argument.
        self.assertNotIn("$(cat", var(COMMON, "REST_CHECK_PY"))
        self.assertIn('py_out "$REST_CHECK_PY" "$1" "$REST_PASSWORD"', COMMON)

    def layout(self, rawvol=0, rawpart=0):
        st = {"lvm": {"volume_groups": [{"name": "vg", "logical_volumes": [{"name": "res", "size_bytes": rawvol}]}]},
              "backup_sources": [{"path": "/", "from": "/", "fstype": "ext4"}], "disks": []}
        if rawvol:
            st["backup_sources"].append({"path": "/.bko-holt/raw/vg/res.img", "from": None, "fstype": "raw", "source": "/dev/vg/res"})
        if rawpart:
            st["disks"] = [{"partitions": [{"uuid": "AB", "raw_partition": {"size_bytes": rawpart, "sha256": "0" * 64}}]}]
        p = self.t / "layout.json"
        p.write_text(json.dumps({"storage": st}))
        return p

    def test_room_need(self):
        gib = 1 << 30
        # On the drive: what the tree holds, each raw partition twice (stage and repository), each
        # raw volume once at its full size (the repository's growth: streamed, never staged).
        r = self.sh(f"room_need nvme0n1 {self.layout(rawvol=101 * gib, rawpart=2 * gib)}")
        self.assertEqual(int(r.stdout.split()[0]), 1000000000 + 2 * 2 * gib + 101 * gib, r.stdout + r.stderr)
        self.assertIn("raw volumes 103424 MiB (in the repository at their full size, streamed, not staged)", r.stdout)
        r = self.sh(f"room_need nvme0n1 {self.layout()}")
        self.assertEqual(int(r.stdout.split()[0]), 1000000000)
        # On the network: the raw partitions' stage alone.
        r = self.sh(f"room_need nvme0n1 {self.layout(rawvol=101 * gib, rawpart=2 * gib)}", repo=BASE)
        self.assertEqual(int(r.stdout.split()[0]), 2 * gib)
        self.assertIn("the repository is on the network", r.stdout)
        r = self.sh(f"room_need nvme0n1 {self.layout(rawvol=101 * gib)}", repo=BASE)
        self.assertEqual(int(r.stdout.split()[0]), 0)
        # Sources under RO_MOUNTS the preflight hasn't mounted yet: not counted, and said so.
        r = self.sh(f"SKIPPED=2 room_need nvme0n1 {self.layout()}")
        self.assertEqual(r.stdout, "1000000000 in use at least 953 MiB (2 sources under /run/bs1-ro not counted: "
                                   "phase 1 mounts them), raw partitions 0 MiB twice (staged, then in the repository), "
                                   "raw volumes 0 MiB (in the repository at their full size, streamed, not staged)\n")

    def test_space_in_use(self):
        # ABRoot, SteamOS, Puppy, EasyOS: in the preflight the other root's sources under RO_MOUNTS
        # aren't mounted yet.  Skipped, quietly (no df error), and counted as skipped.
        b = self.t / "bin"
        b.mkdir()
        exe(b / "findmnt", f'#!/bin/sh\n[ "$3" = {self.t}/ro/mounted ]\n')
        exe(b / "df", '#!/bin/sh\ncase $2 in */ro/*) [ -d "$2" ] || { echo "df: $2: No such file" >&2; exit 1; } ;; esac\n'
                      'echo "Filesystem 1024-blocks Used Available Capacity Mounted"\necho "/dev/x$(echo "$2" | tr / _) 10 4 6 40% $2"\n')
        (self.t / "ro/mounted").mkdir(parents=True)
        fn = bash_functions(COMMON, "space_in_use")
        lines = "".join(f"printf '%s\\t%s\\tbtrfs\\n' {p} {f}\n" for p, f in (
            ("/", "/"), ("/home", "/home"), ("/b", f"{self.t}/ro/mounted"), ("/c", f"{self.t}/ro/notyet"),
            ("/d", f"{self.t}/ro/notyet2")))
        r = subprocess.run(["bash", "-c", f"RO_MOUNTS={self.t}/ro\ninternal_mounts() {{\n{lines}}}\n{fn}\nspace_in_use disk layout"],
                           capture_output=True, text=True, env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})
        self.assertEqual((r.stdout, r.stderr), (f"{3 * 4 * 1024} 2\n", ""))


class Wiring(unittest.TestCase):
    BACKUP = (BS1 / "bs1-backup").read_text()
    RESTORE = (BS1 / "bs1-restore").read_text()
    DRIVER = (BS1 / "backshot1").read_text()

    def test_backup(self):
        t = self.BACKUP
        pre = t[t.index('if [[ ${1:-} == --preflight ]]; then'):t.index('RUN=$RUNS/$(distro_name)')]
        # The preflight: the server answers and takes the login; the room on the drive.
        self.assertIn('why=$(backup_repo_check "$BACKUP_REPO")', pre)
        self.assertIn('why=$(rest_check "${BACKUP_REPO%/}/bs1-preflight-probe")', pre)
        self.assertIn('room=$(room_need "$disk" "$tmp")', pre)
        self.assertIn('die "the backup drive hasn\'t enough room', pre)
        self.assertLess(pre.index("rest_check"), pre.index("PREFLIGHT OK"))
        # Phase 1: the run's URL checked absent and written before the init, which opens it.
        url = t.index('url=$(repo_new "$RUN")')
        self.assertLess(url, t.index('[[ $why == absent ]] || die'))
        self.assertLess(t.index('[[ $why == absent ]] || die'), t.index('printf \'%s\\n\' "$url" >"$RUN/repo-url"'))
        self.assertLess(t.index('>"$RUN/repo-url"'), t.index('rustic_in "$RUN"'))
        self.assertLess(t.index('rustic_in "$RUN"'), t.index('must "${RUSTIC[@]}" init'))
        self.assertNotIn("$RUN/repo\"", t)

    def test_restore(self):
        t = self.RESTORE
        self.assertIn('REPO=$(repo_of "$RUN")', t)
        self.assertIn('[[ $why == present ]] || die "the REST server has no repository at $REPO"', t)
        self.assertIn('--repo "$REPO" --password-file "$RUN/repo-password"', t)
        self.assertIn('--archiver "$(archiver_for "$REPO")"', t)
        self.assertNotIn('--repo "$RUN/repo"', t)
        self.assertLess(t.index('rest_check "$REPO"'), t.index('must "${RUSTIC[@]}" check --read-data'))

    def test_list(self):
        t = (BS1 / "bs1-list").read_text()
        self.assertIn('repo=$(repo_of "$RUNS/$r")', t)
        self.assertIn("size=network", t)

    def test_stage(self):
        t = self.DRIVER
        # bs1-rustic goes to the drive with the other scripts, both ways.
        self.assertIn('cp "$here/bs1-rustic" "$t/"', t)
        self.assertIn('scp -q "${OPTS[@]}" "$here/bs1-rustic" "root@$HOST:$d/backshot1/"', t)
        # The password: checked first, then into the drive's keys/, 600 before a byte is in it,
        # through ssh's stdin (or a 077 tar tree), never an argument.
        stage = t[t.index("\nstage)\n"):t.index("\nadopt)\n")]
        self.assertTrue(stage.startswith("\nstage)\n    rest_password_check\n"))
        self.assertIn('''on_host "umask 077 && cat >'$d/backshot1/keys/rest-password' && chmod 600 '$d/backshot1/keys/rest-password'" <"$KEYS/rest-password"''', stage)
        self.assertIn('(umask 077; cat "$KEYS/rest-password" >"$t/keys/rest-password")', t)
        fn = bash_functions(t, "rest_password_check")
        with tempfile.TemporaryDirectory() as d:
            for repo, have, rc in (("", False, 0), (BASE, False, 1), (BASE, True, 0), ("", b"a\0b", 1),
                                   (BASE, PW.encode() + b"\n", 1), (BASE, "pässword".encode(), 1)):
                if have:
                    Path(d, "rest-password").write_bytes(PW.encode() if have is True else have)
                r = subprocess.run(["bash", "-c", f'die() {{ echo "DIE $*"; exit 1; }}\nKEYS={d} conf=c BACKUP_REPO={repo}\n{fn}\nrest_password_check'],
                                   capture_output=True, text=True)
                self.assertEqual(r.returncode, rc, r.stdout)
                if isinstance(have, bytes):
                    self.assertIn("has a byte that isn't printable ASCII", r.stdout)

    def test_qemu(self):
        t = (BS1 / "bs1-qemu.py").read_text()
        self.assertIn('f.write(f"BACKUP_REPO={a.rest_repo}\\n")', t)
        self.assertIn('"efi", "rustic")', t)
        self.assertIn("keys/rest-password", t)


if __name__ == "__main__":
    unittest.main()
