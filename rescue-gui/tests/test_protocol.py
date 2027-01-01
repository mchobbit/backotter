"""The protocol, no Qt (docs/design/ui.md, "Development and tests", 1).

Every line of the samples decodes: tests/samples.jsonl here and the shared
golden rescue/tests/pipe-samples.jsonl, which pipe.rs's tests write; and
the samples the dialog tests and shots use have the golden's shape.
"""

import ast
import json
import os
import unittest
from pathlib import Path

from bko_rescue_gui import protocol as P

HERE = Path(__file__).resolve().parent
SAMPLES = HERE / "samples.jsonl"
GOLDEN = HERE.parent.parent / "rescue" / "tests" / "pipe-samples.jsonl"
CANARY = "hunter2"


def lines(path):
    return [l for l in path.read_bytes().split(b"\n") if l.strip()]


def samples():
    return [P.decode(l) for l in lines(SAMPLES)]


def dialog(t):
    for m in samples():
        if m["type"] == t:
            return m
    raise KeyError(t)


class Samples(unittest.TestCase):
    def test_every_sample_decodes(self):
        for l in lines(SAMPLES):
            P.decode(l)

    def test_every_type_has_a_sample(self):
        seen = {m["type"] for m in samples()}
        self.assertEqual(set(P.DIALOGS) | set(P.OTHERS), seen)

    def test_shared_golden(self):
        # Not a skip: a golden moved or renamed must not pass unnoticed.
        self.assertTrue(GOLDEN.exists(), "%s is missing" % GOLDEN)
        seen = set()
        for l in lines(GOLDEN):
            seen.add(P.decode(l)["type"])
        self.assertEqual(set(P.DIALOGS) | set(P.OTHERS), seen)

    def test_samples_have_the_goldens_shape(self):
        """samples.jsonl (the dialog tests' and the shots') is written by
        hand: each message has the keys of one of the golden's messages of
        its type, its chrome the golden's chrome keys, and each button the
        keys of a golden button of its act."""
        gold = [P.decode(l) for l in lines(GOLDEN)]
        shapes, chrome, buttons = {}, set(), {}
        for m in gold:
            shapes.setdefault(m["type"], set()).add(frozenset(m))
            if isinstance(m.get("chrome"), dict):
                chrome.add(frozenset(m["chrome"]))
            for b in (m.get("buttons") or []) + (m.get("hidden") or []):
                buttons.setdefault(b.get("act"), set()).add(frozenset(b))
        for m in samples():
            with self.subTest(type=m["type"], id=m.get("id")):
                self.assertIn(frozenset(m), shapes[m["type"]], sorted(m))
                if "chrome" in m:
                    self.assertIn(frozenset(m["chrome"]), chrome)
                for b in (m.get("buttons") or []) + (m.get("hidden") or []):
                    self.assertIn(frozenset(b), buttons.get(b.get("act"), {frozenset(b)}), b)

    def test_hello_first(self):
        self.assertEqual(P.check_hello(samples()[0])["program"], "bko-rescue")


class Decode(unittest.TestCase):
    def fault(self, line, why):
        with self.assertRaises(P.ProtocolError) as c:
            P.decode(line)
        self.assertEqual(str(c.exception), why)

    def test_faults(self):
        self.fault(b"\xff\xfe", "not utf-8")
        self.fault(b"{nope", "not json")
        self.fault(b"[1,2]", "not an object")
        self.fault(b'{"type":"sing"}', "unknown type")
        self.fault(b'{"type":"menu","chrome":{},"buttons":[]}', "bad field id")
        self.fault(b'{"type":"menu","id":true,"chrome":{},"buttons":[]}', "bad field id")
        self.fault(b'{"type":"menu","id":1,"chrome":"x","buttons":[]}', "bad field chrome")
        self.fault(b'{"type":"menu","id":1,"chrome":{},"buttons":[{"act":"fly"}]}', "bad field buttons")
        self.fault(b'{"type":"menu","id":1,"chrome":{},"buttons":[{"act":"other"}]}', "bad field buttons")
        self.fault(b'{"type":"menu","id":1,"chrome":{},"buttons":[],"items":"x"}', "bad field items")
        self.fault(b'{"type":"menu","id":1,"chrome":{},"buttons":[],"text":3}', "bad field text")
        self.fault(b'{"type":"tick","id":"1"}', "bad field id")

    def test_defaults_and_unknown_fields(self):
        m = P.decode(b'{"type":"radio","id":4,"chrome":{"title":"T"},"buttons":[],"future":1}')
        self.assertEqual(m["chrome"]["screen"], "")
        self.assertIsNone(m["chrome"]["keys"])
        self.assertEqual(m["items"], [])
        self.assertIsNone(m["chosen"])
        self.assertFalse(m["live"])
        self.assertEqual(m["future"], 1)

    def test_fault_never_quotes_the_line(self):
        try:
            P.decode(('{"secret":"%s",' % CANARY).encode())
        except P.ProtocolError as e:
            self.assertNotIn(CANARY, str(e))


class Caps(unittest.TestCase):
    def test_reader_splits(self):
        r = P.LineReader()
        self.assertEqual(r.feed(b'{"a":1}\n{"b"'), [b'{"a":1}'])
        self.assertEqual(r.feed(b':2}\n'), [b'{"b":2}'])
        self.assertEqual(r.feed(b''), [])

    def test_reader_cap(self):
        r = P.LineReader(cap=16)
        self.assertEqual(r.feed(b"x" * 15 + b"\n"), [b"x" * 15])
        with self.assertRaises(P.ProtocolError):
            P.LineReader(cap=16).feed(b"x" * 16)
        with self.assertRaises(P.ProtocolError):
            P.LineReader(cap=16).feed(b"x" * 20 + b"\n")

    def test_default_caps(self):
        self.assertEqual(P.MAX_FROM_RESCUE, 4 << 20)
        self.assertEqual(P.MAX_TO_RESCUE, 64 << 10)

    def test_encode_cap(self):
        m = dialog("input")
        b = P.encode(P.answer(m, "ok", {"text": "x" * 1000}))
        self.assertTrue(b.endswith(b"\n") and b.count(b"\n") == 1)
        with self.assertRaises(P.ProtocolError):
            P.encode(P.answer(m, "ok", {"text": "x" * (64 << 10)}))

    def test_encode_is_one_line_utf8(self):
        b = P.encode({"id": 1, "answer": "ok", "text": "a\nb\u00e9"})
        self.assertEqual(b.count(b"\n"), 1)
        self.assertIn("\u00e9".encode(), b)


class Hello(unittest.TestCase):
    def test_ours(self):
        self.assertEqual(P.hello(), {"bko_rescue_ui": 1, "type": "hello", "program": "bko-rescue-gui",
                                     "version": "0.1.0"})

    def test_good(self):
        P.check_hello({"bko_rescue_ui": 1, "type": "hello"})

    def test_other_version(self):
        with self.assertRaises(P.VersionMismatch) as c:
            P.check_hello({"bko_rescue_ui": 2, "type": "hello"})
        self.assertEqual(c.exception.words(), "This bko-rescue-gui speaks version 1; bko-rescue speaks 2.")

    def test_not_hello(self):
        with self.assertRaises(P.ProtocolError) as c:
            P.check_hello(dialog("menu"))
        self.assertNotIsInstance(c.exception, P.VersionMismatch)


class Answers(unittest.TestCase):
    def test_ok_payloads(self):
        cases = {
            "menu": ({"pick": 1}, {"pick": 1}),
            "radio": ({"pick": None}, {"pick": None}),
            "input": ({"text": "YES", "junk": 1}, {"text": "YES"}),
            "password": ({"secret": CANARY}, {"secret": CANARY}),
            "words": ({"secrets": ["a"] * 12}, {"secrets": ["a"] * 12}),
            "passphrase": ({"secrets": ["x", "x"]}, {"secrets": ["x", "x"]}),
            "question": ({"yes": False}, {"yes": False}),
            "message": ({"pick": 3}, {}),
            "view": ({}, {}),
            "progress": ({}, {}),
            "review": ({"typed": ["a", "b"]}, {"typed": ["a", "b"]}),
            "cycle": ({"choices": [1, 0, 0]}, {"choices": [1, 0, 0]}),
        }
        for t, (payload, extra) in cases.items():
            m = dialog(t)
            a = P.answer(m, "ok", payload)
            want = {"id": m["id"], "answer": "ok"}
            want.update(extra)
            self.assertEqual(a, want, t)
            json.loads(P.encode(a))

    def test_choose(self):
        m = dialog("choose")
        self.assertEqual(P.answer(m, "ok", {"pick": 1}), {"id": 4, "answer": "ok", "pick": 1})
        # Both go: bko-rescue takes the row when what was typed is blank.
        self.assertEqual(P.answer(m, "ok", {"pick": 1, "typed": "/mnt"}), {"id": 4, "answer": "ok", "pick": 1, "typed": "/mnt"})

    def test_buttons(self):
        m = dialog("password")
        self.assertEqual(P.button_answer(m, m["buttons"][0], {"secret": "s"}), {"id": 6, "answer": "ok", "secret": "s"})
        self.assertEqual(P.button_answer(m, m["buttons"][1]), {"id": 6, "answer": "button", "n": 1})
        self.assertEqual(P.button_answer(m, m["buttons"][2]), {"id": 6, "answer": "back"})
        r = dialog("radio")
        self.assertEqual(P.button_answer(r, r["buttons"][1]), {"id": 2, "answer": "shell"})

    def test_review_always_carries_typed(self):
        m = dialog("review")
        for b in m["buttons"]:
            a = P.button_answer(m, b, {"typed": ["f3a9c1", ""]})
            self.assertEqual(a["typed"], ["f3a9c1", ""], b)
        self.assertEqual(P.answer(m, "shell", {"typed": ["x", "y"]})["typed"], ["x", "y"])
        self.assertNotIn("typed", P.quit_answer(14))

    def test_moved_and_quit(self):
        self.assertEqual(P.moved(3, 2), {"id": 3, "moved": 2})
        self.assertEqual(P.quit_answer(7), {"id": 7, "answer": "quit"})
        self.assertEqual(P.quit_answer(None), {"id": 0, "answer": "quit"})

    def test_bad(self):
        with self.assertRaises(P.ProtocolError):
            P.answer(dialog("menu"), "plain")
        with self.assertRaises(P.ProtocolError):
            P.answer(dialog("menu"), "button", n=None)


class Redaction(unittest.TestCase):
    def test_canary_never_logged(self):
        for a in ({"id": 6, "answer": "ok", "secret": CANARY},
                  {"id": 8, "answer": "ok", "secrets": [CANARY, CANARY]},
                  {"id": 7, "answer": "ok", "secrets": [CANARY] * 12}):
            line = P.debug_line(">", a)
            self.assertNotIn(CANARY, line)
            self.assertIn("<7 chars>", line)

    def test_redact_is_a_copy(self):
        a = {"secret": CANARY}
        P.redact(a)
        self.assertEqual(a["secret"], CANARY)

    def test_a_secret_dialogs_refusal_is_hidden(self):
        r = {"type": "refused", "id": 7, "notice": "Word 11: type more of it (tha: thank, that)."}
        line = P.debug_line("<", r, hide_notice=True)
        self.assertNotIn("tha", line)
        self.assertIn('"notice":"<%d chars>"' % len(r["notice"]), line)
        self.assertIn("tha", P.debug_line("<", r))

    def test_words_list_cut(self):
        self.assertLess(len(P.debug_line("<", dialog("words"))), 2000)


class Words(unittest.TestCase):
    def test_end_words(self):
        self.assertEqual(P.describe_end(0), "finished")
        self.assertIn("signal 9", P.describe_end(None, 9))
        self.assertIn("exit 137", P.describe_end(None, 9))
        self.assertIn("Rust panic", P.describe_end(101))
        self.assertIn("versions", P.describe_end(3, bye={"why": "version"}))
        self.assertIn("bad answers", P.describe_end(3, bye={"why": "faults"}))
        self.assertEqual(P.describe_end(7), "exited with code 7")
        self.assertEqual(P.describe_end(None, None), "ended abnormally")
        self.assertIn("signal 15", P.describe_end(143))
        self.assertIn("could not be started", P.describe_end(None, start_error="No such file"))

    def test_scrub(self):
        self.assertEqual(P.scrub("a\x1b[31mb\tc\n\x07"), "a?[31mb\tc\n?")

    def test_mono(self):
        self.assertFalse(P.is_mono("lovelace had 2 disks.  Choose a disk."))
        self.assertTrue(P.is_mono("Not used:     CT1000P3PSSD8, 1.00 TB"))
        self.assertTrue(P.is_mono("lovelace   2 backups"))
        self.assertFalse(P.is_mono("  sftp://nas.local/backotter/lovelace"))
        self.assertFalse(P.is_mono("plain text"))
        self.assertTrue(P.is_mono("  [ ] Make partitions\n  [ ] Finish"), "the stages, before the first runs")
        self.assertFalse(P.is_mono("[!] One line of prose"))

    def test_matches(self):
        self.assertTrue(P.matches(" f3 A9c1", "F3A9C1"))
        self.assertFalse(P.matches("f3a9c", "F3A9C1"))
        self.assertFalse(P.matches("", ""))


class Fake(unittest.TestCase):
    def test_fake_is_executable(self):
        self.assertTrue(os.access(HERE / "fake_rescue.py", os.X_OK))


class Binding(unittest.TestCase):
    """Qt comes only through bko_rescue_gui/qtcompat.py, so every module
    and test runs under PySide6 or PyQt6 alike."""

    def test_only_qtcompat_imports_a_binding(self):
        top = HERE.parent
        bad = []
        for path in sorted(top.rglob("*.py")):
            if path == top / "bko_rescue_gui" / "qtcompat.py":
                continue
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"), str(path))):
                if isinstance(node, ast.Import):
                    names = [a.name for a in node.names]
                elif isinstance(node, ast.ImportFrom) and node.level == 0:
                    names = [node.module or ""]
                else:
                    continue
                for n in names:
                    if n.split(".")[0] in ("PySide6", "PyQt6", "shiboken6", "sip", "qtpy"):
                        bad.append("%s:%d: %s" % (path.relative_to(top), node.lineno, n))
        self.assertEqual(bad, [])
        self.assertGreater(len(list(top.rglob("*.py"))), 5)


if __name__ == "__main__":
    unittest.main()
