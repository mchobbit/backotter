"""The dialogs, offscreen, against fake_rescue.py (docs/design/ui.md,
"Development and tests", 2): for each type the focus starts right, keys
and clicks give the expected answer, a refusal keeps the fields, a live
radio sends `moved`, ticks keep the event loop responsive, the child's
death shows the end screen, and secrets are cleared and never logged.
"""

import io
import re
import signal
import sys
import time
import unittest
from contextlib import redirect_stderr
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402
from harness import CANARY, Gui, hello, sample  # noqa: E402
from harness import QPointF, Qt, QTest, QTimer  # noqa: E402
from harness import gui_main  # noqa: E402
from bko_rescue_gui import screen  # noqa: E402

K = Qt.Key
SHIFT = Qt.KeyboardModifier.ShiftModifier
QML = Path(harness.__file__).resolve().parent.parent / "bko_rescue_gui" / "qml"


def send(m):
    return {"send": m}


def expect(**kw):
    return {"expect": kw}


class Case(unittest.TestCase):
    def gui(self, steps, end=True, **kw):
        """end: the fake exits 0 once its script is done (else it waits
        for the GUI's quit or EOF)."""
        del harness.SLOT_ERRORS[:]
        self.addCleanup(lambda: self.assertEqual(harness.SLOT_ERRORS, [], "exceptions in slots"))
        g = Gui(hello() + steps + ([{"exit": 0}] if end else []), **kw)
        self.addCleanup(g.close)
        return g

    def done(self, g):
        """The fake reached the end of its script with every expect met."""
        harness.wait(lambda: not g.child.running(), 8000, "the fake to end")
        self.assertEqual(g.mismatch(), [])
        self.assertEqual(g.bridge.fatal.get("code"), 0, g.bridge.fatal)
        # JS numbers are floats; every number on the wire must be an int.
        self.assertEqual([a for a in g.answers() if floats(a)], [])


def floats(v):
    if isinstance(v, float):
        return True
    if isinstance(v, dict):
        return any(floats(x) for x in v.values())
    if isinstance(v, list):
        return any(floats(x) for x in v)
    return False


class Binding(unittest.TestCase):
    """qtcompat.py: the binding chosen, and the same behaviour from both."""

    def run_py(self, code, binding):
        import os
        import subprocess
        env = dict(os.environ, BKO_QT_BINDING=binding)
        return subprocess.run([sys.executable, "-B", "-c", code], cwd=str(QML.parent.parent), env=env,
                              capture_output=True, text=True, timeout=60)

    def test_forced_and_named(self):
        from bko_rescue_gui import qtcompat
        print("binding: " + qtcompat.describe(), file=sys.stderr)
        self.assertIn(qtcompat.BINDING, qtcompat.BINDINGS)
        r = self.run_py("from bko_rescue_gui import qtcompat; print(qtcompat.BINDING)", qtcompat.BINDING)
        self.assertEqual((r.returncode, r.stdout.strip()), (0, qtcompat.BINDING), r.stderr)
        r = self.run_py("import bko_rescue_gui.qtcompat", "pyqt5")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("BKO_QT_BINDING=pyqt5: not one of pyside6, pyqt6", r.stderr)

    def test_main_says_when_the_forced_binding_is_missing(self):
        from bko_rescue_gui import qtcompat
        other = [b for b in qtcompat.BINDINGS if b != qtcompat.BINDING][0]
        r = self.run_py("import importlib.util, sys\n"
                        "if importlib.util.find_spec(%r): sys.exit(77)\n"
                        "from bko_rescue_gui.main import main; sys.exit(main(['--rescue', '/bin/true']))"
                        % {"pyside6": "PySide6", "pyqt6": "PyQt6"}[other], other)
        if r.returncode == 77:
            self.skipTest(other + " is installed here too")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("bko-rescue-gui: no Qt binding (PySide6 or PyQt6): " + other, r.stderr)

    def test_a_slot_exception_fails_the_pump(self):
        # PySide6 raises it out of qWait; PyQt6 calls the harness's hook
        # (Python's own would abort the whole run) and pump() raises.
        harness.app()
        del harness.SLOT_ERRORS[:]
        self.addCleanup(lambda: harness.SLOT_ERRORS.clear())
        QTimer.singleShot(0, lambda: 1 / 0)
        with redirect_stderr(io.StringIO()):
            with self.assertRaises((ZeroDivisionError, harness.SlotError)) as cm:
                harness.pump(30)
            harness.pump(30)   # once only, and the loop goes on
        self.assertIn("division by zero", str(cm.exception))

    def test_uniform_exceptions_in_a_bare_app(self):
        # main.py's hook: printed, and the loop goes on to its next timer.
        code = ("import sys\n"
                "from bko_rescue_gui import qtcompat as Q\n"
                "Q.uniform_exceptions()\n"
                "app = Q.QGuiApplication(['t'])\n"
                "Q.QTimer.singleShot(0, lambda: 1 / 0)\n"
                "Q.QTimer.singleShot(50, lambda: app.exit(5))\n"
                "sys.exit(app.exec())\n")
        from bko_rescue_gui import qtcompat
        r = self.run_py(code, qtcompat.BINDING)
        self.assertEqual(r.returncode, 5, r.stderr)
        self.assertIn("ZeroDivisionError", r.stderr)


class Fonts(unittest.TestCase):
    """fonts.py: Theme.qml's families installed where the tests run (an
    image or host without them fails here, not only in the look of the
    shots), and the fallback when one is missing, on faked font lists."""

    WANT = {"sans": "Noto Sans", "mono": "Noto Sans Mono"}

    def test_the_theme_fonts_are_installed(self):
        from bko_rescue_gui import fonts
        harness.app()
        found = fonts.installed()
        want = fonts.theme_families()
        self.assertEqual(want, self.WANT, "Theme.qml's families changed: update ui.md's \"Fonts\" and this test")
        subs, warning = fonts.choose(want, *found)
        families = found[0]
        self.assertIsNone(warning, "%s (Qt sees %d families: %s)" % (warning, len(families), sorted(families)[:20]))

    def test_all_there_no_warning(self):
        from bko_rescue_gui import fonts
        self.assertEqual(fonts.choose(self.WANT, ["DejaVu Sans", "Noto Sans [GOOG]", "noto sans mono"]), ({}, None))

    def test_missing_falls_back_to_dejavu(self):
        from bko_rescue_gui import fonts
        subs, warning = fonts.choose(self.WANT, ["Liberation Mono", "DejaVu Sans Mono", "DejaVu Sans", "Liberation Sans"])
        self.assertEqual(subs, {"Noto Sans": "DejaVu Sans", "Noto Sans Mono": "DejaVu Sans Mono"})
        self.assertEqual(warning.count("\n"), 0)
        self.assertTrue(warning.startswith("bko-rescue-gui: warning: missing fonts 'Noto Sans' (using 'DejaVu Sans'), "
                                           "'Noto Sans Mono' (using 'DejaVu Sans Mono')"), warning)

    def test_one_missing_one_said(self):
        from bko_rescue_gui import fonts
        subs, warning = fonts.choose(self.WANT, ["Noto Sans", "Liberation Mono [1ASC]"])
        self.assertEqual(subs, {"Noto Sans Mono": "Liberation Mono [1ASC]"})
        self.assertIn("missing font 'Noto Sans Mono' (using 'Liberation Mono [1ASC]')", warning)
        self.assertNotIn("'Noto Sans' ", warning)

    def test_then_the_system_fonts_then_fixed_pitch_then_the_first(self):
        from bko_rescue_gui import fonts
        fams = ["Zebra", "Courier 10 Pitch", "Helvetica", "Mono X"]
        subs, _ = fonts.choose(self.WANT, fams, {"sans": "Helvetica", "mono": "Gone Mono"},
                               lambda f: f in ("Courier 10 Pitch", "Mono X"))
        self.assertEqual(subs, {"Noto Sans": "Helvetica", "Noto Sans Mono": "Courier 10 Pitch"})
        subs, _ = fonts.choose(self.WANT, ["Zebra", "Ant"], {}, lambda f: False)
        self.assertEqual(subs, {"Noto Sans": "Zebra", "Noto Sans Mono": "Zebra"})

    def test_no_fonts_at_all_says_boxes(self):
        # fontconfig with no fonts still lists its aliases; none draws.
        from bko_rescue_gui import fonts
        for fams in ([], ["Monospace", "Sans Serif", "Serif"]):
            subs, warning = fonts.choose(self.WANT, fams, {"sans": "Sans Serif", "mono": "Monospace"},
                                         lambda f: True, lambda f: False)
            self.assertEqual(subs, {})
            self.assertIn("missing fonts 'Noto Sans', 'Noto Sans Mono': no installed font draws text, "
                          "so every glyph will be a box", warning)

    def test_listed_but_unusable_is_missing(self):
        from bko_rescue_gui import fonts
        subs, _ = fonts.choose(self.WANT, ["Noto Sans", "Noto Sans Mono", "DejaVu Sans", "Sans Serif"], {},
                               None, lambda f: f in ("Noto Sans Mono", "DejaVu Sans"))
        self.assertEqual(subs, {"Noto Sans": "DejaVu Sans"})

    def test_apply_maps_and_warns_once(self):
        # apply() with a faked database: the substitution reaches Qt's
        # table and the warning is one line on the stream given.
        from unittest import mock
        from bko_rescue_gui import fonts
        from bko_rescue_gui.qtcompat import QFont
        harness.app()
        fake = (["DejaVu Sans", "DejaVu Sans Mono"], {"sans": "DejaVu Sans", "mono": "DejaVu Sans Mono"},
                lambda f: False, lambda f: True)
        err = io.StringIO()
        for want in self.WANT.values():
            # Back as harness.app()'s apply() left them, after.
            self.addCleanup(QFont.insertSubstitutions, want, QFont.substitutes(want))
            self.addCleanup(QFont.removeSubstitutions, want)
            QFont.removeSubstitutions(want)
        with mock.patch.object(fonts, "installed", return_value=fake):
            fonts.apply(err)
        self.assertEqual(err.getvalue().count("\n"), 1, err.getvalue())
        self.assertIn("'Noto Sans' (using 'DejaVu Sans')", err.getvalue())
        # (Qt keeps its table in lower case.)
        self.assertEqual(QFont.substitute("Noto Sans Mono").casefold(), "dejavu sans mono")

    def test_a_substitution_is_what_qt_draws_with(self):
        # The mechanism apply() relies on, in this binding: a family that
        # isn't there, substituted, resolves to the fallback.
        from bko_rescue_gui import fonts
        from bko_rescue_gui.qtcompat import QFont, QFontInfo
        harness.app()
        families, _, _, usable = fonts.installed()
        gone = "Bko No Such Sans"
        # One Qt wouldn't have picked for it anyway (asked by another
        # unknown name: Qt caches what it resolved a name to).
        unsubstituted = QFontInfo(QFont(gone + " Probe", 15)).family()
        there = next((f for f in families if "[" not in f and f != unsubstituted and usable(f)), None)
        if there is None:
            self.skipTest("one usable family only: %s" % unsubstituted)
        self.addCleanup(QFont.removeSubstitutions, gone)
        QFont.insertSubstitution(gone, there)
        self.assertEqual(QFontInfo(QFont(gone, 15)).family(), there)


class Main(unittest.TestCase):
    """main.main(), the whole program in its own process (its own
    QGuiApplication and exec()), with the fake as its child: Reboot,
    Text console and a closed window end it with 20, 21 and 0, after the
    child got `quit`."""

    DRIVER = """import sys
from bko_rescue_gui import bridge as B, main as M
from bko_rescue_gui.qtcompat import QTimer
class Driven(B.Bridge):
    def __init__(self, *a, **k):
        super().__init__(*a, **k)
        self.dialogChanged.connect(self.once)
    def once(self):
        self.dialogChanged.disconnect(self.once)
        QTimer.singleShot(200, getattr(self, sys.argv[1]))
B.Bridge = Driven
sys.exit(M.main(sys.argv[2:]))
"""

    def run_main(self, action):
        import json
        import os
        import subprocess
        import tempfile
        from bko_rescue_gui import qtcompat
        d = Path(tempfile.mkdtemp(prefix="rescue-gui-main-"))
        self.addCleanup(__import__("shutil").rmtree, d, True)
        script, log = d / "script.jsonl", d / "fake.log"
        script.write_text("".join(json.dumps(s) + "\n" for s in hello() + [send(sample("menu"))]),
                          encoding="utf-8")
        env = dict(os.environ, BKO_QT_BINDING=qtcompat.BINDING)
        r = subprocess.run([sys.executable, "-B", "-c", self.DRIVER, action, "--rescue", str(harness.FAKE),
                            "--size", "640x480", "--debug", "--", "--script", str(script), "--log", str(log)],
                           cwd=str(QML.parent.parent), env=env, capture_output=True, text=True, timeout=60)
        got = [json.loads(l) for l in log.read_text(encoding="utf-8").splitlines() if l.strip()]
        self.assertIn("bko-rescue-gui: " + qtcompat.describe(), r.stderr)
        self.assertEqual(got[-1], {"id": 1, "answer": "quit"}, r.stderr[-2000:])
        return r.returncode

    def test_reboot_20(self):
        self.assertEqual(self.run_main("reboot"), 20)

    def test_text_console_21(self):
        self.assertEqual(self.run_main("textConsole"), 21)

    def test_closed_0(self):
        self.assertEqual(self.run_main("close"), 0)


class FakeScreen:
    """A QScreen's geometry(), and the QRect it gives."""

    def __init__(self, x, y, w, h):
        self.g = (x, y, w, h)

    def geometry(self):
        return self

    def x(self):
        return self.g[0]

    def y(self):
        return self.g[1]

    def width(self):
        return self.g[2]

    def height(self):
        return self.g[3]


class FakeWindow:
    """The calls show() makes, in order."""

    def __init__(self, ratio=1.0):
        self.ratio, self.calls = ratio, []

    def devicePixelRatio(self):
        return self.ratio

    def __getattr__(self, name):
        return lambda *a: self.calls.append((name,) + a)


class ScreenSize(unittest.TestCase):
    """main.show() and screen.py: under X the window takes the screen's
    size and asks for the focus itself, since there may be no window
    manager to do either (ui.md, "The skin's size")."""

    def show(self, platform, primary, size=None, ratio=1.0, root=None):
        """(show()'s answer, the window's calls, stderr); root: what X says."""
        from unittest import mock
        w, err = FakeWindow(ratio), io.StringIO()
        with mock.patch.object(screen, "x_root_size", return_value=root) as x, redirect_stderr(err):
            r = gui_main.show(w, size, platform, primary)
        self.asked_x = x.called
        return r, w.calls, err.getvalue()

    def test_xcb_sets_geometry_then_full_screen_then_focus(self):
        r = self.show("xcb", FakeScreen(0, 0, 1280, 800))
        self.assertEqual(r, (None, [("setGeometry", 0, 0, 1280, 800), ("showFullScreen",), ("requestActivate",)], ""))
        self.assertFalse(self.asked_x)
        r = self.show("xcb", FakeScreen(1920, 0, 1920, 1080))
        self.assertEqual(r[1][0], ("setGeometry", 1920, 0, 1920, 1080))

    def test_any_other_platform_is_as_before(self):
        for platform in ("wayland", "offscreen", "eglfs"):
            for s in (FakeScreen(0, 0, 1280, 800), FakeScreen(0, 0, 640, 480), FakeScreen(0, 0, 0, 0), None):
                self.assertEqual(self.show(platform, s), (None, [("showFullScreen",)], ""))
                self.assertFalse(self.asked_x)

    def test_size_comes_first(self):
        for platform in ("xcb", "wayland"):
            r = self.show(platform, FakeScreen(0, 0, 640, 480), size=(700, 500))
            self.assertEqual(r, (None, [("setWidth", 700), ("setHeight", 500), ("show",)], ""))

    def test_a_0x0_screen_takes_x_root_size(self):
        for s in (FakeScreen(0, 0, 0, 0), FakeScreen(0, 0, 1280, 0), None):
            r, calls, err = self.show("xcb", s, root=(1366, 768))
            self.assertEqual((r, err), (None, ""))
            self.assertEqual(calls, [("setGeometry", 0, 0, 1366, 768), ("showFullScreen",), ("requestActivate",)])
        # X counts its own pixels, Qt its scaled ones.
        r, calls, _ = self.show("xcb", FakeScreen(0, 0, 0, 0), ratio=2.0, root=(3840, 2160))
        self.assertEqual(calls[0], ("setGeometry", 0, 0, 1920, 1080))

    def test_a_0x0_screen_x_does_not_know_either(self):
        r, calls, err = self.show("xcb", FakeScreen(0, 0, 0, 0))
        self.assertIsNone(r)
        self.assertEqual(calls, [("showFullScreen",), ("requestActivate",)])
        self.assertEqual(err, "bko-rescue-gui: warning: Qt and X give no screen size; the window stays 1024x768\n")

    def test_the_smallest_screen(self):
        self.assertIsNone(self.show("xcb", FakeScreen(0, 0, 800, 600))[0])
        for w, h in ((640, 480), (799, 600), (800, 599), (1024, 480)):
            r, calls, _ = self.show("xcb", FakeScreen(0, 0, w, h))
            self.assertEqual((r, calls), ("the screen is %dx%d, smaller than 800x600" % (w, h), []))
        r, calls, _ = self.show("xcb", FakeScreen(0, 0, 0, 0), root=(640, 480))
        self.assertEqual((r, calls), ("the screen is 640x480, smaller than 800x600", []))

    def test_x_root_size(self):
        import ctypes
        from unittest import mock

        def lib(display=77, size=(1280, 800)):
            x = mock.Mock()
            x.XOpenDisplay.return_value = display
            x.XDefaultScreen.return_value = 0
            x.XDisplayWidth.return_value, x.XDisplayHeight.return_value = size
            return x
        for x, want in ((lib(), (1280, 800)), (lib(size=(0, 0)), None), (lib(display=None), None)):
            with mock.patch.object(ctypes, "CDLL", return_value=x):
                self.assertEqual(screen.x_root_size(), want)
            # What was opened is closed: a connection left open holds X up.
            self.assertEqual(x.XCloseDisplay.called, bool(x.XOpenDisplay.return_value))
        with mock.patch.object(ctypes, "CDLL", side_effect=OSError("no libX11")):
            self.assertIsNone(screen.x_root_size())

    def test_x_root_size_with_no_server(self):
        # The real libX11, where there is one, and a display nobody serves.
        import os
        from unittest import mock
        with mock.patch.dict(os.environ, DISPLAY="unix:/nonexistent/bko-no-x:0"):
            self.assertIsNone(screen.x_root_size())


class FirstFrame(Case):
    """--ready-file's signal, under the software renderer."""

    def test_once_and_only_when_drawn(self):
        import tempfile
        harness.app()
        d = Path(tempfile.mkdtemp(prefix="rescue-gui-ready-"))
        self.addCleanup(__import__("shutil").rmtree, d, True)
        ready, failed = d / "ready", []
        w = harness.QQuickWindow()
        self.addCleanup(w.deleteLater)
        self.addCleanup(w.hide)
        gui_main.on_first_frame(w, str(ready), lambda: failed.append(1))
        harness.pump(100)
        self.assertFalse(ready.exists())
        w.show()
        harness.wait(ready.exists, what="the ready file")
        self.assertEqual(ready.read_bytes(), b"")
        # A later frame doesn't make it again.
        ready.unlink()
        frames = []
        w.frameSwapped.connect(lambda: frames.append(1))
        w.update()
        harness.wait(lambda: frames, what="another frame")
        self.assertFalse(ready.exists())
        self.assertEqual(failed, [])


class MainFullScreen(unittest.TestCase):
    """main.main() with no --size, in its own process, on an offscreen
    screen of a given size, told it is `xcb` and with a full-screen
    request that does nothing, as without a window manager."""

    DRIVER = """import sys
from bko_rescue_gui import bridge as B, main as M
from bko_rescue_gui.qtcompat import QGuiApplication, QTimer
QGuiApplication.platformName = staticmethod(lambda: "xcb")
make = M.make_engine
def make_engine(app, bridge):
    engine, w = make(app, bridge)
    w.showFullScreen = w.show
    def report():
        # framePosition(): offscreen draws a pretend frame, 2 pixels wide,
        # and moves a window at 0,0 in by it; X without a window manager
        # has none.
        p = w.framePosition()
        print("window %d,%d %dx%d active %s" % (p.x(), p.y(), w.width(), w.height(), w.isActive()), flush=True)
        bridge.close()
    def once():
        bridge.dialogChanged.disconnect(once)
        QTimer.singleShot(200, report)
    bridge.dialogChanged.connect(once)
    return engine, w
M.make_engine = make_engine
sys.exit(M.main(sys.argv[1:]))
"""

    def run_main(self, size, *options):
        """(the process, what the fake got: None if it never started)"""
        import json
        import os
        import subprocess
        import tempfile
        from bko_rescue_gui import qtcompat
        self.dir = d = Path(tempfile.mkdtemp(prefix="rescue-gui-full-"))
        self.addCleanup(__import__("shutil").rmtree, d, True)
        script, log, conf = d / "script.jsonl", d / "fake.log", d / "screen.json"
        script.write_text("".join(json.dumps(s) + "\n" for s in hello() + [send(sample("menu"))]),
                          encoding="utf-8")
        conf.write_text(json.dumps({"screens": [{"name": "S", "x": 0, "y": 0, "width": size[0], "height": size[1],
                                                 "logicalDpi": 96, "logicalBaseDpi": 96, "dpr": 1}]}),
                        encoding="utf-8")
        env = dict(os.environ, BKO_QT_BINDING=qtcompat.BINDING, QT_QPA_PLATFORM="offscreen:configfile=%s" % conf)
        r = subprocess.run([sys.executable, "-B", "-c", self.DRIVER, "--rescue", str(harness.FAKE)]
                           + [o.replace("DIR", str(d)) for o in options]
                           + ["--", "--script", str(script), "--log", str(log)],
                           cwd=str(QML.parent.parent), env=env, capture_output=True, text=True, timeout=60)
        if not log.exists():
            return r, None
        return r, [json.loads(l) for l in log.read_text(encoding="utf-8").splitlines() if l.strip()]

    def test_fills_the_screen_and_is_active(self):
        for w, h in ((1280, 800), (1920, 1080), (800, 600)):
            r, got = self.run_main((w, h), "--ready-file", "DIR/ready")
            self.assertEqual((r.returncode, r.stdout), (0, "window 0,0 %dx%d active True\n" % (w, h)), r.stderr[-2000:])
            self.assertEqual(got[-1]["answer"], "quit")
            self.assertEqual((self.dir / "ready").read_bytes(), b"")

    def test_a_screen_too_small_starts_nothing(self):
        r, got = self.run_main((640, 480), "--ready-file", "DIR/ready")
        self.assertEqual((r.returncode, r.stdout, got), (1, "", None), r.stderr[-2000:])
        self.assertEqual([l for l in r.stderr.splitlines() if l.startswith("bko-rescue-gui: the")],
                         ["bko-rescue-gui: the screen is 640x480, smaller than 800x600"])
        self.assertFalse((self.dir / "ready").exists())

    def test_a_ready_file_that_cannot_be_made(self):
        r, _ = self.run_main((1024, 768), "--ready-file", "DIR/none/ready")
        self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr[-2000:])
        self.assertIn("bko-rescue-gui: --ready-file: ", r.stderr)


class Plain(unittest.TestCase):
    """bridge.plain: what QML passes, as the plain values protocol.py encodes."""

    def test_js_values(self):
        from bko_rescue_gui.qtcompat import QJSEngine
        from bko_rescue_gui.bridge import plain
        harness.app()
        e = QJSEngine()
        v = e.evaluate("({pick: 2, choices: [1, 0], yes: true, typed: 'a', none: null, half: 1.5})")
        self.assertEqual(plain(v), {"pick": 2, "choices": [1, 0], "yes": True, "typed": "a", "none": None,
                                    "half": 1.5})
        self.assertFalse(floats(plain(v)["choices"]))
        self.assertEqual(plain({"n": 3.0, "s": ["x"]}), {"n": 3, "s": ["x"]})


class Menu(Case):
    def test_keys(self):
        g = self.gui([send(sample("menu")), expect(id=1, answer="ok", pick=1)])
        g.wait_dialog(1)
        self.assertEqual(g.focus().property("rows") is not None, True)   # the list
        g.key(K.Key_Down)
        g.key(K.Key_Return)
        self.done(g)

    def test_focus_button_and_back(self):
        m = dict(sample("menu"), focus_button=1)
        g = self.gui([send(m), expect(id=1, answer="back")])
        g.wait_dialog(1)
        self.assertEqual(g.focus().property("text"), "Back")
        g.key(K.Key_Return)
        self.done(g)

    def test_double_click_picks(self):
        g = self.gui([send(sample("menu")), {"read": True}])
        g.wait_dialog(1)
        g.click(g.focus(), double=True)   # the list's middle: one of its two rows
        a = g.wait_answers(1)[0]
        self.assertEqual((a["answer"], a["pick"] in (0, 1)), ("ok", True))

    def test_esc_is_back(self):
        g = self.gui([send(sample("menu")), expect(id=1, answer="back")])
        g.wait_dialog(1)
        g.key(K.Key_Escape)
        self.done(g)


class Radio(Case):
    def test_none_refused_then_chosen(self):
        r = sample("radio", 2)
        g = self.gui([send(r), expect(id=2, answer="ok", pick=None),
                      send({"type": "refused", "id": 2, "notice": r["none"]}),
                      expect(id=2, answer="ok", pick=1)])
        g.wait_dialog(2)
        g.key(K.Key_Return)
        harness.wait(lambda: g.bridge.notice == r["none"], what="the refusal")
        self.assertEqual(g.bridge.view, "dialog")
        self.assertFalse(g.bridge.busy)
        g.key(K.Key_Down)
        g.key(K.Key_Down)
        g.key(K.Key_Return)
        self.done(g)

    def test_blocked_row_says_why(self):
        r = sample("radio", 2)
        g = self.gui([send(r), expect(id=2, answer="ok", pick=2),
                      send({"type": "refused", "id": 2, "notice": r["blocked"][0][1]}),
                      expect(id=2, answer="shell")])
        g.wait_dialog(2)
        why = g.find("blockedWhy")
        self.assertFalse(why.property("visible"))
        for _ in range(3):
            g.key(K.Key_Down)
        self.assertEqual(why.property("text"), r["blocked"][0][1])
        self.assertTrue(why.property("visible"))
        g.key(K.Key_Return)   # bko-rescue refuses it, as it would the TUI's
        harness.wait(lambda: g.bridge.notice == r["blocked"][0][1], what="the refusal")
        g.key(K.Key_S, "s")   # this radio has no Back
        self.done(g)

    def test_shell_letter(self):
        g = self.gui([send(sample("radio", 2)), expect(id=2, answer="shell")])
        g.wait_dialog(2)
        g.key(K.Key_S, "s")
        self.done(g)

    def test_live_sends_moved(self):
        g = self.gui([send(sample("radio", 3)), expect(id=3, moved=1), expect(id=3, moved=2),
                      expect(id=3, moved=1), expect(id=3, answer="ok", pick=1)])
        g.wait_dialog(3)
        g.key(K.Key_Down)
        g.key(K.Key_Down)
        g.key(K.Key_Up)
        g.key(K.Key_Return)
        self.done(g)

    def test_try_it_is_thrown_away(self):
        g = self.gui([send(sample("radio", 3)), expect(id=3, answer="ok", pick=0)])
        g.wait_dialog(3)
        g.key(K.Key_Tab)
        self.assertEqual(g.focus().objectName(), "tryIt")
        g.type("qwerty")
        g.key(K.Key_Tab)   # OK
        g.key(K.Key_Return)
        self.done(g)
        self.assertNotIn("qwerty", str(g.answers()))

    def test_click_chooses(self):
        g = self.gui([send(sample("radio", 2)), expect(id=2, answer="ok", pick=0)])
        g.wait_dialog(2)
        box = g.focus()
        g.click(box)   # the middle row of three? the list is 3 rows tall: row 1
        g.key(K.Key_Up)
        g.key(K.Key_Return)
        self.done(g)


class Choose(Case):
    def test_typed(self):
        g = self.gui([send(sample("choose")), expect(id=4, answer="ok", typed="/mnt/backup")])
        g.wait_dialog(4)
        g.key(K.Key_Tab)
        self.assertEqual(g.focus().objectName(), "field")
        g.type("/mnt/backup")
        g.key(K.Key_Return)
        self.done(g)

    def test_list_enter_picks_even_with_text(self):
        m = dict(sample("choose"), value="/old")
        g = self.gui([send(m), expect(id=4, answer="ok", pick=1)])
        g.wait_dialog(4)
        g.key(K.Key_Down)
        g.key(K.Key_Return)
        self.done(g)

    def test_focus_field(self):
        m = dict(sample("choose"), focus_field=True, value="sftp://x")
        g = self.gui([send(m), expect(id=4, answer="ok", typed="sftp://x")])
        g.wait_dialog(4)
        self.assertEqual(g.focus().objectName(), "field")
        g.key(K.Key_Return)
        self.done(g)

    def test_click_a_row_then_ok_picks_it_over_the_old_text(self):
        # The found-stores screen: the last address typed is in the field
        # and has the focus; a click on a found store, then on OK.
        m = dict(sample("choose"), focus_field=True, value="sftp://bad")
        g = self.gui([send(m), expect(id=4, answer="ok", pick=1)])
        g.wait_dialog(4)
        self.assertEqual(g.focus().objectName(), "field")
        box = g.find("chooseList")
        rows = box.property("rows")
        self.assertEqual(len(rows), 2)
        # The second of two rows: three quarters of the way down.
        p = box.mapToScene(QPointF(box.width() / 2, box.height() * 0.75)).toPoint()
        QTest.mouseClick(g.win, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, p)
        harness.pump(20)
        self.assertEqual(box.property("current"), 1)
        g.click(g.find("button:ok"))
        self.done(g)
        self.assertNotIn("typed", g.answers()[0])

    def test_spaces_typed_still_send_the_row(self):
        m = dict(sample("choose"), focus_field=True, value="  ")
        g = self.gui([send(m), expect(id=4, answer="ok", pick=0, typed="  ")])
        g.wait_dialog(4)
        g.key(K.Key_Return)
        self.done(g)


class Input(Case):
    def test_text_and_max(self):
        g = self.gui([send(sample("input")), expect(id=5, answer="ok", text="YES")])
        g.wait_dialog(5)
        self.assertEqual(g.focus().objectName(), "field")
        g.type("YESS")   # max 3
        g.key(K.Key_Return)
        self.done(g)


class Password(Case):
    def test_secret_sent_cleared_not_logged(self):
        err = io.StringIO()
        with redirect_stderr(err):
            g = self.gui([send(sample("password")), expect(id=6, answer="ok", secret=CANARY),
                          {"sleep": 300}], debug=True)
            g.wait_dialog(6)
            field = g.focus()
            self.assertEqual(field.objectName(), "field")
            g.type(CANARY)
            g.key(K.Key_Return)
            g.wait_answers(1)
            self.assertEqual(field.property("text"), "")
            self.done(g)
        self.assertNotIn(CANARY, err.getvalue())
        self.assertIn('"secret":"<7 chars>"', err.getvalue())
        self.assertNotIn(CANARY, str(g.bridge.sent))

    def test_a_paste_past_1024_bytes_is_cut_there(self):
        # bko-rescue's secret::CAP; the field counts UTF-8 bytes, not
        # characters (maximumLength counts UTF-16 units).
        g = self.gui([send(sample("password")), expect(id=6, answer="ok", secret="\u00e9" * 512)])
        g.wait_dialog(6)
        field = g.focus()
        field.setProperty("text", "\u00e9" * 600)
        harness.pump(20)
        self.assertEqual(len(field.property("text")), 512)
        g.key(K.Key_Return)
        self.done(g)

    def test_other_button(self):
        g = self.gui([send(sample("password")), expect(id=6, answer="button", n=1)])
        g.wait_dialog(6)
        g.type("abc")
        g.key(K.Key_Tab)
        g.key(K.Key_Tab)
        self.assertEqual(g.focus().property("text"), "Use recovery key instead")
        g.key(K.Key_Return)
        self.done(g)
        self.assertNotIn("secret", g.answers()[0])

    def test_working_shows(self):
        g = self.gui([send(sample("password")), expect(id=6, answer="ok"), {"sleep": 900},
                      send(sample("message"))], end=False)
        g.wait_dialog(6)
        g.key(K.Key_Return)
        harness.wait(lambda: g.bridge.busy, what="busy")
        harness.wait(lambda: g.bridge.working, 2000, "Working")
        g.wait_dialog(11)
        self.assertFalse(g.bridge.working)


class Words(Case):
    WORDS = ["legal", "winner", "thank", "year", "wave", "sausage",
             "worth", "useful", "legal", "winner", "thank", "yellow"]

    def test_twelve_with_completion(self):
        g = self.gui([send(sample("words")), expect(id=7, answer="ok", secrets=self.WORDS)])
        g.wait_dialog(7)
        self.assertEqual(g.focus().objectName(), "word0")
        for i, w in enumerate(self.WORDS):
            if len(w) > 4 and i % 2 == 0:
                g.type(w[:4])
                line = g.find("completion").property("text")
                self.assertIn(w, line)
                g.key(K.Key_Space, " ")   # takes it and moves on
            else:
                g.type(w)
                if i + 1 < 12:
                    g.key(K.Key_Tab)
        g.key(K.Key_Return)
        self.done(g)

    def test_unknown_word_said_and_refusal_keeps(self):
        g = self.gui([send(sample("words")), {"read": True},
                      send({"type": "refused", "id": 7, "notice": "Word 1 isn't one of the recovery words."}),
                      expect(id=7, answer="back")])
        g.wait_dialog(7)
        g.type("zzzz")
        self.assertEqual(g.find("completion").property("text"), "Word 1 isn't one of the recovery words.")
        g.key(K.Key_Return)
        harness.wait(lambda: g.bridge.notice != "", what="the refusal")
        self.assertEqual(g.find("word0").property("text"), "zzzz")
        g.key(K.Key_Escape)
        self.done(g)

    def test_letters_only(self):
        g = self.gui([send(sample("words")), {"read": True}])
        g.wait_dialog(7)
        g.type("ab1-c")
        self.assertEqual(g.find("word0").property("text"), "abc")


class Passphrase(Case):
    def test_two_fields_enter_moves(self):
        g = self.gui([send(sample("passphrase", 9)), expect(id=9, answer="ok", secrets=[CANARY, CANARY]),
                      {"sleep": 200}])
        g.wait_dialog(9)
        self.assertEqual(g.focus().objectName(), "pass0")
        g.type(CANARY)
        g.key(K.Key_Return)
        self.assertEqual(g.focus().objectName(), "pass1")
        g.type(CANARY)
        g.key(K.Key_Return)
        g.wait_answers(1)
        self.assertEqual(g.find("pass0").property("text"), "")
        self.assertEqual(g.find("pass1").property("text"), "")
        self.done(g)


class Question(Case):
    def test_no_first_esc_no_and_yes(self):
        q = sample("question")
        g = self.gui([send(q), expect(id=10, answer="ok", yes=False),
                      send(dict(q, id=20)), expect(id=20, answer="ok", yes=False),
                      send(dict(q, id=21)), expect(id=21, answer="ok", yes=True)])
        g.wait_dialog(10)
        self.assertEqual(g.focus().property("text"), "Keep going")
        g.key(K.Key_Return)
        g.wait_dialog(20)
        g.key(K.Key_Escape)
        g.wait_dialog(21)
        g.key(K.Key_Backtab, "", SHIFT)
        self.assertEqual(g.focus().property("text"), "Stop")
        g.key(K.Key_Return)
        self.done(g)

    def test_yes_first_with_back(self):
        q = dict(sample("question"), no_first=False, esc_no=False,
                 buttons=[{"label": "Back", "key": None, "act": "back"}])
        g = self.gui([send(q), expect(id=10, answer="back")])
        g.wait_dialog(10)
        self.assertEqual(g.focus().property("text"), "Stop")
        g.key(K.Key_Escape)
        self.done(g)


class Message(Case):
    def test_letter_and_focus(self):
        g = self.gui([send(sample("message")), expect(id=11, answer="button", n=1),
                      send(dict(sample("message"), id=12, focus=2)), expect(id=12, answer="back"),
                      send(dict(sample("message"), id=13, buttons=[{"label": "OK", "key": None, "act": "ok"}],
                                esc_back=True)),
                      expect(id=13, answer="back")])
        g.wait_dialog(11)
        self.assertEqual(g.focus().property("text"), "Go on")
        g.key(K.Key_H, "h")
        g.wait_dialog(12)
        self.assertEqual(g.focus().property("text"), "Back")
        g.key(K.Key_Return)
        g.wait_dialog(13)
        g.key(K.Key_Escape)
        self.done(g)


class View(Case):
    def test_scroll_and_close(self):
        m = dict(sample("view"), lines=sample("view")["lines"] * 4)    # several pages
        g = self.gui([send(m), expect(id=12, answer="ok")], size=(800, 600))
        g.wait_dialog(12)
        view = g.find("view")
        self.assertEqual(g.focus().objectName(), "view")
        flick = g.find("viewLines")
        g.key(K.Key_PageDown)
        row = flick.property("rowH")
        self.assertGreater(flick.property("contentY"), 0)
        self.assertEqual(flick.property("contentY") % row, 0, "a page starts with a whole line")
        g.key(K.Key_End)
        self.assertGreater(flick.property("contentY"), 0)
        bar = g.find("viewSideways").property("height")
        self.assertGreater(bar, 0)
        self.assertGreaterEqual(flick.property("contentY") + flick.property("height") - bar + 0.01,
                                flick.property("count") * row, "the bar lies on the last line")
        g.key(K.Key_Home)
        self.assertEqual(flick.property("contentY"), 0)
        g.key(K.Key_Right)
        self.assertGreater(flick.property("contentX"), 0)
        g.key(K.Key_Return)
        self.done(g)


class BigView(Case):
    def test_fifty_thousand_lines_keep_the_loop(self):
        # About 3.3 MB: under the 4 MiB a line from bko-rescue may take.
        lines = ["%06d  restore: wrote /usr/lib/x86_64-linux-gnu/libfoo.so.%d" % (i, i) for i in range(50_000)]
        lines[7] += "  " + "x" * 300   # one wide line: the view scrolls sideways
        m = dict(sample("view"), lines=lines)
        g = self.gui([send(m), expect(id=12, answer="ok")])
        fired = []
        t = QTimer()
        t.timeout.connect(lambda: fired.append(time.monotonic()))
        t.start(50)
        g.wait_dialog(12, 20000)
        t.stop()
        gaps = [b - a for a, b in zip(fired, fired[1:])]
        print("50k-line view: %d timer ticks, longest gap %.2f s" % (len(fired), max(gaps or [0])), file=sys.stderr)
        self.assertGreater(len(fired), 1)
        self.assertLess(max(gaps), 3.0)
        lv = g.find("viewLines")
        g.key(K.Key_End)
        self.assertGreater(lv.property("contentY"), 0)
        g.key(K.Key_Right)
        self.assertGreater(lv.property("contentX"), 0)
        g.key(K.Key_Return)
        self.done(g)


class Progress(Case):
    def test_no_press_after_done(self):
        g = self.gui([send(sample("progress")), send({"type": "tick", "id": 13, "done": True}),
                      {"sleep": 400}, send(sample("message"))], end=False)
        g.wait_dialog(13)
        harness.wait(lambda: g.bridge.progress.get("done"), what="done")
        g.key(K.Key_L, "l")
        g.wait_dialog(11)
        self.assertEqual(g.answers(), [])

    def test_ticks_keep_the_loop_and_hidden_key(self):
        g = self.gui([send(sample("progress")), {"ticks": {"id": 13, "count": 200, "every_ms": 3}},
                      {"sleep": 100}, expect(id=13, answer="button", n=2)])
        g.wait_dialog(13)
        fired = []
        t = QTimer()
        t.timeout.connect(lambda: fired.append(1))
        t.start(20)
        harness.wait(lambda: g.bridge.progress.get("line") == "200 of 200", 10000, "the last tick")
        t.stop()
        self.assertGreater(len(fired), 5)
        self.assertEqual(g.bridge.progress.get("pct"), 100)
        self.assertEqual(g.find("tickLine").property("text"), "200 of 200")
        g.key(K.Key_Return)   # nothing has the focus: nothing happens
        harness.pump(100)
        self.assertEqual(g.answers(), [])
        g.key(K.Key_L, "l")
        self.done(g)

    def test_tab_to_stop(self):
        g = self.gui([send(sample("progress")), expect(id=13, answer="button", n=1)])
        g.wait_dialog(13)
        g.key(K.Key_Tab)
        g.key(K.Key_Tab)
        self.assertEqual(g.focus().property("text"), "Stop")
        g.key(K.Key_Return)
        self.done(g)

    def test_stale_tick_ignored(self):
        g = self.gui([send(sample("progress")), send({"type": "tick", "id": 99, "text": "x", "pct": 5, "line": "no"}),
                      {"read": True}])
        g.wait_dialog(13)
        harness.pump(200)
        self.assertEqual(g.bridge.progress.get("line"), "")


class Review(Case):
    def test_typed_refused_kept_and_back(self):
        r = sample("review")
        g = self.gui([send(r), expect(id=14, answer="ok", typed=["f3a9c1", "XK7HPL"]),
                      send({"type": "refused", "id": 14, "notice": r["rows"][1]["wrong"]}),
                      expect(id=14, answer="back", typed=["f3a9c1", "XK7HPL"])])
        g.wait_dialog(14)
        self.assertEqual(g.focus().objectName(), "serial0")
        g.key(K.Key_Return)
        self.assertEqual(g.focus().objectName(), "serial1")
        g.type("XK7HPL")
        g.key(K.Key_Return)
        self.assertEqual(g.focus().property("text"), "Show what would happen")
        g.key(K.Key_Return)
        harness.wait(lambda: g.bridge.notice == r["rows"][1]["wrong"], what="the refusal")
        self.assertEqual(g.find("serial1").property("text"), "XK7HPL")
        g.key(K.Key_Escape)
        self.done(g)

    def test_commands_letter_carries_typed(self):
        r = sample("review")
        g = self.gui([send(r), expect(id=14, answer="button", n=1, typed=["f3a9c1", ""])])
        g.wait_dialog(14)
        g.key(K.Key_Tab)
        g.key(K.Key_Tab)   # off the fields: letters are the buttons'
        g.key(K.Key_C, "c")
        self.done(g)


class Cycle(Case):
    def test_space_cycles(self):
        g = self.gui([send(sample("cycle")), expect(id=15, answer="ok", choices=[1, 0, 0])])
        g.wait_dialog(15)
        self.assertEqual(g.focus().objectName(), "cycle")
        g.key(K.Key_Space, " ")          # / ext4 -> xfs
        g.key(K.Key_Down)
        g.key(K.Key_Space, " ")          # /srv ext4 -> xfs (wraps)
        g.key(K.Key_Down)
        g.key(K.Key_Space, " ")          # /boot/efi: nothing to have
        g.key(K.Key_Return)
        self.done(g)


class Shell(Case):
    def test_back_answers_ok(self):
        g = self.gui([send({"type": "shell", "id": 16}), expect(id=16, answer="ok"), send(sample("menu")),
                      expect(id=1, answer="back")])
        g.wait_view("shell")
        self.assertEqual(g.focus().property("text"), "Back")
        g.key(K.Key_Return)
        g.wait_dialog(1)
        g.key(K.Key_Escape)
        self.done(g)

    def test_text_console_quits_then_hooks(self):
        g = self.gui([send({"type": "shell", "id": 16})], end=False)
        g.wait_view("shell")
        g.key(K.Key_T, "t")
        harness.wait(lambda: g.rec.calls == ["text_console"], what="the hook")
        self.assertFalse(g.child.running())
        self.assertEqual(g.answers()[-1], {"id": 16, "answer": "quit"})


class Ending(Case):
    def test_crash_then_restart(self):
        g = self.gui([send(sample("menu")), {"sleep": 600},
                      {"stderr": "thread 'main' panicked at x.rs:1:1\n\x1b[31mred\n"}, {"exit": 101}])
        g.wait_dialog(1)
        g.wait_view("fatal")
        harness.wait(lambda: g.bridge.fatal.get("ended"), what="ended")
        f = g.bridge.fatal
        self.assertEqual(f["code"], 101)
        self.assertIn("crashed", g.find("endWords").property("text"))
        self.assertIn("panicked", f["stderr"])
        self.assertIn("?[31mred", f["stderr"])
        self.assertEqual(g.focus().property("text"), "Restart")
        g.key(K.Key_Return)
        g.wait_dialog(1)   # a new bko-rescue, from the first screen
        self.assertEqual(len([m for m in g.received() if m.get("type") == "hello"]), 2)

    def killed(self):
        g = self.gui([send(sample("menu")), {"sleep": 300}, {"kill": signal.SIGKILL}])
        g.wait_view("fatal")
        harness.wait(lambda: g.bridge.fatal.get("ended"), what="ended")
        return g

    def asking(self, g):
        return g.find("rebootWords").property("visible")

    def test_signal_and_reboot_asks_first(self):
        g = self.killed()
        self.assertIn("signal 9", g.bridge.fatal["words"])
        g.key(K.Key_B, "b")
        harness.pump(60)
        self.assertEqual(g.rec.calls, [], "b alone must not reboot")
        self.assertEqual(g.bridge.view, "fatal")
        self.assertTrue(self.asking(g))
        self.assertFalse(g.find("endWords").property("visible"))
        self.assertIn("Esc: cancel", g.find("keyLine").property("text"))
        self.assertEqual(g.focus().property("text"), "Cancel")
        g.key(K.Key_B, "b")   # a second b isn't a yes either
        harness.pump(60)
        self.assertEqual(g.rec.calls, [])
        self.assertTrue(self.asking(g))
        g.key(K.Key_Tab)
        self.assertEqual(g.focus().property("text"), "Reboot")
        g.key(K.Key_Return)
        self.assertEqual(g.rec.calls, ["reboot"])

    def test_reboot_cancel_and_esc_go_back(self):
        g = self.killed()
        g.key(K.Key_B, "b")
        harness.pump(60)
        g.key(K.Key_Return)   # on Cancel
        harness.pump(60)
        self.assertFalse(self.asking(g))
        self.assertTrue(g.find("endWords").property("visible"))
        self.assertIn("b: reboot", g.find("keyLine").property("text"))
        self.assertEqual(g.focus().property("text"), "Reboot")
        g.key(K.Key_Return)   # Reboot on the end screen: asks again
        harness.pump(60)
        self.assertTrue(self.asking(g))
        g.key(K.Key_Escape)
        harness.pump(60)
        self.assertFalse(self.asking(g))
        self.assertEqual(g.rec.calls, [])
        self.assertEqual(g.bridge.view, "fatal")
        g.key(K.Key_R, "r")   # the end screen's letters work again
        harness.wait(lambda: len([m for m in g.received() if m.get("type") == "hello"]) == 2, 8000, "a second hello")

    def test_reboot_by_clicks(self):
        g = self.killed()
        g.click(g.find("button:reboot"))
        harness.pump(60)
        self.assertEqual(g.rec.calls, [])
        self.assertTrue(self.asking(g))
        g.click(g.find("button:cancel"))
        harness.pump(60)
        self.assertFalse(self.asking(g))
        g.click(g.find("button:reboot"))
        harness.pump(60)
        g.click(g.find("button:reboot-now"))
        self.assertEqual(g.rec.calls, ["reboot"])

    def test_reboot_while_stopping_waits_for_the_end(self):
        g = self.gui([send(sample("menu")), send({"type": "error", "id": 1, "why": "bad field pick"}),
                      {"sleep": 1500}, {"exit": 0}], end=False)
        g.wait_view("fatal")
        self.assertFalse(g.bridge.fatal.get("ended"))
        g.key(K.Key_B, "b")
        harness.pump(60)
        self.assertIn("ends first", g.find("rebootWords").property("text"))
        g.key(K.Key_Tab)
        g.key(K.Key_Return)
        self.assertEqual(g.rec.calls, [])
        harness.wait(lambda: g.rec.calls == ["reboot"], 8000, "the hook after the end")
        self.assertFalse(g.child.running())

    def test_finished(self):
        g = self.gui([send({"type": "bye", "why": "done", "code": 0}), {"exit": 0}])
        g.wait_view("fatal")
        harness.wait(lambda: g.bridge.fatal.get("ended"), what="ended")
        self.assertEqual(g.bridge.fatal["words"], "finished")
        self.assertEqual(g.bridge.fatal["bye"]["why"], "done")

    def test_restart_while_stopping_waits_for_the_end(self):
        # An `error` makes the GUI quit bko-rescue, which takes its time
        # (here 1.5 s); Restart pressed meanwhile starts the new one after.
        g = self.gui([send(sample("menu")), send({"type": "error", "id": 1, "why": "bad field pick"}),
                      {"sleep": 1500}, {"exit": 0}], end=False)
        g.wait_view("fatal")
        self.assertFalse(g.bridge.fatal.get("ended"))
        self.assertEqual(g.focus().property("text"), "Restart")
        g.key(K.Key_Return)
        harness.wait(lambda: g.bridge.fatal.get("restarting"), 2000, "restarting")
        self.assertIn("Restarting once", g.find("endWords").property("text"))
        # A new bko-rescue (the same script: it errs again at once).
        harness.wait(lambda: len([m for m in g.received() if m.get("type") == "hello"]) == 2, 8000, "a second hello")

    def test_the_end_of_a_long_stderr_shows(self):
        err = "".join("line %d of the log\n" % i for i in range(1, 81)) + "thread 'main' panicked at the end\n"
        g = self.gui([{"stderr": err}, {"exit": 101}])
        g.wait_view("fatal")
        harness.wait(lambda: g.bridge.fatal.get("ended"), what="ended")
        harness.pump(60)
        f = g.find("stderrView")
        bottom = f.property("contentHeight") - f.property("height")
        self.assertGreater(bottom, 0)
        self.assertAlmostEqual(f.property("contentY"), bottom, delta=1)
        self.assertIn("panicked at the end", g.bridge.fatal["stderr"])

    def test_dialogs_after_the_end_screen_are_ignored(self):
        g = self.gui([send({"type": "error", "id": 0, "why": "x"}), send(sample("menu"))], end=False)
        g.wait_view("fatal")
        harness.pump(300)
        self.assertEqual(g.bridge.view, "fatal")

    def test_version_mismatch(self):
        g = Gui([send({"bko_rescue_ui": 2, "type": "hello", "program": "bko-rescue", "version": "9"}),
                 {"read": True}, {"exit": 3}])
        self.addCleanup(g.close)
        g.wait_view("fatal")
        harness.wait(lambda: g.bridge.fatal.get("ended"), what="ended")
        self.assertEqual(g.bridge.fatal["fault"], "This bko-rescue-gui speaks version 1; bko-rescue speaks 2.")
        self.assertEqual(g.received()[0]["type"], "hello")   # ours, sent anyway

    def test_junk_line(self):
        g = self.gui([{"raw": "this is not json"}], end=False)
        g.wait_view("fatal")
        harness.wait(lambda: g.bridge.fatal.get("ended"), 15000, "ended")
        self.assertEqual(g.bridge.fatal["fault"], "not json")
        self.assertEqual(g.answers()[-1].get("answer"), "quit")

    def test_unknown_type(self):
        g = self.gui([send({"type": "dance", "id": 1})], end=False)
        g.wait_view("fatal")
        self.assertEqual(g.bridge.fatal["fault"], "unknown type")

    def test_error_from_rescue(self):
        g = self.gui([send(sample("menu")), {"read": True}, send({"type": "error", "id": 1, "why": "bad field pick"})],
                     end=False)
        g.wait_dialog(1)
        g.key(K.Key_Return)
        g.wait_view("fatal")
        self.assertIn("bad field pick", g.bridge.fatal["fault"])

    def test_cannot_start(self):
        g = Gui(None)
        self.addCleanup(g.close)
        from bko_rescue_gui.child import Child
        c = Child("/nonexistent/bko-rescue", [])
        c.ended.connect(g.bridge.on_ended)
        c.start()
        g.wait_view("fatal")
        self.assertIn("could not be started", g.bridge.fatal["words"])

    def test_window_close_quits_child(self):
        g = self.gui([send(sample("menu"))], end=False)
        g.wait_dialog(1)
        g.win.close()
        harness.wait(lambda: g.rec.calls == ["closed"], what="closed")
        self.assertEqual(g.answers()[-1], {"id": 1, "answer": "quit"})


class Sizes(Case):
    def test_small_screen_scrolls_and_wraps(self):
        g = self.gui([send(sample("review")), {"read": True}], size=(800, 600))
        g.wait_dialog(14)
        # Tab to the last button: it must be reachable and in the window.
        for _ in range(5):
            g.key(K.Key_Tab)
        it = g.focus()
        self.assertEqual(it.property("text"), "Back")
        # Its width and height, not boundingRect(): PyQt6 has none on QQuickItem.
        p = it.mapToScene(QPointF(it.width(), it.height()))
        self.assertLessEqual(p.y(), 600)
        self.assertLessEqual(p.x(), 800)


class Source(unittest.TestCase):
    """The rules the QML must keep (ui.md, "The look")."""

    def files(self):
        return sorted(QML.glob("*.qml"))

    def test_plain_text_only(self):
        for f in self.files():
            s = f.read_text()
            uses = re.findall(r"(?<![\w.])(Text|Label)\s*\{", s)
            if f.name == "PText.qml":
                self.assertIn("textFormat: Text.PlainText", s)
                continue
            self.assertEqual(uses, [], f.name + ": a Text other than PText")
            self.assertNotIn("textFormat:", s, f.name)

    def test_no_shader_effects(self):
        for f in self.files():
            s = f.read_text()
            for bad in ("ShaderEffect", "MultiEffect", "layer.effect", "layer.enabled", "GraphicalEffects",
                        "DropShadow", "FastBlur", "Qt5Compat"):
                self.assertNotIn(bad, s, f.name)


if __name__ == "__main__":
    unittest.main()
