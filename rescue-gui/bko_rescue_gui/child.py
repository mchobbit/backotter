"""bko-rescue as the GUI's child: a QProcess on three pipes, read by the
event loop (never a blocking read), its stderr kept in memory only.

It does the handshake itself and hands every later message to `message`.
"""

import sys

from PySide6.QtCore import QObject, QProcess, QProcessEnvironment, QTimer, Signal

from . import protocol

STDERR_KEEP = 64 * 1024
QUIT_WAIT_MS = 10_000
# After SIGTERM, which bko-rescue catches: it still releases its mounts and
# wipes its session's files (a restore's job reaped, up to 5 s each), and
# says bye only then.  SIGKILL would cut that off, so it comes late, for a
# bko-rescue that is truly stuck.
KILL_WAIT_MS = 50_000
# The last dialogs whose refusals may quote what was typed.
SECRET_DIALOGS = ("password", "passphrase", "words")


class Child(QObject):
    message = Signal(object)      # a decoded message, after the handshake
    fault = Signal(str)           # bko-rescue said something we don't understand
    ended = Signal(object)        # {"code", "signal", "bye", "start_error", "words", "stderr"}

    def __init__(self, program, args, debug=False, env=None, parent=None):
        """env: the child's whole environment (a dict), or None for the
        GUI's own."""
        super().__init__(parent)
        self.program = program
        self.args = list(args)
        self.debug = debug
        self.env = dict(env) if env is not None else None
        self.proc = None
        self.reader = None
        self.stderr = bytearray()
        self.greeted = False
        self.bye = None
        self.start_error = None
        self.last_id = 0
        self.quitting = False
        self.faulted = False
        self.last_type = None
        self._timers = []

    # ---- life

    def start(self):
        self._cancel_timers()
        self.reader = protocol.LineReader()
        self.stderr = bytearray()
        self.greeted = False
        self.bye = None
        self.start_error = None
        self.last_id = 0
        self.last_type = None
        self.quitting = False
        self.faulted = False
        if self.proc is not None and not self.running():
            self.proc.deleteLater()
        p = QProcess(self)
        p.setProgram(self.program)
        p.setArguments(["--ui=pipe"] + self.args)
        p.setProcessChannelMode(QProcess.ProcessChannelMode.SeparateChannels)
        if self.env is not None:
            e = QProcessEnvironment()
            for k, v in self.env.items():
                e.insert(k, v)
            p.setProcessEnvironment(e)
        p.readyReadStandardOutput.connect(self._on_stdout)
        p.readyReadStandardError.connect(self._on_stderr)
        p.finished.connect(self._on_finished)
        p.errorOccurred.connect(self._on_error)
        self.proc = p
        p.start()

    def running(self):
        return self.proc is not None and self.proc.state() != QProcess.ProcessState.NotRunning

    def pid(self):
        return self.proc.processId() if self.proc else 0

    def quit(self):
        """Send `quit`, close its stdin, then SIGTERM its pid after 10 s and
        SIGKILL 50 s after that (only this child's pid, never by name)."""
        if not self.running() or self.quitting:
            return
        self.quitting = True
        try:
            self.send(protocol.quit_answer(self.last_id))
        except protocol.ProtocolError:
            pass
        self.proc.closeWriteChannel()
        self._later(QUIT_WAIT_MS, self._term)

    def _term(self):
        if self.running():
            self.proc.terminate()
            self._later(KILL_WAIT_MS, self._kill)

    def _kill(self):
        if self.running():
            self.proc.kill()

    def stop_now(self):
        """quit, waiting here (the event loop has ended): `quit` and EOF,
        then SIGTERM, then SIGKILL, as `quit` spaces them."""
        if not self.running():
            return
        self._cancel_timers()
        try:
            self.send(protocol.quit_answer(self.last_id))
        except protocol.ProtocolError:
            pass
        self.proc.closeWriteChannel()
        if self.proc.waitForFinished(QUIT_WAIT_MS):
            return
        self.proc.terminate()
        if self.proc.waitForFinished(KILL_WAIT_MS):
            return
        self.proc.kill()
        self.proc.waitForFinished(2000)

    def _later(self, ms, fn):
        t = QTimer(self)
        t.setSingleShot(True)
        t.timeout.connect(fn)
        t.start(ms)
        self._timers.append(t)

    def _cancel_timers(self):
        for t in self._timers:
            t.stop()
            t.deleteLater()
        self._timers = []

    # ---- writing

    def send(self, obj):
        """One answer line to bko-rescue's stdin.  The encoded bytes are
        wiped after the write (Python's own copies can't be: ui.md,
        "Secrets")."""
        if self.debug:
            print(protocol.debug_line(">", obj), file=sys.stderr, flush=True)
        if not self.running():
            return
        line = bytearray(protocol.encode(obj))
        try:
            self.proc.write(bytes(line))
        finally:
            for i in range(len(line)):
                line[i] = 0

    # ---- reading

    def _on_stdout(self):
        data = bytes(self.proc.readAllStandardOutput())
        if self.faulted:
            return
        try:
            lines = self.reader.feed(data)
        except protocol.ProtocolError as e:
            self._fault(str(e))
            return
        for line in lines:
            try:
                msg = protocol.decode(line)
            except protocol.ProtocolError as e:
                self._fault(str(e))
                return
            if self.debug:
                hide = msg.get("type") == "refused" and self.last_type in SECRET_DIALOGS
                print(protocol.debug_line("<", msg, hide_notice=hide), file=sys.stderr, flush=True)
            if not self.greeted:
                try:
                    protocol.check_hello(msg)
                except protocol.VersionMismatch as e:
                    # Our hello anyway, so bko-rescue ends at once.
                    self.send(protocol.hello())
                    self._fault(e.words())
                    return
                except protocol.ProtocolError as e:
                    self._fault(str(e))
                    return
                self.greeted = True
                self.send(protocol.hello())
                continue
            if msg.get("type") == "bye":
                self.bye = msg
            if isinstance(msg.get("id"), int) and msg.get("type") in protocol.DIALOGS + ("shell",):
                self.last_id = msg["id"]
                self.last_type = msg.get("type")
            self.message.emit(msg)
            if self.faulted:
                return

    def _fault(self, why):
        self.faulted = True
        self.fault.emit(why)
        self.quit()

    def _on_stderr(self):
        self.stderr += bytes(self.proc.readAllStandardError())
        if len(self.stderr) > STDERR_KEEP:
            del self.stderr[:len(self.stderr) - STDERR_KEEP]

    def stderr_tail(self, lines=40):
        text = protocol.scrub(bytes(self.stderr).decode("utf-8", "replace"))
        return "\n".join(text.rstrip("\n").split("\n")[-lines:]) if text else ""

    def _on_error(self, err):
        if err == QProcess.ProcessError.FailedToStart:
            self.start_error = self.proc.errorString()
            self._cancel_timers()
            self.ended.emit(self._end(None, None))

    def _on_finished(self, code, status):
        self._cancel_timers()
        self._on_stderr()
        if status == QProcess.ExitStatus.CrashExit:
            # Qt gives the signal's number as the code of a crashed child.
            info = self._end(None, code or None)
        else:
            info = self._end(code, None)
        self.ended.emit(info)

    def _end(self, code, signal):
        return {
            "code": code,
            "signal": signal,
            "bye": self.bye,
            "start_error": self.start_error,
            "words": protocol.describe_end(code, signal, self.bye, self.start_error),
            "stderr": self.stderr_tail(),
        }
