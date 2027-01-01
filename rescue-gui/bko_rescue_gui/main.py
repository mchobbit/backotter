"""bko-rescue-gui [--rescue PATH] [--size WxH] [--ready-file PATH] [--debug] [-- ARGS]

Starts `bko-rescue --ui=pipe ARGS` and draws its dialogs (docs/design/ui.md,
"bko-rescue-gui: the pipe protocol and the skin").  Exits 20 for Reboot and
21 for Text console (RT13's launcher acts on them), 1 on its own failure,
0 when its window is closed.
"""

import argparse
import os
import resource
import shutil
import sys
from pathlib import Path

QML_DIR = Path(__file__).resolve().parent / "qml"
EXIT_REBOOT = 20
EXIT_TEXT_CONSOLE = 21


def parse(argv):
    p = argparse.ArgumentParser(prog="bko-rescue-gui", description=__doc__.split("\n\n")[1])
    p.add_argument("--rescue", default=None, help="bko-rescue to run (default: the one on PATH)")
    p.add_argument("--size", default=None, help="a WxH window instead of full screen")
    p.add_argument("--ready-file", default=None, metavar="PATH",
                   help="create PATH, empty, once the first frame is on the screen (for a launcher)")
    p.add_argument("--debug", action="store_true", help="every message on stderr, secrets as their length")
    p.add_argument("args", nargs="*", help="after --: passed to bko-rescue after --ui=pipe")
    o = p.parse_args(argv)
    if o.size:
        try:
            w, h = o.size.lower().split("x")
            o.size = (int(w), int(h))
        except ValueError:
            p.error("--size: WxH, as 1024x768")
    return o


def environment():
    """What must be set before Qt starts."""
    os.environ.setdefault("QT_QUICK_BACKEND", "software")
    os.environ.setdefault("QT_QUICK_CONTROLS_STYLE", "Basic")
    # No core dump: a typed secret may be in the GUI's memory.
    try:
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    except (ValueError, OSError):
        pass


def make_engine(app, bridge):
    from .qtcompat import QQmlApplicationEngine
    engine = QQmlApplicationEngine()
    engine.rootContext().setContextProperty("bridge", bridge)
    engine.load(str(QML_DIR / "Main.qml"))
    if not engine.rootObjects():
        return engine, None
    return engine, engine.rootObjects()[0]


def show(window, size, platform, primary):
    """Shows the window: `size` if --size gave one, else full screen on
    `primary`, the primary QScreen.  Returns None, or why it can't."""
    if size:
        window.setWidth(size[0])
        window.setHeight(size[1])
        window.show()
        return None
    if platform != "xcb":
        window.showFullScreen()
        return None
    # X may have no window manager (FreeBSD's launcher runs none): then
    # nobody grants the full-screen request below, and the geometry set
    # here is what fills the screen (screen.py).
    from . import screen
    g = screen.geometry(primary, window.devicePixelRatio())
    if g:
        if g[2] < screen.SMALLEST[0] or g[3] < screen.SMALLEST[1]:
            return "the screen is %dx%d, smaller than %dx%d" % (g[2:] + screen.SMALLEST)
        window.setGeometry(*g)
    window.showFullScreen()
    # Nor does anyone give the window the keyboard: X's focus follows the
    # pointer then, and Qt ignores a focus that comes only from that.
    window.requestActivate()
    return None


def on_first_frame(window, path, failed):
    """Creates `path` when the window's first frame is on the screen.
    `failed` is called, after a line on stderr, if it can't be: a launcher
    would wait for the file in vain, then stop a session in use."""
    def swapped():
        window.frameSwapped.disconnect(swapped)
        try:
            with open(path, "w", encoding="utf-8"):
                pass
        except OSError as e:
            print("bko-rescue-gui: --ready-file: %s" % e, file=sys.stderr, flush=True)
            failed()
    window.frameSwapped.connect(swapped)


def main(argv=None):
    o = parse(sys.argv[1:] if argv is None else argv)
    environment()
    try:
        from . import qtcompat
    except ImportError as e:
        print("bko-rescue-gui: %s" % e, file=sys.stderr)
        return 1
    from .qtcompat import QGuiApplication, QTimer
    qtcompat.uniform_exceptions()
    if o.debug:
        print("bko-rescue-gui: " + qtcompat.describe(), file=sys.stderr, flush=True)
    from .bridge import Bridge, Hooks
    from .child import Child

    rescue = o.rescue or shutil.which("bko-rescue")
    if not rescue:
        print("bko-rescue-gui: no bko-rescue on PATH (--rescue PATH)", file=sys.stderr)
        return 1
    app = QGuiApplication(sys.argv[:1])
    app.setApplicationName("bko-rescue-gui")
    # Theme's fonts, before the QML: a missing one said once, and mapped
    # to one that is there rather than drawn as boxes (fonts.py).
    from . import fonts
    fonts.apply()
    child = Child(rescue, o.args, debug=o.debug)
    hooks = Hooks(reboot=lambda: app.exit(EXIT_REBOOT),
                  text_console=lambda: app.exit(EXIT_TEXT_CONSOLE),
                  closed=lambda: app.exit(0))
    bridge = Bridge(child, hooks)
    engine, window = make_engine(app, bridge)
    if window is None:
        print("bko-rescue-gui: the QML didn't load", file=sys.stderr)
        return 1
    if o.ready_file:
        # Through the event loop: the frame may come before app.exec().
        on_first_frame(window, o.ready_file, lambda: QTimer.singleShot(0, lambda: app.exit(1)))
    problem = show(window, o.size, app.platformName(), app.primaryScreen())
    if problem:
        print("bko-rescue-gui: " + problem, file=sys.stderr)
        del engine    # before the bridge, or the QML complains that it has gone
        return 1
    child.start()
    code = app.exec()
    # Not a SIGKILL at once: bko-rescue wipes its session's files on quit.
    child.stop_now()
    del engine
    return code


if __name__ == "__main__":
    sys.exit(main())
