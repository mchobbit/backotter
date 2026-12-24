"""BackShot1All's bs1-import-library and rest-upload (docs/design/bs1-all.md, "e. bs1-import-library"):
the library runs' repositories copied from a source tree into a REST store through the REST protocol,
byte for byte, config last, never a DELETE or a path outside BASE/RUN/; the record made on the
controller by save_run's rules; the passphrase once; --dry-run writing nothing.  The source host is
this machine through a fake ssh (it runs the command here), the store a fake REST server on
127.0.0.1, rustic-bko a fake that reads snapshots from the source tree or, with RUSTIC_REPOSITORY,
from the fake server (so the password must reach it there).  No root, no host."""

import base64
import hashlib
import http.server
import json
import os
import re
import socket
import stat
import subprocess
import tempfile
import threading
import unittest
import urllib.parse
from pathlib import Path

TESTS = Path(__file__).resolve().parent
BS1ALL = TESTS.parent.parent / "realworld" / "backshot1" / "bs1-all"
IMPORT = BS1ALL / "bs1-import-library"
UPLOAD = BS1ALL / "rest-upload"
PW = "s3cret:w@rd %/x"
USER = "bs1"
SERIAL = "S7XMNF0Y787118"
V2 = "application/vnd.x.restic.rest.v2"


class Store:
    """A fake rest-server (--private-repos aside): files by path, every request logged."""

    def __init__(self):
        self.files = {}
        self.repos = set()
        self.log = []
        store = self

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def auth(self):
                want = "Basic " + base64.b64encode(("%s:%s" % (USER, PW)).encode()).decode()
                if self.headers.get("Authorization") != want:
                    self.send_response(401)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return False
                return True

            def reply(self, code, body=b"", ctype="application/octet-stream"):
                self.send_response(code)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Content-Type", ctype)
                self.end_headers()
                if self.command != "HEAD":
                    self.wfile.write(body)

            def do_HEAD(self):
                store.log.append(("HEAD", self.path))
                if not self.auth():
                    return
                p = urllib.parse.urlsplit(self.path).path
                if p in store.files:
                    self.send_response(200)
                    self.send_header("Content-Length", str(len(store.files[p])))
                    self.end_headers()
                else:
                    self.reply(404)

            def do_GET(self):
                store.log.append(("GET", self.path))
                if not self.auth():
                    return
                p = urllib.parse.urlsplit(self.path).path
                if p.endswith("/"):
                    repo, tpe = p.rstrip("/").rsplit("/", 1)
                    if repo not in store.repos:
                        return self.reply(404)
                    pre = p
                    got = [{"name": k[len(pre):], "size": len(v)} for k, v in sorted(store.files.items())
                           if k.startswith(pre)]
                    if self.headers.get("Accept") != V2:
                        got = [g["name"] for g in got]
                    return self.reply(200, json.dumps(got).encode(), V2)
                if p in store.files:
                    return self.reply(200, store.files[p])
                self.reply(404)

            def do_POST(self):
                n = int(self.headers.get("Content-Length") or 0)
                body = self.rfile.read(n)
                u = urllib.parse.urlsplit(self.path)
                store.log.append(("POST", self.path))
                if not self.auth():
                    return
                if u.query == "create=true":
                    store.repos.add(u.path.rstrip("/"))
                    return self.reply(200)
                if u.path in store.files:
                    return self.reply(403)
                repo = u.path.rsplit("/", 1)[0]
                if u.path.endswith("/config"):
                    if repo not in store.repos:
                        return self.reply(404)
                else:
                    if repo.rsplit("/", 1)[0] not in store.repos:
                        return self.reply(404)
                store.files[u.path] = body
                self.reply(200)

            def do_DELETE(self):
                store.log.append(("DELETE", self.path))
                self.reply(403)

        self.srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


FAKE_SSH = r"""#!/bin/sh
# A fake ssh: options and the host dropped, the command run here.
while [ $# -gt 0 ]; do
    case $1 in
        -o) shift 2 ;;
        -*) shift ;;
        *) break ;;
    esac
done
printf '%s\n' "$*" >>"$FAKE_SSH_LOG"
shift
exec sh -c "$1"
"""

FAKE_RUSTIC = r"""#!/usr/bin/env python3
import base64, json, os, sys, urllib.parse, urllib.request
args = sys.argv[1:]
open(os.environ["FAKE_RUSTIC_LOG"], "a").write(json.dumps(args) + "\n")
for a in args:
    assert "s3cret" not in a and "w%40rd" not in a, "a password in an argument"
words = [a for a in args if not a.startswith("-")]
repo_env = os.environ.get("RUSTIC_REPOSITORY")
if "-r" in args:
    assert not repo_env
    repo = args[args.index("-r") + 1]
    ids = sorted(os.listdir(os.path.join(repo, "snapshots")))
else:
    u = urllib.parse.urlsplit(repo_env[len("rest:"):])
    base = "%s://%s:%d%s" % (u.scheme, u.hostname, u.port, u.path)
    req = urllib.request.Request(base + "/snapshots/", headers={"Accept": "application/vnd.x.restic.rest.v2"})
    who = urllib.parse.unquote(u.username) + ":" + urllib.parse.unquote(u.password)
    req.add_header("Authorization", "Basic " + base64.b64encode(who.encode()).decode())
    ids = sorted(e["name"] for e in json.loads(urllib.request.urlopen(req).read()))
    ids = [i for i in ids if i not in os.environ.get("FAKE_RUSTIC_HIDE", "").split()]
if "check" in words:
    if os.environ.get("FAKE_RUSTIC_CHECK_FAIL"):
        print("error: pack " + "ab" * 32 + " is missing (" + repo_env + ")", file=sys.stderr)
        sys.exit(1)
    print("no errors found")
    sys.exit(0)
if "snapshots" in words:
    print(json.dumps([{"group_key": {"hostname": "thinkpad"},
                       "snapshots": [{"id": i, "time": "2026-11-18T00:00:00Z", "tree": "00" * 32} for i in ids]}]))
    sys.exit(0)
sys.exit(2)
"""


# sudo, faked on the "source host": logs its argv; FAKE_SUDO_REFUSE: "a
# password is required"; else root's reads are played by FAKE_SUDO_GRANT
# ({path: [mode while it runs, mode after]}), the command run in between.
FAKE_SUDO = r"""#!/usr/bin/env python3
import json, os, subprocess, sys
open(os.environ["FAKE_SUDO_LOG"], "a").write(" ".join(sys.argv[1:]) + "\n")
args = sys.argv[1:]
assert args[0] == "-n", args
if os.environ.get("FAKE_SUDO_REFUSE"):
    print("sudo: a password is required", file=sys.stderr)
    sys.exit(1)
grant = json.loads(os.environ.get("FAKE_SUDO_GRANT") or "{}")
for p, (during, _) in grant.items():
    os.chmod(p, during)
try:
    rc = subprocess.call(args[1:])
finally:
    for p, (_, after) in grant.items():
        os.chmod(p, after)
sys.exit(rc)
"""


def h(b):
    return hashlib.sha256(b).hexdigest()


def load_import():
    """bs1-import-library as a module (a new one each call)."""
    from importlib.machinery import SourceFileLoader
    import importlib.util
    spec = importlib.util.spec_from_loader("bs1_import", SourceFileLoader("bs1_import", str(IMPORT)))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="bs1imp."))
        self.addCleanup(lambda: __import__("shutil").rmtree(self.tmp, ignore_errors=True))
        self.store = Store()
        self.addCleanup(self.store.close)
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        (self.bin / "ssh").write_text(FAKE_SSH)
        (self.bin / "ssh").chmod(0o755)
        (self.bin / "sudo").write_text(FAKE_SUDO)
        (self.bin / "sudo").chmod(0o755)
        self.rustic = self.tmp / "rustic-bko"
        self.rustic.write_text(FAKE_RUSTIC)
        self.rustic.chmod(0o755)
        self.src = self.tmp / "src"
        (self.src / "runs").mkdir(parents=True)
        (self.src / "keys").mkdir()
        (self.src / "keys" / "disk-passphrase").write_bytes(b"mybig512-pass")
        self.keys = self.tmp / "keys"
        self.keys.mkdir(mode=0o700)
        (self.keys / "rest-password").write_text(PW)
        self.saved = self.tmp / "saved"
        self.rows = []
        self.add_run("arch-20261118-180236", "lib-arch")
        self.add_run("fedora-45-20261120-053419", "lib-fedora45", luks=True)

    def add_run(self, run, rid, luks=False, serial=SERIAL, import_="copy"):
        d = self.src / "runs" / run
        repo = d / "repo"
        for t in ("keys", "snapshots", "index", "data/ab", "data/cd", "locks"):
            (repo / t).mkdir(parents=True)
        (repo / "config").write_bytes(b"config of " + run.encode())
        for t, content in (("keys", b"key"), ("snapshots", b"snap1"), ("snapshots", b"snap2"),
                           ("index", b"idx"), ("data/ab", b"pack-a" * 1000), ("data/cd", b"pack-c")):
            content = content + run.encode()
            (repo / t / h(content)).write_bytes(content)
        layout = {"disks": [{"serial": serial, "dev": "/dev/nvme0n1"}], "storage": {}}
        if luks:
            hdr = b"LUKS-header" * 10
            (d / "luks-header-0.img").write_bytes(hdr)
            layout["storage"]["luks_headers"] = [{"file": "luks-header-0.img", "sha256": h(hdr)}]
        lj = json.dumps(layout).encode()
        (d / "layout.json").write_bytes(lj)
        (d / "PHASE1_OK").write_text(h(lj) + "\n")
        (d / "repo-password").write_text("repo-pw-" + run)
        (d / "baseline").mkdir()
        (d / "baseline" / "manifest.tsv").write_text("path\tmode\n/etc\t0755\n")
        (d / "baseline" / "unlock.txt").write_text("drive\n")
        (d / "phase1.log").write_text("phase 1 passed\n")
        for x in ("restores/r1", "rawpart-stage", "rawvol-stage"):
            (d / x).mkdir(parents=True)
            (d / x / "big").write_text("not in the record")
        self.rows.append({"id": rid, "kind": "library", "run": run, "origin_serial": serial, "import": import_,
                          "lane": "a100"})
        return d

    def write_rows(self):
        p = self.tmp / "rows.json"
        p.write_text(json.dumps({"schema": 1, "lanes": {}, "rows": self.rows +
                                 [{"id": "bs-alma", "kind": "bootstrap"}]}))
        return p

    def run_import(self, *extra, env=None, rest=None, source=None, rustic=True):
        e = dict(os.environ)
        e.update({"PATH": "%s:%s" % (self.bin, e["PATH"]), "BS1_KEYS": str(self.keys),
                  "BS1_RUNS_DIR": str(self.saved), "FAKE_SSH_LOG": str(self.tmp / "ssh.log"),
                  "FAKE_RUSTIC_LOG": str(self.tmp / "rustic.log"), "FAKE_SUDO_LOG": str(self.tmp / "sudo.log")})
        e.pop("BS1_SAVE_LIMIT", None)
        e.update(env or {})
        argv = [str(IMPORT), "--rows", str(self.write_rows()),
                "--source", source or "fake@src:%s" % self.src,
                "--rest", rest or "rest:http://%s@127.0.0.1:%d/bs1" % (USER, self.store.port),
                ] + (["--rustic", str(self.rustic)] if rustic else []) + list(extra)
        r = subprocess.run(argv, env=e, capture_output=True, text=True, timeout=120)
        self.assertNotIn(PW, r.stdout + r.stderr)
        self.assertNotIn("s3cret", r.stdout + r.stderr)
        if (self.tmp / "ssh.log").exists():
            self.assertNotIn("s3cret", (self.tmp / "ssh.log").read_text())
        return r

    def posts(self):
        return [p for m, p in self.store.log if m == "POST"]

    def repo_files(self, run):
        repo = self.src / "runs" / run / "repo"
        got = {"/bs1/%s/config" % run: (repo / "config").read_bytes()}
        for t in ("keys", "snapshots", "index", "data"):
            for p in (repo / t).rglob("*"):
                if p.is_file():
                    got["/bs1/%s/%s/%s" % (run, t, p.name)] = p.read_bytes()
        return got


class Import(Base):
    def test_full_import_and_record(self):
        r = self.run_import()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY done=2 failed=0", r.stdout)
        for run in ("arch-20261118-180236", "fedora-45-20261120-053419"):
            want = self.repo_files(run)
            got = {k: v for k, v in self.store.files.items() if k.startswith("/bs1/%s/" % run)}
            self.assertEqual(got, want, "byte for byte, no locks")
            run_posts = [p for p in self.posts() if p.startswith("/bs1/%s/" % run)]
            self.assertEqual(run_posts[0], "/bs1/%s/?create=true" % run)
            self.assertEqual(run_posts[-1], "/bs1/%s/config" % run, "config last")
            rec = self.saved / SERIAL / run
            self.assertEqual((rec / "repo-url").read_text(),
                             "rest:http://bs1@127.0.0.1:%d/bs1/%s\n" % (self.store.port, run))
            for x in ("repo", "restores", "rawpart-stage", "rawvol-stage"):
                self.assertFalse((rec / x).exists(), x)
            self.assertTrue((rec / "baseline" / "manifest.tsv").is_file())
            self.assertEqual((rec / "repo-password").read_text(), "repo-pw-" + run)
            meta = json.loads((rec / "bs1all-import.json").read_text())
            self.assertEqual(meta["drive_label"], "mybig512")
            self.assertEqual(meta["check"], "structure")
            self.assertEqual(meta["repo_url"], (rec / "repo-url").read_text().strip())
            self.assertEqual(meta["config_sha256"], h(want["/bs1/%s/config" % run]))
            self.assertEqual(meta["files"], len(want))
            self.assertEqual(meta["bytes"], sum(len(v) for v in want.values()))
            self.assertEqual(len(meta["snapshots"]), 2)
            for p in [rec] + list(rec.rglob("*")):
                mode = stat.S_IMODE(p.stat().st_mode)
                self.assertEqual(mode, 0o700 if p.is_dir() else 0o600, p)
        self.assertEqual(stat.S_IMODE((self.saved / SERIAL).stat().st_mode), 0o700)
        self.assertTrue((self.saved / SERIAL / "fedora-45-20261120-053419" / "luks-header-0.img").is_file())
        pp = self.keys / "mybig512-disk-passphrase"
        self.assertEqual(pp.read_bytes(), b"mybig512-pass")
        self.assertEqual(stat.S_IMODE(pp.stat().st_mode), 0o600)
        self.assertNotIn("mybig512-pass", r.stdout + r.stderr)
        self.assertFalse([m for m, _ in self.store.log if m == "DELETE"])
        path_re = re.compile(r"^/bs1/(config|(arch-20261118-180236|fedora-45-20261120-053419)/"
                             r"(\?create=true|config|(data|index|snapshots|keys)/([0-9a-f]{64})?))$")
        for m, p in self.store.log:
            self.assertRegex(p, path_re)
        # The rustic-bko lines: check on the copy (RUSTIC_REPOSITORY), snapshots of both.
        calls = [json.loads(x) for x in (self.tmp / "rustic.log").read_text().splitlines()]
        self.assertIn("--no-cache", calls[0])
        self.assertIn("check", calls[0])
        self.assertTrue(any("-r" in c for c in calls))
        # Nothing left on the "source host" beyond what was there.
        self.assertFalse(list(self.src.rglob("*.tmp")))

    def test_rerun_is_idempotent(self):
        self.assertEqual(self.run_import().returncode, 0)
        n = len(self.posts())
        (self.tmp / "rustic.log").unlink()
        r = self.run_import()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(len(self.posts()), n, "nothing sent again")
        self.assertIn("record=same", r.stdout)
        self.assertIn("not checked again", r.stderr)
        self.assertFalse((self.tmp / "rustic.log").exists())
        # A stronger check is run again.
        r = self.run_import("--check", "read-data")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        calls = [json.loads(x) for x in (self.tmp / "rustic.log").read_text().splitlines()]
        self.assertTrue(any("--read-data" in c for c in calls))

    def test_stronger_check_updates_the_record(self):
        run = "arch-20261118-180236"
        self.assertEqual(self.run_import("--only", run).returncode, 0)
        meta_p = self.saved / SERIAL / run / "bs1all-import.json"
        self.assertEqual(json.loads(meta_p.read_text())["check"], "structure")
        r = self.run_import("--only", run, "--check", "read-data")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("check=read-data record=updated", r.stdout)
        self.assertEqual(json.loads(meta_p.read_text())["check"], "read-data")
        self.assertEqual(stat.S_IMODE(meta_p.stat().st_mode), 0o600)
        self.assertFalse([n for n in os.listdir(meta_p.parent) if n.startswith(".")])
        # The next read-data rerun reads the record and checks nothing again.
        (self.tmp / "rustic.log").unlink()
        r = self.run_import("--only", run, "--check", "read-data")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("not checked again", r.stderr)
        self.assertIn("record=same", r.stdout)
        self.assertFalse((self.tmp / "rustic.log").exists())

    def test_storage_null_fails_that_run_only(self):
        d = self.src / "runs" / "arch-20261118-180236"
        lj = json.dumps({"disks": [{"serial": SERIAL}], "storage": None}).encode()
        (d / "layout.json").write_bytes(lj)
        (d / "PHASE1_OK").write_text(h(lj) + "\n")
        r = self.run_import()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("IMPORT arch-20261118-180236 FAIL record:", r.stdout)
        self.assertIn("isn't usable", r.stdout)
        self.assertIn("IMPORT fedora-45-20261120-053419 OK", r.stdout)
        self.assertIn("SUMMARY done=1 failed=1", r.stdout)
        self.assertNotIn("Traceback", r.stderr)

    def test_row_without_serial_fails_that_run_only(self):
        del self.rows[0]["origin_serial"]
        r = self.run_import()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("IMPORT arch-20261118-180236 FAIL", r.stdout)
        self.assertIn("SUMMARY done=1 failed=1", r.stdout)
        self.assertNotIn("Traceback", r.stderr)

    def test_os_error_fails_the_run_not_the_import(self):
        self.saved.mkdir(mode=0o700)
        (self.saved / SERIAL).write_text("a file where the serial's dir goes")
        r = self.run_import()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(r.stdout.count("FAIL internal: "), 2, r.stdout)
        self.assertIn("SUMMARY done=0 failed=2", r.stdout)
        self.assertNotIn("Traceback", r.stderr)

    def test_resume_partial_copy(self):
        run = "arch-20261118-180236"
        want = self.repo_files(run)
        self.store.repos.add("/bs1/" + run)
        part = {k: v for k, v in want.items() if "/data/" in k}
        self.store.files.update(part)
        r = self.run_import("--only", "lib-arch")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = {k: v for k, v in self.store.files.items() if k.startswith("/bs1/%s/" % run)}
        self.assertEqual(got, want)
        sent = [p for p in self.posts() if "/data/" in p]
        self.assertEqual(sent, [], "files there of the right size skipped")
        self.assertIn("uploaded=%d/" % (len(want) - len(part)), r.stdout)

    def test_wrong_size_refuses_before_sending(self):
        run = "arch-20261118-180236"
        want = self.repo_files(run)
        self.store.repos.add("/bs1/" + run)
        k = next(k for k in want if "/index/" in k)
        self.store.files[k] = b"short"
        r = self.run_import()
        self.assertEqual(r.returncode, 1)
        self.assertIn("IMPORT %s FAIL refused:" % run, r.stdout)
        self.assertIn("another size", r.stdout)
        self.assertFalse([p for p in self.posts() if p.startswith("/bs1/%s/" % run)], "nothing sent")
        self.assertFalse((self.saved / SERIAL / run).exists())
        self.assertIn("IMPORT fedora-45-20261120-053419 OK", r.stdout, "the other run goes on")

    def test_different_config_refused(self):
        run = "arch-20261118-180236"
        self.store.repos.add("/bs1/" + run)
        self.store.files["/bs1/%s/config" % run] = b"someone else's"
        r = self.run_import()
        self.assertEqual(r.returncode, 1)
        self.assertIn("a different repository is there", r.stdout)
        self.assertFalse([p for p in self.posts() if p.startswith("/bs1/%s/" % run)])
        self.assertEqual(self.store.files["/bs1/%s/config" % run], b"someone else's")

    def test_source_checks(self):
        bad = self.add_run("devuan-6-20261118-134117", "lib-devuan")
        (bad / "PHASE1_OK").write_text("0" * 64)
        noserial = self.add_run("kali-2026.3-20261121-132446", "lib-kali", serial="OTHER")
        self.rows[-1]["origin_serial"] = SERIAL
        self.rows.append({"id": "lib-gone", "kind": "library", "run": "gone-20261101-000000",
                          "origin_serial": SERIAL, "import": "copy"})
        nourl = self.add_run("pop-24.04-20261120-021008", "lib-pop")
        (nourl / "repo-url").write_text("rest:http://bs1@x/bs1/pop\n")
        r = self.run_import()
        self.assertEqual(r.returncode, 1)
        self.assertIn("IMPORT devuan-6-20261118-134117 FAIL source: its layout.json is not the one PHASE1_OK names",
                      r.stdout)
        self.assertIn("IMPORT kali-2026.3-20261121-132446 FAIL source: origin_serial", r.stdout)
        self.assertIn("IMPORT gone-20261101-000000 FAIL source: no runs/gone-20261101-000000", r.stdout)
        self.assertIn("IMPORT pop-24.04-20261120-021008 FAIL source: it has a repo-url", r.stdout)
        self.assertIn("SUMMARY done=2 failed=4", r.stdout)
        self.assertTrue(noserial.exists())

    def test_check_failure_makes_no_record(self):
        r = self.run_import("--only", "arch-20261118-180236", env={"FAKE_RUSTIC_CHECK_FAIL": "1"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAIL check:", r.stdout)
        self.assertIn("***", r.stdout, "the password redacted from rustic-bko's error")
        self.assertFalse((self.saved / SERIAL / "arch-20261118-180236").exists())
        self.assertFalse(list((self.saved / SERIAL).glob(".partial.*")))

    def test_snapshot_ids_differ(self):
        run = "arch-20261118-180236"
        hide = sorted(os.listdir(self.src / "runs" / run / "repo" / "snapshots"))[0]
        r = self.run_import("--only", run, env={"FAKE_RUSTIC_HIDE": hide})
        self.assertEqual(r.returncode, 1)
        self.assertIn("the snapshots differ", r.stdout)

    def test_check_none_runs_no_rustic(self):
        r = self.run_import("--check", "none", "--rustic", "/nonexistent")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        meta = json.loads((self.saved / SERIAL / "arch-20261118-180236" / "bs1all-import.json").read_text())
        self.assertEqual(meta["check"], "none")

    def test_record_that_differs_goes_beside(self):
        run = "arch-20261118-180236"
        self.assertEqual(self.run_import("--only", run).returncode, 0)
        (self.src / "runs" / run / "phase1.log").write_text("changed\n")
        r = self.run_import("--only", run)
        self.assertEqual(r.returncode, 1)
        self.assertIn("is there already and differs", r.stdout)
        beside = list((self.saved / SERIAL).glob(run + ".differs-*"))
        self.assertEqual(len(beside), 1)
        self.assertEqual((self.saved / SERIAL / run / "phase1.log").read_text(), "phase 1 passed\n")

    def test_a_restores_record_is_no_difference(self):
        """save-run adds each restore's strict.txt to the record here
        (backshot1's save_run); the source's own restores aren't copied."""
        run, strict = "arch-20261118-180236", "restores/20261221-100000/strict.txt"
        self.assertEqual(self.run_import("--only", run).returncode, 0)
        rec = self.saved / SERIAL / run
        (rec / strict).parent.mkdir(parents=True)
        (rec / strict).write_text("differences: 0\n")
        r = self.run_import("--only", run)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((rec / strict).read_text(), "differences: 0\n")
        self.assertFalse(list((self.saved / SERIAL).glob(run + ".differs-*")))
        (rec / "baseline" / "restores").write_text("x")
        self.assertIn("is there already and differs", self.run_import("--only", run).stdout, "a baseline's own of that name still counts")

    def test_left_out_rule(self):
        run = "arch-20261118-180236"
        d = self.src / "runs" / run
        (d / "baseline" / "big.tsv").write_bytes(os.urandom(3 << 20))
        (d / "small-top").write_bytes(os.urandom(2 << 20))
        r = self.run_import("--only", run, env={"BS1_SAVE_LIMIT": "1"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        rec = self.saved / SERIAL / run
        self.assertFalse((rec / "baseline" / "big.tsv").exists())
        self.assertTrue((rec / "baseline" / "manifest.tsv").exists())
        self.assertTrue((rec / "small-top").exists(), "only baseline's big files are left out")
        self.assertEqual((rec / "backshot1-left-out").read_text(), "baseline files of 1 MiB or more\n")

    def test_passphrase_differs_refuses_everything(self):
        (self.keys / "mybig512-disk-passphrase").write_bytes(b"another")
        r = self.run_import()
        self.assertEqual(r.returncode, 1)
        self.assertIn("differs", r.stderr)
        self.assertFalse(self.posts())
        self.assertEqual((self.keys / "mybig512-disk-passphrase").read_bytes(), b"another")

    def test_passphrase_missing_fails_but_imports(self):
        (self.src / "keys" / "disk-passphrase").unlink()
        r = self.run_import()
        self.assertEqual(r.returncode, 1)
        self.assertIn("SUMMARY done=2 failed=0 passphrase=missing", r.stdout)


class Unreachable(Base):
    def test_source_dir_missing(self):
        r = self.run_import(source="fake@src:%s/nope" % self.src)
        self.assertEqual(r.returncode, 3)
        self.assertFalse(self.store.log)

    def test_store_unreachable(self):
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
        s.close()
        r = self.run_import(rest="rest:http://bs1@127.0.0.1:%d/bs1" % port)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertFalse(self.saved.joinpath(SERIAL).exists())

    def test_login_refused(self):
        (self.keys / "rest-password").write_text("wrong")
        r = self.run_import()
        self.assertEqual(r.returncode, 3)
        self.assertIn("refused the login", r.stderr)

    def test_no_password_file(self):
        (self.keys / "rest-password").unlink()
        r = self.run_import()
        self.assertEqual(r.returncode, 3)
        self.assertFalse(self.store.log)


class DryRun(Base):
    def snapshot(self):
        return sorted(str(p) for p in self.tmp.rglob("*") if p.name not in ("ssh.log", "rows.json"))

    def test_dry_run_writes_nothing(self):
        run = "arch-20261118-180236"
        self.store.repos.add("/bs1/" + run)
        self.store.files.update({k: v for k, v in self.repo_files(run).items() if "/data/" in k})
        before = self.snapshot()
        r = self.run_import("--dry-run")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.snapshot(), before)
        self.assertFalse(self.posts())
        self.assertFalse([m for m, _ in self.store.log if m not in ("GET", "HEAD")])
        self.assertIn("RUN %s row=lib-arch serial=%s" % (run, SERIAL), r.stdout)
        self.assertIn("store=absent upload=", r.stdout)
        self.assertRegex(r.stdout, r"RUN arch-20261118-180236 .* store=absent upload=5/")
        self.assertIn("SUMMARY runs=2 found=2 missing=0 refused=0", r.stdout)
        self.assertIn("SUMMARY-PASSPHRASE would-copy", r.stdout)
        self.assertFalse((self.keys / "mybig512-disk-passphrase").exists())

    def test_dry_run_without_password_reads_the_source(self):
        (self.keys / "rest-password").unlink()
        self.rows.append({"id": "lib-gone", "kind": "library", "run": "gone-20261101-000000",
                          "origin_serial": SERIAL, "import": "copy"})
        r = self.run_import("--dry-run")
        self.assertEqual(r.returncode, 1)
        self.assertIn("RUN gone-20261101-000000 row=lib-gone MISSING", r.stdout)
        self.assertIn("store=not-read", r.stdout)
        self.assertIn("SUMMARY runs=3 found=2 missing=1 refused=0", r.stdout)
        self.assertFalse(self.store.log)

    def test_dry_run_different_config(self):
        run = "arch-20261118-180236"
        self.store.repos.add("/bs1/" + run)
        self.store.files["/bs1/%s/config" % run] = b"other"
        r = self.run_import("--dry-run")
        self.assertEqual(r.returncode, 1)
        self.assertIn("store=different REFUSED", r.stdout)


class RootOnlySource(Base):
    """mybig512 as Chopin mounts it: keys/ root's 0700, every repo-password root's 0600.  The ssh user
    reads them only through sudo -n (--sudo auto), played here by a fake sudo that opens them up for
    the time of its command."""

    RUNS = ("arch-20261118-180236", "fedora-45-20261120-053419")

    def root_only(self, keys=True, runs=RUNS):
        grant = {}
        if keys:
            grant[str(self.src / "keys")] = [0o700, 0o000]
        for run in runs:
            grant[str(self.src / "runs" / run / "repo-password")] = [0o600, 0o000]
        for p, (_, after) in grant.items():
            os.chmod(p, after)
        self.addCleanup(lambda: [os.chmod(p, during) for p, (during, _) in grant.items()])
        return {"FAKE_SUDO_GRANT": json.dumps(grant)}

    def sudo_log(self):
        p = self.tmp / "sudo.log"
        return p.read_text().splitlines() if p.exists() else []

    def test_read_through_sudo(self):
        r = self.run_import(env=self.root_only())
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY done=2 failed=0 passphrase=copied", r.stdout)
        self.assertIn("read through sudo -n on fake@src", r.stderr)
        log = self.sudo_log()
        self.assertEqual(log[0], "-n true")
        self.assertTrue(any(l.startswith("-n cat -- ") and l.endswith("/keys/disk-passphrase") for l in log))
        words = [l.split('{"__name__":"__main__"})', 1)[1].split()[0] for l in log if l.startswith("-n python3 -c ")]
        for w in ("inspect", "upload", "check", "record"):
            self.assertIn(w, words)
        self.assertEqual((self.keys / "mybig512-disk-passphrase").read_bytes(), b"mybig512-pass")
        for run in self.RUNS:
            self.assertEqual((self.saved / SERIAL / run / "repo-password").read_text(), "repo-pw-" + run)
        self.assertNotIn("s3cret", "\n".join(log))

    def test_readable_source_needs_no_sudo(self):
        r = self.run_import()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.sudo_log(), [])

    def test_sudo_refused_fails_the_unreadable_runs(self):
        env = self.root_only(keys=False, runs=self.RUNS[:1])
        env["FAKE_SUDO_REFUSE"] = "1"
        r = self.run_import(env=env)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("sudo -n is refused there", r.stderr)
        self.assertRegex(r.stdout, r"IMPORT arch-20261118-180236 FAIL source: 1 of its files aren't readable by \S+ "
                                   r"here, e\.g\. repo-password")
        self.assertIn("IMPORT fedora-45-20261120-053419 OK", r.stdout)
        self.assertIn("passphrase=copied", r.stdout)
        self.assertEqual(self.sudo_log(), ["-n true"])
        self.assertFalse([p for p in self.posts() if "/arch-" in p], "nothing sent for the run it can't read")

    def test_sudo_refused_keys_unreadable(self):
        env = self.root_only(runs=())
        env["FAKE_SUDO_REFUSE"] = "1"
        r = self.run_import(env=env)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("SUMMARY done=2 failed=0 passphrase=unreadable", r.stdout)
        self.assertIn("keys/disk-passphrase isn't readable", r.stderr)
        self.assertFalse((self.keys / "mybig512-disk-passphrase").exists())

    def test_sudo_no_never_asks(self):
        r = self.run_import("--sudo", "no", "--dry-run", env=self.root_only())
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(self.sudo_log(), [])
        self.assertIn("SUMMARY runs=2 found=0 missing=0 refused=2", r.stdout)
        self.assertIn("SUMMARY-PASSPHRASE unreadable", r.stdout)

    def test_sudo_yes_always(self):
        r = self.run_import("--sudo", "yes", "--dry-run")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        log = self.sudo_log()
        self.assertTrue(log and all(l.startswith("-n ") for l in log))
        self.assertNotIn("-n true", log)

    def test_dry_run_through_sudo_writes_nothing(self):
        env = self.root_only()
        r = self.run_import("--dry-run", env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY runs=2 found=2 missing=0 refused=0", r.stdout)
        self.assertIn("SUMMARY-PASSPHRASE would-copy", r.stdout)
        self.assertFalse(self.posts())
        self.assertFalse(self.saved.exists())
        self.assertFalse((self.keys / "mybig512-disk-passphrase").exists())

    def test_home_is_the_ssh_users_under_sudo(self):
        """--rustic ~/...: $HOME expanded by the login shell before sudo, never root's."""
        mod = load_import()
        src = mod.Source("someone-else@src.example:/media/backshot1")
        self.assertNotIn("sudo", src.cmd("check", "/d", "~/backotter-work/bko-bin/linux/rustic-bko"))
        src.sudo = True
        c = src.cmd("check", "/d", "~/backotter-work/bko-bin/linux/rustic-bko", "it's")
        self.assertTrue(c.startswith("sudo -n python3 -c "), c)
        self.assertIn(' "$HOME"/backotter-work/bko-bin/linux/rustic-bko ', c)
        self.assertTrue(c.endswith(" 'it'\"'\"'s'"), c)
        self.assertEqual(mod.DEFAULT_SOURCE, "m@bigfoot.local:/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1")


class LocalSource(Base):
    """The source on the controller itself (Bigfoot holds mybig512's copy and has no ssh to itself):
    the same commands run here with sh -c, sudo -n and "$HOME" as over ssh, and ssh never runs."""

    def test_this_host(self):
        from unittest import mock
        mod = load_import()
        host = mock.patch.object(mod.socket, "gethostname", return_value="Bigfoot")
        host.start()
        self.addCleanup(host.stop)
        user = mock.patch.object(mod.getpass, "getuser", return_value="m")
        user.start()
        self.addCleanup(user.stop)
        self.assertTrue(mod.Source(mod.DEFAULT_SOURCE).local)
        self.assertEqual(mod.Source(mod.DEFAULT_SOURCE).dir,
                         "/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1")
        for spec in ("bigfoot:/d", "m@bigfoot:/d", "localhost:/d", "m@localhost:/d", "/d"):
            self.assertTrue(mod.Source(spec).local, spec)
        for spec in ("root@bigfoot.local:/d", "m@chopin.local:/d", "fake@src:/d", "bigfoot2.local:/d"):
            self.assertFalse(mod.Source(spec).local, spec)
        src = mod.Source("/d")
        self.assertEqual(src.argv("true"), ["sh", "-c", "true"])
        mod.socket.gethostname.return_value = "Mac.lan"
        self.assertFalse(mod.Source(mod.DEFAULT_SOURCE).local)
        self.assertEqual(mod.Source(mod.DEFAULT_SOURCE).argv("true")[-2:], ["m@bigfoot.local", "true"])

    def test_full_import_here(self):
        r = self.run_import(source=str(self.src))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY done=2 failed=0 passphrase=copied", r.stdout)
        self.assertFalse((self.tmp / "ssh.log").exists(), "no ssh for a source here")
        meta = json.loads((self.saved / SERIAL / "arch-20261118-180236" / "bs1all-import.json").read_text())
        self.assertEqual(meta["source"], "localhost:%s/runs/arch-20261118-180236" % self.src)

    def test_root_only_here_through_sudo(self):
        grant = {str(self.src / "keys"): [0o700, 0o000]}
        for run in RootOnlySource.RUNS:
            grant[str(self.src / "runs" / run / "repo-password")] = [0o600, 0o000]
        for p, (_, after) in grant.items():
            os.chmod(p, after)
        self.addCleanup(lambda: [os.chmod(p, during) for p, (during, _) in grant.items()])
        r = self.run_import("--dry-run", source=str(self.src), env={"FAKE_SUDO_GRANT": json.dumps(grant)})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY runs=2 found=2 missing=0 refused=0", r.stdout)
        self.assertIn("SUMMARY-PASSPHRASE would-copy", r.stdout)
        log = (self.tmp / "sudo.log").read_text().splitlines()
        self.assertEqual(log[0], "-n true")
        self.assertFalse((self.tmp / "ssh.log").exists())
        self.assertFalse(self.posts())
        self.assertFalse(self.saved.exists())

    def test_default_rustic_by_the_source_machine(self):
        """No --rustic: bko-bin/linux/ on x86_64, linux-arm64/ on arm64 (Bigfoot), in the source user's home."""
        mod = load_import()
        self.assertEqual(mod.RUSTIC_BY_MACHINE["aarch64"], "~/backotter-work/bko-bin/linux-arm64/rustic-bko")
        self.assertEqual(mod.DEFAULT_RUSTIC, "~/backotter-work/bko-bin/linux/rustic-bko")
        want = mod.RUSTIC_BY_MACHINE.get(os.uname().machine, mod.DEFAULT_RUSTIC)
        home = self.tmp / "home"
        exe = home / want[2:]
        exe.parent.mkdir(parents=True)
        exe.write_text(FAKE_RUSTIC)
        exe.chmod(0o755)
        r = self.run_import(source=str(self.src), rustic=False, env={"HOME": str(home)})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY done=2 failed=0", r.stdout)
        self.assertTrue((self.tmp / "rustic.log").read_text())


class Usage(Base):
    def test_only_and_rows(self):
        self.rows.append({"id": "lib-kaos-x13", "kind": "library", "run": "kaos-20261213-162117",
                          "origin_serial": "X", "import": "none"})
        self.assertEqual(self.run_import("--only", "lib-nothing").returncode, 2)
        self.assertEqual(self.run_import("--only", "lib-kaos-x13").returncode, 2)
        self.assertEqual(self.run_import("--check", "deep").returncode, 2)
        self.assertEqual(self.run_import(rest="rest:http://127.0.0.1/bs1").returncode, 2)
        self.assertEqual(self.run_import(source="nocolon").returncode, 2)
        r = self.run_import("--only", "fedora-45-20261120-053419", "--dry-run")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SUMMARY runs=1", r.stdout)

    def test_default_rest_is_a100s(self):
        src = IMPORT.read_text()
        self.assertIn('conf_value(os.path.join(BS1, "a100.conf"), "BACKUP_REPO")', src)
        self.assertIn('DEFAULT_SOURCE = "' + "m@bigfoot.local:/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1" + '"', src)

    def test_repo_rows_parse(self):
        """The committed rows.json's copy rows all pass load_rows."""
        r = subprocess.run([str(IMPORT), "--only", "lib-arch", "--source", "fake@src:/nonexistent-dir",
                            "--dry-run"], env=dict(os.environ, PATH="%s:%s" % (self.bin, os.environ["PATH"]),
                                                   BS1_KEYS=str(self.tmp / "nokeys"),
                                                   FAKE_SSH_LOG=str(self.tmp / "ssh.log")),
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 3, r.stderr)


class RestUpload(Base):
    """rest-upload alone: bad names refused; the bytes it is sent as by the importer run as a script."""

    def test_bad_name_refused(self):
        run = "arch-20261118-180236"
        (self.src / "runs" / run / "repo" / "index" / "notahash").write_bytes(b"x")
        r = subprocess.run(["python3", str(UPLOAD), "upload", str(self.src), run,
                            "rest:http://bs1@127.0.0.1:%d/bs1" % self.store.port],
                           input=PW + "\n", capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 1)
        self.assertIn("not a repository file's name", r.stderr)
        self.assertFalse(self.posts())

    def test_bad_run_name(self):
        r = subprocess.run(["python3", str(UPLOAD), "probe", str(self.src), "../x",
                            "rest:http://bs1@127.0.0.1:%d/bs1" % self.store.port],
                           input=PW + "\n", capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't a run's name", r.stderr)

    def test_v1_list_falls_back_to_head(self):
        run = "arch-20261118-180236"
        self.store.repos.add("/bs1/" + run)
        self.store.files.update({k: v for k, v in self.repo_files(run).items() if "/keys/" in k})
        code = ("import importlib.util,json\n"
                "from importlib.machinery import SourceFileLoader\n"
                "ld=SourceFileLoader('ru',%r)\n"
                "m=importlib.util.module_from_spec(importlib.util.spec_from_loader('ru',ld))\n"
                "ld.exec_module(m)\n"
                "r=m.Rest('rest:http://bs1@127.0.0.1:%d/bs1',%r)\n"
                "r.request=(lambda orig: (lambda meth,path,data=None,headers=(),timeout=120:"
                " orig(meth,path,data,tuple(x for x in headers if x[0]!='Accept'),timeout)))(r.request)\n"
                "print(json.dumps(r.listing(%r,'keys')))\n") % (str(UPLOAD), self.store.port, PW, run)
        r = subprocess.run(["python3", "-c", code], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual(len(got), 1)
        self.assertTrue(any(m == "HEAD" for m, _ in self.store.log))


if __name__ == "__main__":
    unittest.main()
