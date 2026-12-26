"""The GUI under test: offscreen, the software backend, a window of a given
size, keys and clicks sent to it, the event loop pumped while waiting."""

import json
import os
import shutil
import sys
import tempfile
import time
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
os.environ.setdefault("QT_QUICK_BACKEND", "software")
os.environ.setdefault("QT_QUICK_CONTROLS_STYLE", "Basic")

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from bko_rescue_gui import main as gui_main  # noqa: E402
from bko_rescue_gui import qtcompat  # noqa: E402
from bko_rescue_gui.qtcompat import (  # noqa: E402,F401
    QEvent, QGuiApplication, QKeyEvent, QObject, QPointF, QQuickItem, QQuickWindow, Qt, QTest, QTimer)
from bko_rescue_gui.bridge import Bridge, Hooks  # noqa: E402
from bko_rescue_gui.child import Child  # noqa: E402

FAKE = HERE / "fake_rescue.py"
SAMPLES = HERE / "samples.jsonl"


def _python3_on_path():
    """fake_rescue.py runs by its `#!/usr/bin/env python3`, as the GUI's
    child and as main()'s --rescue: where the PATH has no python3 (the
    BSDs' packages give python3.12 and the like), a directory with one,
    this Python, goes at its end, for this process and its children."""
    if shutil.which("python3"):
        return
    import atexit
    import shlex
    d = tempfile.mkdtemp(prefix="rescue-gui-python-")
    atexit.register(shutil.rmtree, d, True)
    exe = Path(d) / "python3"
    exe.write_text("#!/bin/sh\nexec %s \"$@\"\n" % shlex.quote(sys.executable), encoding="utf-8")
    exe.chmod(0o700)
    os.environ["PATH"] = os.pathsep.join(p for p in (os.environ.get("PATH", ""), d) if p)


_python3_on_path()
CANARY = "hunter2"

_app = None
QML_WARNINGS = []
# Exceptions raised in a slot or a callback Qt called while the tests
# pump the event loop.  PySide6 raises one out of the qWait or
# processEvents that ran it; PyQt6 calls sys.excepthook (with Python's
# own hook it would abort).  This hook records PyQt6's, and pump() raises
# it as PySide6 does, so a test fails the same way under both.
SLOT_ERRORS = []


def _slot_error(t, v, tb):
    SLOT_ERRORS.append("%s: %s" % (t.__name__, v))
    sys.__excepthook__(t, v, tb)


def app():
    global _app
    if _app is None:
        _app = QGuiApplication.instance() or QGuiApplication(["bko-rescue-gui-test"])
        from bko_rescue_gui.qtcompat import qInstallMessageHandler

        def handler(mode, ctx, msg):
            if "qml" in msg.lower() or ".qml" in (ctx.file or ""):
                QML_WARNINGS.append(msg)
            print(msg, file=sys.stderr)
        qInstallMessageHandler(handler)
        sys.excepthook = _slot_error
        print("harness: " + qtcompat.describe(), file=sys.stderr)
        # As main() does: a missing Theme font said and mapped to a
        # fallback, so the shots draw what the stick would (fonts.py;
        # test_dialogs.Fonts fails when they are missing).
        from bko_rescue_gui import fonts
        fonts.apply()
    return _app


def samples():
    return [json.loads(l) for l in SAMPLES.read_text(encoding="utf-8").splitlines() if l.strip()]


def sample(t, id_=None):
    for m in samples():
        if m["type"] == t and (id_ is None or m.get("id") == id_):
            return m
    raise KeyError(t)


class SlotError(Exception):
    pass


def pump(ms=0):
    n = len(SLOT_ERRORS)
    if ms:
        QTest.qWait(ms)
    else:
        app().processEvents()
    if len(SLOT_ERRORS) > n:
        raise SlotError("exception in a slot: " + "; ".join(SLOT_ERRORS[n:]))


def wait(cond, ms=8000, what="condition"):
    end = time.monotonic() + ms / 1000
    while time.monotonic() < end:
        if cond():
            return True
        pump(10)
    raise AssertionError("timed out waiting for " + what)


class Recorder:
    def __init__(self):
        self.calls = []

    def hook(self, name):
        return lambda: self.calls.append(name)


class Gui:
    """The whole GUI with fake_rescue.py as its child (steps: the fake's
    script), or with no child at all (steps None: messages fed by hand),
    or with a real bko-rescue (rescue: (program, args, env); see
    test_real_rescue.py)."""

    def __init__(self, steps=None, size=(1024, 768), debug=False, rescue=None):
        app()
        self.dir = Path(tempfile.mkdtemp(prefix="rescue-gui-test-"))
        self.log = self.dir / "fake.log"
        self.rec = Recorder()
        hooks = Hooks(reboot=self.rec.hook("reboot"), text_console=self.rec.hook("text_console"),
                      closed=self.rec.hook("closed"))
        self.child = None
        if steps is not None:
            script = self.dir / "script.jsonl"
            script.write_text("".join(json.dumps(s) + "\n" for s in steps), encoding="utf-8")
            self.child = Child(str(FAKE), ["--script", str(script), "--log", str(self.log)], debug=debug)
        elif rescue is not None:
            program, args, env = rescue
            self.child = Child(program, args, debug=debug, env=env)
        self.bridge = Bridge(self.child, hooks)
        self.engine, self.win = gui_main.make_engine(app(), self.bridge)
        assert self.win is not None, "Main.qml didn't load"
        self.resize(size)
        self.win.show()
        self.win.requestActivate()
        wait(lambda: self.win.isExposed(), what="window exposed")
        if self.child is not None:
            self.child.start()

    def resize(self, size):
        self.win.setWidth(size[0])
        self.win.setHeight(size[1])
        pump(20)

    # ---- the fake's side

    def received(self):
        if not self.log.exists():
            return []
        return [json.loads(l) for l in self.log.read_text(encoding="utf-8").splitlines() if l.strip()]

    def answers(self):
        return [m for m in self.received() if m.get("type") != "hello"]

    def wait_answers(self, n, ms=8000):
        wait(lambda: len(self.answers()) >= n, ms, "%d answers (have %s)" % (n, self.answers()))
        return self.answers()

    def mismatch(self):
        return [m for m in self.received() if "mismatch" in m]

    # ---- the GUI's side

    def wait_dialog(self, id_, ms=8000):
        wait(lambda: self.bridge.view == "dialog" and self.bridge.dialog.get("id") == id_
             and not self.bridge.busy and self.loaded(), ms, "dialog %d" % id_)
        pump(60)   # startFocus runs on callLater

    def wait_view(self, view, ms=8000):
        wait(lambda: self.bridge.view == view and self.loaded(), ms, "view " + view)
        pump(60)

    def loaded(self):
        return self.loader_item() is not None

    def loader_item(self):
        loader = self.win.findChild(QQuickItem, "loader")
        return loader.property("item") if loader is not None else None

    def find(self, name):
        """An item by objectName, walking the visual tree (a Repeater's
        delegates aren't QObject children findChild would see)."""
        todo = [self.win.contentItem()]
        while todo:
            it = todo.pop()
            if it.objectName() == name:
                return it
            todo.extend(it.childItems())
        it = self.win.findChild(QQuickItem, name)
        if it is None:
            raise AssertionError("no item " + name)
        return it

    def focus(self):
        return self.win.activeFocusItem()

    def key(self, key, text="", mods=Qt.KeyboardModifier.NoModifier):
        for t in (QEvent.Type.KeyPress, QEvent.Type.KeyRelease):
            QGuiApplication.sendEvent(self.win, QKeyEvent(t, key, mods, text))
        pump(15)

    def type(self, s):
        for c in s:
            if c == " ":
                self.key(Qt.Key.Key_Space, " ")
            elif c.isalpha():
                k = Qt.Key(ord(c.upper()))
                self.key(k, c, Qt.KeyboardModifier.ShiftModifier if c.isupper() else Qt.KeyboardModifier.NoModifier)
            elif c.isdigit():
                self.key(Qt.Key(ord(c)), c)
            else:
                self.key(Qt.Key.Key_unknown, c)

    def click(self, item, double=False):
        p = item.mapToScene(QPointF(item.width() / 2, item.height() / 2)).toPoint()
        if double:
            QTest.mouseDClick(self.win, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, p)
        else:
            QTest.mouseClick(self.win, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, p)
        pump(20)

    def grab(self, path):
        pump(30)
        img = self.win.grabWindow()
        img.save(str(path))
        return img

    def close(self):
        if self.child is not None and self.child.running():
            self.child.proc.kill()
            self.child.proc.waitForFinished(3000)
        self.win.hide()
        # The QML goes before the bridge it reads.
        self.win.deleteLater()
        self.engine.deleteLater()
        pump(20)
        app().sendPostedEvents(None, 0)
        self.win = self.engine = None
        shutil.rmtree(self.dir, ignore_errors=True)


def hello():
    return [{"send": {"bko_rescue_ui": 1, "type": "hello", "program": "bko-rescue", "version": "0.1.0",
                      "dry_run": False, "os": "linux"}},
            {"hello": True}]
