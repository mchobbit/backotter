"""bko-rescue's pipe protocol, the GUI's side (docs/design/ui.md,
"bko-rescue-gui: the pipe protocol and the skin").  No Qt here, so these
run and are tested anywhere.

One JSON object a line, UTF-8, ended by a newline.  bko-rescue sends
dialogs and a few other messages; the GUI answers each dialog once.
"""

import json
import re

VERSION = 1
PROGRAM = "bko-rescue-gui"
GUI_VERSION = "0.1.0"

# The most a line may hold, each way, newline included.
MAX_FROM_RESCUE = 4 * 1024 * 1024
MAX_TO_RESCUE = 64 * 1024

DIALOGS = ("menu", "radio", "choose", "input", "password", "words", "passphrase",
           "question", "message", "view", "progress", "review", "cycle")
OTHERS = ("hello", "tick", "refused", "error", "shell", "bye")
ANSWERS = ("ok", "back", "shell", "button", "quit")
ACTS = ("ok", "back", "shell", "other")
SECRET_KEYS = ("secret", "secrets")

# Each dialog's fields and what they are when bko-rescue leaves one out
# (unknown fields are ignored; a missing one takes its default, so a
# newer bko-rescue that drops an optional field still draws).
_DEFAULTS = {
    "menu": {"text": "", "items": [], "start": 0, "focus_button": None, "after": "", "notice": None},
    "radio": {"text": "", "items": [], "chosen": None, "none": "", "after": "", "try_it": None,
              "blocked": [], "live": False},
    "choose": {"text": "", "items": [], "chosen": None, "none": "", "between": "", "value": "",
               "focus_field": False, "after": ""},
    "input": {"text": "", "value": "", "max": 256, "label": None, "after": "", "notice": None},
    "password": {"text": "", "after": ""},
    "words": {"text": "", "after": "", "count": 12, "unique": 4, "word_max": 8, "list": []},
    "passphrase": {"text": "", "labels": [], "after": "", "notice": None},
    "question": {"text": "", "yes": "Yes", "no": "No", "no_first": False, "esc_no": False},
    "message": {"text": "", "focus": 0, "esc_back": False},
    "view": {"lines": []},
    "progress": {"text": "", "after": "", "hidden": []},
    "review": {"text": "", "rows": [], "after": "", "blocked": None, "notice": None, "typed": []},
    "cycle": {"text": "", "rows": [], "after": "", "as_was": "", "changed": "", "cant": ""},
}
# Fields that must be lists when given (the shapes QML walks).
_LISTS = ("items", "labels", "lines", "hidden", "rows", "typed", "list", "buttons")
_CHROME = {"screen": "", "title": "", "keys": None, "first": False, "banner": ""}


class ProtocolError(Exception):
    """bko-rescue sent something this GUI doesn't understand, or the GUI
    was about to send something it mustn't.  The message names the fault,
    never the line (it may hold a secret)."""


class VersionMismatch(ProtocolError):
    def __init__(self, theirs):
        super().__init__("version")
        self.theirs = theirs

    def words(self):
        return ("This bko-rescue-gui speaks version %d; bko-rescue speaks %s."
                % (VERSION, self.theirs if self.theirs is not None else "no version"))


class LineReader:
    """Splits bytes from bko-rescue into lines; a line over the cap is a
    fault, raised once its cap is passed (not when its newline comes)."""

    def __init__(self, cap=MAX_FROM_RESCUE):
        self.cap = cap
        self.buf = bytearray()

    def feed(self, data):
        self.buf += data
        lines = []
        while True:
            i = self.buf.find(b"\n")
            if i < 0:
                break
            if i + 1 > self.cap:
                raise ProtocolError("too long")
            lines.append(bytes(self.buf[:i]))
            del self.buf[:i + 1]
        if len(self.buf) >= self.cap:
            raise ProtocolError("too long")
        return lines


def decode(line):
    """One line (without its newline) to a message dict, checked."""
    try:
        s = line.decode("utf-8")
    except UnicodeDecodeError:
        raise ProtocolError("not utf-8") from None
    try:
        msg = json.loads(s)
    except ValueError:
        raise ProtocolError("not json") from None
    if not isinstance(msg, dict):
        raise ProtocolError("not an object")
    t = msg.get("type")
    if t not in DIALOGS and t not in OTHERS:
        raise ProtocolError("unknown type")
    if t in DIALOGS:
        return normalize(msg)
    if t in ("tick", "refused", "shell") and not _is_int(msg.get("id")):
        raise ProtocolError("bad field id")
    return msg


def _is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def normalize(msg):
    """A dialog with every field the skin reads, missing ones defaulted."""
    t = msg["type"]
    if not _is_int(msg.get("id")):
        raise ProtocolError("bad field id")
    out = dict(_DEFAULTS[t])
    out.update(msg)
    chrome = msg.get("chrome")
    if not isinstance(chrome, dict):
        raise ProtocolError("bad field chrome")
    c = dict(_CHROME)
    c.update(chrome)
    out["chrome"] = c
    out.setdefault("buttons", [])
    for k in _LISTS:
        if k in out and not isinstance(out[k], list):
            raise ProtocolError("bad field " + k)
    # Radio's `blocked` is [[row, why]]; Review's is a line or null.
    if t == "radio" and not isinstance(out["blocked"], list):
        raise ProtocolError("bad field blocked")
    if t == "review" and out["blocked"] is not None and not isinstance(out["blocked"], str):
        raise ProtocolError("bad field blocked")
    for b in out["buttons"] + out.get("hidden", []):
        if not isinstance(b, dict) or b.get("act") not in ACTS:
            raise ProtocolError("bad field buttons")
        if b["act"] == "other" and not _is_int(b.get("n")):
            raise ProtocolError("bad field buttons")
        b.setdefault("label", "")
        b.setdefault("key", None)
    for k in ("text", "after"):
        if not isinstance(out.get(k, ""), str):
            raise ProtocolError("bad field " + k)
    return out


def hello():
    return {"bko_rescue_ui": VERSION, "type": "hello", "program": PROGRAM, "version": GUI_VERSION}


def check_hello(msg):
    """bko-rescue's first message: its hello, of our version."""
    if msg.get("type") != "hello":
        raise ProtocolError("no hello")
    v = msg.get("bko_rescue_ui")
    if v != VERSION:
        raise VersionMismatch(v)
    return msg


def encode(obj):
    """An answer to one line of bytes.  Raises rather than send a line
    bko-rescue would drop."""
    b = (json.dumps(obj, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n").encode("utf-8")
    if len(b) > MAX_TO_RESCUE:
        raise ProtocolError("too long")
    return b


# What `ok` carries, by dialog: the payload's keys.
OK_PAYLOAD = {
    "menu": ("pick",), "radio": ("pick",), "choose": ("pick", "typed"), "input": ("text",),
    "password": ("secret",), "words": ("secrets",), "passphrase": ("secrets",),
    "question": ("yes",), "message": (), "view": (), "progress": (), "review": ("typed",),
    "cycle": ("choices",),
}


def answer(dialog, kind, payload=None, n=None):
    """The answer to `dialog` (a normalized message): kind one of ANSWERS.
    Review's answers all carry `typed` (payload's), so Commands and Back
    keep what was typed."""
    if kind not in ANSWERS:
        raise ProtocolError("unknown answer")
    payload = payload or {}
    a = {"id": dialog["id"] if dialog else 0, "answer": kind}
    if kind == "ok":
        keys = OK_PAYLOAD[dialog["type"]]
        for k in keys:
            if k in payload:
                a[k] = payload[k]
    elif kind == "button":
        if not _is_int(n):
            raise ProtocolError("bad field n")
        a["n"] = n
    if dialog and dialog["type"] == "review" and kind != "quit":
        a["typed"] = [str(t) for t in payload.get("typed", [])]
    return a


def button_answer(dialog, button, payload=None):
    """The answer pressing `button` gives."""
    act = button.get("act")
    if act == "ok":
        return answer(dialog, "ok", payload)
    if act == "back":
        return answer(dialog, "back", payload)
    if act == "shell":
        return answer(dialog, "shell", payload)
    return answer(dialog, "button", payload, n=button.get("n"))


def moved(dialog_id, row):
    return {"id": dialog_id, "moved": row}


def quit_answer(dialog_id):
    return {"id": dialog_id or 0, "answer": "quit"}


def redact(obj):
    """A copy safe to log: every secret shown as its length only."""
    if isinstance(obj, dict):
        out = {}
        for k, v in obj.items():
            if k == "secret" and isinstance(v, str):
                out[k] = "<%d chars>" % len(v)
            elif k == "secrets" and isinstance(v, list):
                out[k] = ["<%d chars>" % len(s) if isinstance(s, str) else "<?>" for s in v]
            else:
                out[k] = redact(v)
        return out
    if isinstance(obj, list):
        return [redact(v) for v in obj]
    return obj


def debug_line(direction, obj, hide_notice=False):
    """What --debug prints for one message: redacted, the words list cut;
    with hide_notice (a refusal of a password, passphrase or the words,
    which may name what was typed) its notice as its length only."""
    r = redact(obj)
    if hide_notice and isinstance(r, dict) and isinstance(r.get("notice"), str):
        r["notice"] = "<%d chars>" % len(r["notice"])
    if isinstance(r, dict) and isinstance(r.get("list"), list) and len(r["list"]) > 4:
        r["list"] = r["list"][:3] + ["... %d words" % len(r["list"])]
    return "%s %s" % (direction, json.dumps(r, ensure_ascii=False, separators=(",", ":")))


def matches(typed, expect):
    """ui.rs's `matches`: case and spaces aside, a display-only tick."""
    def norm(s):
        return "".join(c for c in s if not c.isspace()).lower()
    e = norm(expect)
    return bool(e) and norm(typed) == e


def describe_end(code, signal=None, bye=None, start_error=None):
    """The fatal screen's words for how bko-rescue ended."""
    if start_error:
        return "could not be started: " + start_error
    why = (bye or {}).get("why")
    if signal:
        return "stopped by signal %d (exit %d)" % (signal, 128 + signal)
    if code == 0:
        return "finished"
    if code == 101:
        return "crashed (exit 101, a Rust panic)"
    if code == 3:
        if why == "version":
            return "the protocol versions differ (exit 3)"
        if why == "faults":
            return "too many bad answers in a row (exit 3)"
        return "the handshake failed or too many bad answers (exit 3)"
    if code is not None and code > 128:
        return "stopped by signal %d (exit %d)" % (code - 128, code)
    if code is None:
        return "ended abnormally"
    return "exited with code %s" % code


def scrub(text):
    """Stderr for the screen: controls but newline and tab shown as ?."""
    return "".join(c if (c == "\n" or c == "\t" or (ord(c) >= 32 and ord(c) != 127 and not 0x80 <= ord(c) < 0xa0))
                   else "?" for c in text)


def is_mono(paragraph):
    """Whether a paragraph is lined up with spaces (open question 2): a
    run of three spaces after a character, or two after one that doesn't
    end a sentence.  Two after `.` `?` `!` `:` is prose.  The restore's
    stages are too, from the start: `[ ] Make partitions` has nothing after
    it before that stage runs."""
    lines = paragraph.split("\n")
    if sum(re.match(r" *\[[ >x~!-]\] ", line) is not None for line in lines) > 1:
        return True
    for line in lines:
        s = line.lstrip(" ")
        i = s.find("  ")
        while i > 0:
            if s[i - 1] not in ".?!:" or s.startswith("   ", i):
                return True
            i = s.find("  ", i + 2)
    return False
