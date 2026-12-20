"""The one place bko-rescue-gui imports Qt from: PySide6 or PyQt6
(docs/design/ui.md, "bko-rescue-gui: the pipe protocol and the skin",
"The Qt binding").  Every other module, the tests' too, imports Qt names
from here; tests/test_protocol.py fails on a direct import.

The binding: BKO_QT_BINDING=pyside6 or pyqt6 forces one (and fails if it
is missing); otherwise PySide6 if it imports, else PyQt6.  PySide6 is the
Linux stick's and FreeBSD's; OpenBSD 8.0 packages both (pyside6 6.11.2,
py3-qt6 6.11.0); NetBSD only PyQt6 (PySide6 is in pkgsrc-wip only).

What differs between the two, and what this module does about it:
- Signal/Slot/Property are pyqtSignal/pyqtSlot/pyqtProperty in PyQt6:
  exported under PySide6's names.  Both take C++ type names as strings
  ("QVariant") and Slot's result=.
- An exception in a slot Qt calls: PySide6 prints it and goes on; PyQt6
  calls qFatal (an abort) when sys.excepthook is Python's default.
  `uniform_exceptions()` installs a hook that prints, so both go on the
  same way; the tests' harness installs its own, which records.
- QImage.constBits() is a sized memoryview in PySide6 and a sip.voidptr
  without a size in PyQt6: `image_bytes()` gives bytes from either.
- QQuickItem.boundingRect() is missing in PyQt6: use width() and height().
- QFontDatabase's families(), systemFont() and isFixedPitch() and
  QFont.insertSubstitution() (fonts.py) are static in both;
  QFontMetrics.inFontUcs4() takes an int in both.
- QTest (tests only) is loaded on first use, so the stick's runtime
  needs no QtTest library.
- The rest is the same in both for what the skin uses: Qt 6's scoped
  enums (Qt.Key.Key_Down, QProcess.ProcessState.NotRunning), exec(),
  QByteArray from QProcess's reads (bytes() of it), a QJSValue for a JS
  object passed as a "QVariant" argument (bridge.plain converts it), a
  dict or list returned through a "QVariant" property (a JS object or
  array in QML).
"""

import os
import sys

BINDINGS = ("pyside6", "pyqt6")


def _choose():
    want = os.environ.get("BKO_QT_BINDING", "").strip().lower()
    if want and want not in BINDINGS:
        raise ImportError("BKO_QT_BINDING=%s: not one of %s" % (want, ", ".join(BINDINGS)))
    errors = []
    for name in ([want] if want else BINDINGS):
        try:
            if name == "pyside6":
                import PySide6  # noqa: F401
            else:
                import PyQt6  # noqa: F401
            return name
        except ImportError as e:
            errors.append("%s: %s" % (name, e))
    raise ImportError("no Qt binding (PySide6 or PyQt6): " + "; ".join(errors))


BINDING = _choose()

if BINDING == "pyside6":
    import PySide6 as _pkg
    from PySide6 import QtQuick  # noqa: F401  (the QML root is then a QQuickWindow)
    from PySide6.QtCore import (  # noqa: F401
        Property, QEvent, QObject, QPointF, QProcess, QProcessEnvironment, Qt, QTimer,
        Signal, Slot, qInstallMessageHandler, qVersion)
    from PySide6.QtGui import QFont, QFontDatabase, QFontInfo, QFontMetrics, QGuiApplication, QImage, QKeyEvent, qRgb  # noqa: F401
    from PySide6.QtQml import QJSEngine, QJSValue, QQmlApplicationEngine  # noqa: F401
    from PySide6.QtQuick import QQuickItem, QQuickWindow  # noqa: F401
    BINDING_VERSION = _pkg.__version__
else:
    from PyQt6 import QtQuick  # noqa: F401
    from PyQt6.QtCore import (  # noqa: F401
        PYQT_VERSION_STR, QEvent, QObject, QPointF, QProcess, QProcessEnvironment, Qt, QTimer,
        qInstallMessageHandler, qVersion)
    from PyQt6.QtCore import pyqtProperty as Property  # noqa: F401
    from PyQt6.QtCore import pyqtSignal as Signal  # noqa: F401
    from PyQt6.QtCore import pyqtSlot as Slot  # noqa: F401
    from PyQt6.QtGui import QFont, QFontDatabase, QFontInfo, QFontMetrics, QGuiApplication, QImage, QKeyEvent, qRgb  # noqa: F401
    from PyQt6.QtQml import QJSEngine, QJSValue, QQmlApplicationEngine  # noqa: F401
    from PyQt6.QtQuick import QQuickItem, QQuickWindow  # noqa: F401
    BINDING_VERSION = PYQT_VERSION_STR


def describe():
    """'pyside6 6.12.1, Qt 6.12.1': the binding and the Qt it runs on."""
    return "%s %s, Qt %s" % (BINDING, BINDING_VERSION, qVersion())


def image_bytes(img):
    """A QImage's pixels as bytes (sizeInBytes() of them)."""
    bits = img.constBits()
    if BINDING == "pyqt6":
        bits.setsize(img.sizeInBytes())
    return bytes(bits)


def uniform_exceptions():
    """An exception in a slot is printed and the event loop goes on, in
    PyQt6 as in PySide6 (PyQt6 would abort)."""
    if sys.excepthook is sys.__excepthook__:
        sys.excepthook = lambda t, v, tb: sys.__excepthook__(t, v, tb)


def __getattr__(name):
    if name == "QTest":
        if BINDING == "pyside6":
            from PySide6.QtTest import QTest
        else:
            from PyQt6.QtTest import QTest
        globals()["QTest"] = QTest
        return QTest
    raise AttributeError("module %r has no attribute %r" % (__name__, name))
