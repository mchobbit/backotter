"""The window's size under X without a window manager (docs/design/ui.md,
"FreeBSD on Xorg (BSD step 3)", "The skin's size").

A full-screen request is only a request: with no window manager nobody
grants it, so on Qt's `xcb` platform the skin gives its window the
screen's geometry itself.  Under a Wayland compositor (Linux's cage) and
offscreen nothing here is used.
"""

import ctypes
import ctypes.util
import sys

# The smallest size the look was designed for.
SMALLEST = (800, 600)


def x_root_size():
    """X's own size of the screen, in its pixels, as (width, height), or
    None: from libX11, for a server whose screen Qt sees as 0x0 (OpenBSD's
    wsfb).  Qt's xcb plugin links libX11, so it is there when this runs."""
    x = None
    for name in ("libX11.so.6", ctypes.util.find_library("X11"), "libX11.so"):
        try:
            x = ctypes.CDLL(name) if name else None
        except OSError:
            continue
        if x is not None:
            break
    if x is None:
        return None
    x.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x.XOpenDisplay.restype = ctypes.c_void_p
    x.XCloseDisplay.argtypes = [ctypes.c_void_p]
    x.XDefaultScreen.argtypes = [ctypes.c_void_p]
    for f in (x.XDisplayWidth, x.XDisplayHeight):
        f.argtypes = [ctypes.c_void_p, ctypes.c_int]
    display = x.XOpenDisplay(None)
    if not display:
        return None
    try:
        n = x.XDefaultScreen(display)
        size = x.XDisplayWidth(display, n), x.XDisplayHeight(display, n)
    finally:
        x.XCloseDisplay(display)
    return size if min(size) > 0 else None


def geometry(screen, ratio, err=None):
    """The primary screen's (x, y, width, height) in Qt's pixels: what
    Qt says, or X's root size where Qt says 0x0 (ratio: the window's
    device pixel ratio, which X knows nothing of).  None, and a line on
    stderr, when neither knows."""
    g = screen.geometry() if screen is not None else None
    if g is not None and g.width() > 0 and g.height() > 0:
        return g.x(), g.y(), g.width(), g.height()
    size = x_root_size()
    if size:
        return 0, 0, int(size[0] / ratio), int(size[1] / ratio)
    print("bko-rescue-gui: warning: Qt and X give no screen size; the window stays 1024x768",
          file=err or sys.stderr, flush=True)
    return None
