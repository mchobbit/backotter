"""The two halves together (docs/design/ui.md, "Development and tests", 4):
a real `bko-rescue --ui=pipe --dry-run`, built from this tree, against
testvm/rescue's fake bko-holt and fake rustic-bko on the app-rec-dry
scenario (app-test.py's test_restore_dry_run: debian13-stack's recorded
disks), driven through the whole flow from Machine to the Done screen and
out.

    BKO_RESCUE=PATH/TO/bko-rescue [BKO_RESCUE_GUI_SHOTS=DIR] \\
        python3 -m unittest -v tests.test_real_rescue

(check.sh's `real` step; flow-test.sh builds bko-rescue on a farm host and
runs it.)  Two runs:

- Wire: protocol.py alone plays the GUI's side (no Qt), so a mismatch of
  the halves shows as a protocol fault, apart from the QML.
- Gui: the offscreen GUI (software backend) with bko-rescue as its child,
  driven by keys as a person would (harness.Gui), a screenshot of every
  dialog it reaches in BKO_RESCUE_GUI_SHOTS (with an index.html).  The
  screenshots hold no secret: the password and passphrase fields draw
  dots, and the fakes' Review rows are sizes and names.

Both check: the handshake; the dialogs in order, by title; the dry-run
banner in every dialog's chrome; the fake's log (BKO_HOLT_NO_COMMIT=1 on
every bko-holt call, every call passing the fake's checks of the password
and key files: 0600 in a 0700 dir, not in argv or the environment; each
removed by the end; no --commit); neither secret in bko-rescue's stderr
nor in anything the GUI logged; the session's directory gone; and the
exit code and bye.  Skipped when BKO_RESCUE isn't set.
"""

import html
import json
import os
import platform
import select
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))
from bko_rescue_gui import protocol  # noqa: E402

TREE = HERE.parent.parent
FAKES = TREE / "testvm" / "rescue"
BIN = os.environ.get("BKO_RESCUE", "")
SHOTS = os.environ.get("BKO_RESCUE_GUI_SHOTS", "")
PASSWORD = "correct horse"
PASSPHRASE = "for md1"
BANNER = "DRY RUN: nothing will be written"
SCENARIO = "app-rec-dry"
# What bko-rescue's hello says `os` is (rescue/src/term/ffi.rs's OS), by
# the platform this runs on.
OS = {"darwin": "macos", "sunos": "illumos"}.get(platform.system().lower(), platform.system().lower())

# The flow, by the dialogs that wait for a person (progress ones come
# and go between them): (type, title).
FLOW = [
    ("radio", "Which machine is this?"),
    ("password", "The backup password"),
    ("radio", "Which backup?"),
    ("menu", "Where each disk goes"),
    ("passphrase", "Passphrase 1 of 1"),
    ("review", "Ready to restore"),
    ("message", "The dry run of lovelace is done"),
    ("view", None),
    ("message", "The dry run of lovelace is done"),
]


class Run:
    """One bko-rescue on the fakes: its own directory, environment, args."""

    def __init__(self, name):
        base = os.environ.get("TMPDIR") or None
        self.dir = Path(tempfile.mkdtemp(prefix="rescue-gui-real-%s-" % name, dir=base))
        os.chmod(self.dir, 0o700)
        self.run_dir = self.dir / "run"
        self.log = self.dir / "fake.log"
        holt_run = self.dir / "holt-run"
        holt_run.mkdir(mode=0o700)
        # The fakes' `#!/usr/bin/env python3` finds this Python, first on
        # the PATH below: the BSDs' packaged Python is python3.12 and the
        # like in /usr/local/bin, with no python3 on /usr/bin:/bin.
        py_bin = self.dir / "python-bin"
        py_bin.mkdir(mode=0o700)
        (py_bin / "python3").write_text("#!/bin/sh\nexec %s \"$@\"\n" % shlex.quote(sys.executable), encoding="utf-8")
        os.chmod(py_bin / "python3", 0o700)
        self.env = {
            "LANG": "C.UTF-8",
            "BKO_RESCUE_RUN_DIR": str(self.run_dir),
            "FAKE_BKO_HOLT_SCENARIO": str(FAKES / "scenarios" / SCENARIO),
            "FAKE_BKO_RUSTIC_SCENARIO": str(FAKES / "rustic" / "lovelace"),
            "FAKE_BKO_HOLT_LOG": str(self.log),
            "FAKE_BKO_HOLT_REMOVE_SECS": "120",
            "FAKE_BKO_HOLT_RUN_DIR": str(holt_run),
            # Calls answered in turn, as a recorded run's are.
            "FAKE_BKO_HOLT_STATE": str(self.dir / "state"),
            "BKO_RESCUE_ASSUME_REACHABLE": "1",
            # fake-ssh: an ssh-keyscan that finds no key; fake-bin: a mount
            # that refuses every mount, so the restore log stays in RAM.
            "PATH": ":".join([str(FAKES / "fake-ssh"), str(FAKES / "fake-bin"), str(py_bin), "/usr/bin", "/bin"]),
        }
        self.args = ["--dry-run", "--holt", str(FAKES / "fake-bko-holt"), "--rustic", str(FAKES / "fake-rustic-bko")]

    def calls(self):
        if not self.log.exists():
            return []
        return [json.loads(l) for l in self.log.read_text(encoding="utf-8").splitlines() if l.strip()]

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)


def check_after(t, run, stderr, logged):
    """What both runs check once bko-rescue has ended."""
    end = time.monotonic() + 5
    while True:
        ls = run.calls()
        keys = {k["path"] for l in ls if "argv" in l for k in l.get("keys", [])
                if l["argv"][:1] not in (["report-bug"], ["stick"], ["snapshot-layout"])}
        gone = {l["removed"] for l in ls if "removed" in l}
        if keys <= gone or time.monotonic() > end:
            break
        time.sleep(0.1)
    calls = [l for l in ls if "argv" in l]
    t.assertTrue(calls, "the fakes were called")
    t.assertEqual([(c["argv"][:2], c["checks"]) for c in calls if not c["ok"] or c["checks"]], [],
                  "every call passed the fake's checks")
    holt = [c for c in calls if c["argv"][:1] in (["load"], ["--version"], ["stick"])]
    t.assertTrue(holt and all(c["no_commit_env"] == "1" for c in holt), "BKO_HOLT_NO_COMMIT=1 on every bko-holt call")
    t.assertEqual([c["argv"][:2] for c in calls if "--commit" in c["argv"]], [], "no --commit")
    t.assertTrue(any("--password-file" in c["argv"] for c in calls), "rustic-bko given the password as a file")
    dry = [c for c in calls if c["argv"][:1] == ["load"] and c["argv"][3:5] == ["--through", "close"]]
    t.assertEqual(len(dry), 1, "one dry run --through close")
    t.assertEqual(sorted(keys - gone), [], "every key and password file removed")
    left = [n for n in os.listdir(run.run_dir) if n != "reports"] if run.run_dir.is_dir() else []
    t.assertEqual(left, [], "the session's directory removed")
    for s in (PASSWORD, PASSPHRASE):
        t.assertNotIn(s, stderr, "a secret in bko-rescue's stderr")
        t.assertNotIn(s, logged, "a secret in what the GUI logged")


def check_dialog(t, m):
    t.assertEqual(m["chrome"]["banner"], BANNER, "the dry-run banner on %s %r" % (m["type"], m["chrome"]["title"]))


@unittest.skipUnless(BIN, "BKO_RESCUE (a bko-rescue built from this tree) not set")
class Wire(unittest.TestCase):
    """protocol.py alone on the GUI's side."""

    def test_flow(self):
        run = Run("wire")
        self.addCleanup(run.close)
        env = dict(run.env)
        p = subprocess.Popen([BIN, "--ui=pipe"] + run.args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, env=env)
        self.addCleanup(p.stderr.close)
        self.addCleanup(p.stdout.close)
        self.addCleanup(lambda: p.poll() is None and (p.kill(), p.wait()))
        reader = protocol.LineReader()
        pending = []
        sent = []

        def next_msg(secs=30):
            end = time.monotonic() + secs
            while not pending:
                left = end - time.monotonic()
                self.assertGreater(left, 0, "bko-rescue said nothing for %d s" % secs)
                r, _, _ = select.select([p.stdout], [], [], left)
                if r:
                    data = os.read(p.stdout.fileno(), 65536)
                    self.assertTrue(data, "bko-rescue's stdout ended")
                    pending.extend(protocol.decode(l) for l in reader.feed(data))
            return pending.pop(0)

        def send(obj):
            sent.append(protocol.redact(obj))
            p.stdin.write(protocol.encode(obj))
            p.stdin.flush()

        hello = next_msg(10)
        protocol.check_hello(hello)
        self.assertEqual((hello["program"], hello["dry_run"], hello["os"]), ("bko-rescue", True, OS))
        send(protocol.hello())

        seen = []
        answers = [
            ("ok", {"pick": 0}),
            ("ok", {"secret": PASSWORD}),
            ("ok", {"pick": 0}),
            ("button", "OK"),
            ("ok", {"secrets": [PASSPHRASE, PASSPHRASE]}),
            ("ok", {"typed": ["12.9GBvdb", "12.9GBvdc"]}),
            ("button", "Show the commands"),
            ("back", {}),
            ("button", "Leave bko-rescue"),
        ]
        while answers:
            m = next_msg()
            t = m["type"]
            self.assertNotIn(t, ("error", "refused", "bye"), m)
            if t == "tick":
                continue
            check_dialog(self, m)
            if t == "progress":
                continue
            seen.append((t, m["chrome"]["title"] if t != "view" else None))
            kind, what = answers.pop(0)
            if kind == "button":
                b = [b for b in m["buttons"] + m.get("hidden", []) if b["label"] == what]
                self.assertEqual(len(b), 1, "a button %r on %r" % (what, m["chrome"]["title"]))
                send(protocol.button_answer(m, b[0], {}))
            else:
                send(protocol.answer(m, kind, what))
        bye = next_msg()
        self.assertEqual(seen, FLOW)
        self.assertEqual(bye["type"], "bye", bye)
        p.stdin.close()
        code = p.wait(15)
        stderr = p.stderr.read().decode("utf-8", "replace")
        self.assertEqual((bye.get("why"), bye.get("code"), code), ("done", 0, 0), stderr[-2000:])
        check_after(self, run, stderr, json.dumps(sent))


@unittest.skipUnless(BIN, "BKO_RESCUE (a bko-rescue built from this tree) not set")
class Gui(unittest.TestCase):
    """The offscreen GUI, driven by keys, bko-rescue as its child."""

    def test_flow(self):
        import harness
        from harness import Qt, QTimer
        K = Qt.Key

        run = Run("gui")
        self.addCleanup(run.close)
        shots = Path(SHOTS) if SHOTS else run.dir / "shots"
        shots.mkdir(parents=True, exist_ok=True)
        # What the GUI logs (--debug: every message, secrets as their
        # length) kept to be searched, and still shown.
        err = Tee(sys.stderr)
        real_stderr, sys.stderr = sys.stderr, err
        self.addCleanup(setattr, sys, "stderr", real_stderr)
        g = harness.Gui(size=(1024, 768), debug=True, rescue=(BIN, run.args, run.env))
        self.addCleanup(g.close)
        b = g.bridge
        dialogs = []      # every dialog message, in order
        shot = []         # (file, caption)
        shot_ids = set()

        files = {}        # key: file, for a shot taken again

        def grab(caption, key, again=False):
            """A shot of the window as drawn now, once per key (again: the
            key's file overwritten, so a progress dialog's last tick stays)."""
            if key in shot_ids and not again:
                return
            if key not in shot_ids:
                shot_ids.add(key)
                files[key] = "%02d-%s.png" % (len(shot) + 1, "".join(
                    c if c.isalnum() or c in "-_" else "-" for c in caption)[:60].strip("-"))
                shot.append((files[key], caption))
            g.win.grabWindow().save(str(shots / files[key]))

        def on_dialog():
            m = b.dialog
            if not m or (dialogs and dialogs[-1] is m):
                return
            dialogs.append(m)
            if m["type"] == "progress":
                # Gone by the time a wait sees it: a shot once it is drawn.
                QTimer.singleShot(120, lambda m=m: b.dialog is m and grab(
                    "id%d-progress-%s" % (m["id"], m["chrome"]["title"]), m["id"]))
        b.dialogChanged.connect(on_dialog)

        def on_tick():
            m, p = b.dialog, b.progress
            if m.get("type") == "progress" and not p.get("done") and p.get("text") != m.get("text"):
                QTimer.singleShot(30, lambda m=m: b.dialog is m and grab(
                    "id%d-progress-ticking" % m["id"], (m["id"], "ticks"), again=True))
        b.progressChanged.connect(on_tick)

        def at(t, title=None, ms=30000):
            """Wait for the next dialog of type t (and title), drawn, then shoot it."""
            try:
                harness.wait(lambda: b.view == "dialog" and b.dialog.get("type") == t and not b.busy
                             and (title is None or b.dialog["chrome"]["title"] == title) and g.loaded(),
                             ms, "%s %r" % (t, title))
            except AssertionError as e:
                # What it shows at the timeout, not when the wait began.
                raise AssertionError("%s (now %s %s %r)" % (e, b.view, b.dialog.get("type"),
                                                           b.dialog.get("chrome", {}).get("title"))) from None
            harness.pump(150)
            m = b.dialog
            grab("id%d-%s-%s" % (m["id"], t, m["chrome"]["title"] if t != "view" else "commands"), m["id"])
            return m

        m = at("radio", "Which machine is this?")
        # s: the app asks for a shell; the GUI has none and says so; Back
        # answers it, and the app runs again at the same step.
        g.key(K.Key_S, "s")
        harness.wait(lambda: b.view == "shell" and g.loaded(), 10000, "the shell notice")
        harness.pump(100)
        grab("shell-notice", "shell-notice")
        self.assertEqual(g.focus().property("text"), "Back")
        g.key(K.Key_Return)
        m2 = at("radio", "Which machine is this?")
        self.assertGreater(m2["id"], m["id"] + 1, "Machine again, after the shell's id")
        g.key(K.Key_Down)
        harness.pump(60)
        grab("machine-chosen", "machine-chosen")
        g.key(K.Key_Return)
        # Esc on the password is Back: Machine again, then on.
        at("password", "The backup password")
        g.key(K.Key_Escape)
        m3 = at("radio", "Which machine is this?")
        if m3["chosen"] != 0:
            g.key(K.Key_Down)
        g.key(K.Key_Return)
        at("password", "The backup password")
        g.type(PASSWORD)
        grab("password-typed", "password-typed")
        g.key(K.Key_Return)
        at("radio", "Which backup?")
        g.key(K.Key_Return)
        at("menu", "Where each disk goes")
        self.assertEqual(g.focus().property("text"), "OK", "the focus on OK (focus_button 0)")
        g.key(K.Key_Return)
        at("passphrase", "Passphrase 1 of 1")
        g.type(PASSPHRASE)
        g.key(K.Key_Return)
        g.type(PASSPHRASE)
        grab("passphrase-typed", "passphrase-typed")
        g.key(K.Key_Return)
        m = at("review", "Ready to restore")
        # A wrong row first: bko-rescue refuses, the dialog stays, the
        # fields keep what was typed.
        g.type("12.9GBvdx")
        g.key(K.Key_Return)
        g.type("12.9GBvdc")
        g.key(K.Key_Return)
        self.assertEqual(g.focus().property("text"), "Show what would happen", "after the last row, the OK button")
        g.key(K.Key_Return)
        harness.wait(lambda: b.notice and not b.busy, 10000, "the refusal")
        self.assertEqual(b.dialog["id"], m["id"], "a refusal keeps the dialog")
        self.assertEqual(b.notice, m["rows"][0]["wrong"])
        harness.pump(100)
        grab("review-refused", "review-refused")
        f0, f1 = g.find("serial0"), g.find("serial1")
        self.assertEqual((f0.property("text"), f1.property("text")), ("12.9GBvdx", "12.9GBvdc"),
                         "the fields keep what was typed")
        g.click(f0)   # the mouse: the focus in the first row
        self.assertIs(g.focus(), f0)
        g.key(K.Key_End)
        g.key(K.Key_Backspace)
        g.type("b")
        harness.pump(60)
        grab("review-typed", "review-typed")
        g.key(K.Key_Return)
        g.key(K.Key_Return)
        self.assertEqual(g.focus().property("text"), "Show what would happen")
        g.key(K.Key_Return)
        done = at("message", "The dry run of lovelace is done", 60000)
        g.key(K.Key_L, "l")
        at("view")
        g.key(K.Key_PageDown)
        harness.pump(60)
        grab("commands-paged", "commands-paged")
        g.key(K.Key_Escape)
        harness.wait(lambda: b.dialog.get("id", 0) > done["id"] + 1 and b.dialog.get("type") == "message"
                     and not b.busy and g.loaded(), 10000, "the Done screen again")
        harness.pump(100)
        g.key(K.Key_Tab)
        self.assertEqual(g.focus().property("text"), "Leave bko-rescue")
        g.key(K.Key_Return)
        harness.wait(lambda: b.view == "fatal" and b.fatal.get("ended"), 15000, "the end screen")
        harness.pump(150)
        grab("end-finished", "end")

        # The dialogs that waited for a key, in order.
        seen = [(m["type"], m["chrome"]["title"] if m["type"] != "view" else None)
                for m in dialogs if m["type"] != "progress"]
        self.assertEqual(seen, FLOW[:1] * 2 + FLOW[1:2] + FLOW, seen)
        self.assertGreater(len(dialogs), len(seen), "progress dialogs seen between them")
        for m in dialogs:
            check_dialog(self, m)
        f = b.fatal
        self.assertEqual((f.get("code"), (f.get("bye") or {}).get("why")), (0, "done"), f)
        self.assertEqual(f.get("words"), protocol.describe_end(0, None, f.get("bye"), None))
        # Every answer the GUI sent, as it logged them: no float, no secret.
        self.assertTrue(b.sent)
        self.assertEqual([a for a in b.sent if _floats(a)], [])
        stderr = bytes(g.child.stderr).decode("utf-8", "replace")
        logged = err.getvalue()
        self.assertIn('"answer":"ok"', logged, "--debug logged the answers")
        check_after(self, run, stderr, logged + json.dumps(b.sent))
        _index(shots, shot)
        self.assertEqual(harness.QML_WARNINGS, [], "QML warnings")
        self.assertEqual(harness.SLOT_ERRORS, [], "exceptions in slots")


class Tee:
    def __init__(self, out):
        self.out = out
        self.kept = []

    def write(self, s):
        self.kept.append(s)
        return self.out.write(s)

    def flush(self):
        self.out.flush()

    def getvalue(self):
        return "".join(self.kept)


def _floats(v):
    if isinstance(v, float):
        return True
    if isinstance(v, dict):
        return any(_floats(x) for x in v.values())
    if isinstance(v, list):
        return any(_floats(x) for x in v)
    return False


def _index(shots, shot):
    with open(shots / "index.html", "w", encoding="utf-8") as f:
        f.write("<!DOCTYPE html><meta charset=utf-8><title>bko-rescue-gui: the flow</title>\n"
                "<style>body{font-family:sans-serif;background:#eee}figure{display:inline-block;margin:4px}"
                "img{width:480px;border:1px solid #999}</style>\n<h2>bko-rescue --ui=pipe --dry-run, %s</h2>\n" % SCENARIO)
        for name, caption in shot:
            f.write('<figure><a href="%s"><img src="%s"></a><figcaption>%s</figcaption></figure>\n'
                    % (html.escape(name), html.escape(name), html.escape(caption)))


if __name__ == "__main__":
    unittest.main()
