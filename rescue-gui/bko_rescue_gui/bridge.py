"""The one object QML sees.  It holds the dialog bko-rescue sent and turns
the QML side's presses into answers.  It never holds a secret in a
property: `answer()` encodes and writes it at once.

`view` is what Main.qml shows: starting, dialog, shell, fatal.
"""

from PySide6.QtCore import Property, QObject, QTimer, Signal, Slot
from PySide6.QtQml import QJSValue

from . import protocol

WORKING_AFTER_MS = 400


class Hooks:
    """What Reboot and Text console do.  In this slice they only call
    these (main.py's end the GUI with 20 or 21, for RT13's launcher)."""

    def __init__(self, reboot=None, text_console=None, closed=None):
        self.reboot = reboot or (lambda: None)
        self.text_console = text_console or (lambda: None)
        self.closed = closed or (lambda: None)


def plain(v):
    """What QML passed, as plain Python: a JS object a dict, an array a
    list, a whole number an int (JS numbers come as floats, and an answer's
    `pick` or `n` must be an integer on the wire)."""
    if isinstance(v, QJSValue):
        v = v.toVariant()
    if isinstance(v, dict):
        return {str(k): plain(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [plain(x) for x in v]
    if isinstance(v, float) and v.is_integer():
        return int(v)
    if isinstance(v, str):
        # A lone surrogate (a paste) can't be UTF-8: dropped, as a control is.
        return "".join(c for c in v if not 0xD800 <= ord(c) <= 0xDFFF)
    return v


class Bridge(QObject):
    viewChanged = Signal()
    dialogChanged = Signal()
    noticeChanged = Signal()
    busyChanged = Signal()
    workingChanged = Signal()
    progressChanged = Signal()
    fatalChanged = Signal()
    refused = Signal(str)

    def __init__(self, child=None, hooks=None, parent=None):
        super().__init__(parent)
        self.child = child
        self.hooks = hooks or Hooks()
        self._view = "starting"
        self._dialog = {}
        self._notice = ""
        self._busy = False
        self._working = False
        self._prog = {"text": "", "pct": -1, "line": "", "done": False}
        self._fatal = {}
        self._shell_id = 0
        self._after_end = None   # what to do once the child has gone
        self.sent = []           # answers sent, redacted (tests read it)
        self._wt = QTimer(self)
        self._wt.setSingleShot(True)
        self._wt.timeout.connect(self._show_working)
        if child is not None:
            child.message.connect(self.on_message)
            child.fault.connect(self.on_fault)
            child.ended.connect(self.on_ended)

    # ---- properties

    def _set(self, name, value, signal):
        if getattr(self, name) != value:
            setattr(self, name, value)
            signal.emit()

    view = Property(str, lambda s: s._view, notify=viewChanged)
    dialog = Property("QVariant", lambda s: s._dialog, notify=dialogChanged)
    notice = Property(str, lambda s: s._notice, notify=noticeChanged)
    busy = Property(bool, lambda s: s._busy, notify=busyChanged)
    working = Property(bool, lambda s: s._working, notify=workingChanged)
    progress = Property("QVariant", lambda s: s._prog, notify=progressChanged)
    fatal = Property("QVariant", lambda s: s._fatal, notify=fatalChanged)

    def _set_busy(self, b):
        self._set("_busy", b, self.busyChanged)
        if b:
            self._wt.start(WORKING_AFTER_MS)
        else:
            self._wt.stop()
            self._set("_working", False, self.workingChanged)

    def _show_working(self):
        if self._busy:
            self._set("_working", True, self.workingChanged)

    # ---- from bko-rescue

    @Slot(object)
    def on_message(self, msg):
        t = msg.get("type")
        if self._fatal:
            # The end screen stays: a dialog sent while quitting is moot.
            return
        if t in protocol.DIALOGS:
            self._dialog = msg
            self._notice = ""
            if t == "progress":
                self._prog = {"text": msg.get("text", ""), "pct": -1, "line": "", "done": False}
                self.progressChanged.emit()
            self._set_busy(False)
            self.noticeChanged.emit()
            self._set("_view", "dialog", self.viewChanged)
            self.dialogChanged.emit()
        elif t == "tick":
            if msg.get("id") != self._dialog.get("id") or self._dialog.get("type") != "progress":
                return
            p = dict(self._prog)
            if msg.get("done"):
                p["done"] = True
            else:
                if msg.get("text") is not None:
                    p["text"] = msg["text"]
                pct = msg.get("pct")
                p["pct"] = pct if isinstance(pct, int) and not isinstance(pct, bool) else -1
                p["line"] = msg.get("line") or ""
            self._prog = p
            self.progressChanged.emit()
        elif t == "refused":
            if msg.get("id") != self._dialog.get("id"):
                return
            self._notice = msg.get("notice") or ""
            self._set_busy(False)
            self.noticeChanged.emit()
            self.refused.emit(self._notice)
        elif t == "error":
            # An answer no person could have given: our own bug.
            self.on_fault("bko-rescue refused this GUI's answer: " + str(msg.get("why", "?")))
            if self.child is not None:
                self.child.quit()
        elif t == "shell":
            self._shell_id = msg["id"]
            self._set_busy(False)
            self._set("_view", "shell", self.viewChanged)
        # hello is the child's; bye is kept by the child for the end screen.

    @Slot(str)
    def on_fault(self, why):
        if self._fatal.get("fault"):
            return
        self._fatal = {"fault": why, "words": "", "stderr": "", "ended": False}
        self.fatalChanged.emit()
        self._set_busy(False)
        self._set("_view", "fatal", self.viewChanged)

    @Slot(object)
    def on_ended(self, info):
        f = dict(info)
        f["fault"] = self._fatal.get("fault", "") if self._view == "fatal" else ""
        f["ended"] = True
        self._fatal = f
        self.fatalChanged.emit()
        self._set_busy(False)
        self._set("_view", "fatal", self.viewChanged)
        then, self._after_end = self._after_end, None
        if then:
            then()

    # ---- from QML

    def _send(self, obj):
        self.sent.append(protocol.redact(obj))
        if self.child is not None:
            self.child.send(obj)

    @Slot(str, "QVariant")
    def answer(self, kind, payload):
        """kind: ok, back, shell; payload the dialog's (pick, text,
        secret, secrets, yes, typed, choices)."""
        if self._view != "dialog" or self._busy:
            return
        self._send(protocol.answer(self._dialog, kind, plain(payload) or {}))
        self._set_busy(True)

    @Slot("QVariant", "QVariant")
    def press(self, button, payload):
        """A button (or a hidden one, or its letter) was pressed."""
        if self._view != "dialog" or self._busy:
            return
        self._send(protocol.button_answer(self._dialog, plain(button), plain(payload) or {}))
        self._set_busy(True)

    @Slot(int)
    def moved(self, row):
        if self._view == "dialog" and not self._busy and self._dialog.get("type") == "radio" \
                and self._dialog.get("live"):
            self._send(protocol.moved(self._dialog["id"], row))

    @Slot()
    def shellBack(self):
        if self._view == "shell":
            self._send({"id": self._shell_id, "answer": "ok"})
            self._set_busy(True)
            self._set("_view", "starting", self.viewChanged)

    @Slot()
    def textConsole(self):
        self._leave(self.hooks.text_console)

    @Slot()
    def reboot(self):
        self._leave(self.hooks.reboot)

    @Slot()
    def restart(self):
        """A new bko-rescue from the first screen; while the old one is
        still ending (wiping its files), once it has ended."""
        if self.child is None:
            return
        if self.child.running():
            self._after_end = self._really_restart
            f = dict(self._fatal)
            f["restarting"] = True
            self._fatal = f
            self.fatalChanged.emit()
            self.child.quit()
            return
        self._really_restart()

    def _really_restart(self):
        self._fatal = {}
        self.fatalChanged.emit()
        self._dialog = {}
        self._set_busy(False)
        self._set("_view", "starting", self.viewChanged)
        self.child.start()

    @Slot()
    def close(self):
        """The window was closed (development): quit bko-rescue, then go."""
        self._leave(self.hooks.closed)

    def _leave(self, hook):
        if self.child is not None and self.child.running():
            self._after_end = hook
            self._set_busy(True)
            self.child.quit()
        else:
            hook()

    @Slot(str, result=bool)
    def isMono(self, paragraph):
        return protocol.is_mono(paragraph)

    @Slot(str, str, result=bool)
    def matches(self, typed, expect):
        return protocol.matches(typed, expect)
