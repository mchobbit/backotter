"""Signatures (ottergrind2.md §5.2): normalization, own frames, every kind, the fork suffix, and
sig-golden.tsv (the vectors og2-targets' sig.rs is checked against too)."""

import json
import os
import unittest

import og2test  # noqa: F401
from og2lib import Og2Error, sig as S

RUST_BT = """thread 'main' panicked at src/parttable.rs:210:9:
range end index 135 out of range for slice of length 128
stack backtrace:
   0: rust_begin_unwind
             at /rustc/abc/library/std/src/panicking.rs:665:5
   1: core::panicking::panic_fmt
             at /rustc/abc/library/core/src/panicking.rs:74:14
   2: core::slice::index::slice_end_index_len_fail
   3: bko_holt::parttable::read_gpt::h0123456789abcdef
             at ./src/parttable.rs:210:9
   4: bko_holt::parttable::read_table
             at ./src/parttable.rs:88:20
   5: <bko_holt::probe::Prober<T> as core::ops::FnOnce>::call_once
             at ./src/probe/mod.rs:40:1
   6: bko_holt::probe::probe_all::{{closure}}
             at ./src/probe/mod.rs:51:3
   7: og2_targets::holt::parttable
"""

ASAN = """==123==ERROR: AddressSanitizer: heap-buffer-overflow on address 0x602000000011 at pc 0x55d5
READ of size 1 at 0x602000000011 thread T0
    #0 0x55d5 in bko_holt::lzma::decode::h1111111111111111 /w/holt/src/lzma.rs:120:13
    #1 0x55d6 in bko_holt::lzma::decode_all /w/holt/src/lzma.rs:300:5
    #2 0x55d7 in og2_targets::holt::lzma /w/targets/src/holt.rs:10:1
"""


class Normalize(unittest.TestCase):
    def test_message(self):
        self.assertEqual(S.norm_message("index 5 out of range, len 3 at 0x7ffd1234"),
                         "index N out of range, len N at N")
        self.assertEqual(S.norm_message("u32 overflow"), "u32 overflow")

    def test_path(self):
        self.assertEqual(S.norm_path("parts[3].fs.label"), "parts[N].fs.label")
        self.assertEqual(S.norm_path("disks.0.parts.12"), "disks.N.parts.N")
        self.assertEqual(S.norm_path(""), "-")

    def test_rust_frames(self):
        self.assertEqual(S.own_frames(RUST_BT),
                         ["holt/src/parttable.rs::read_gpt", "holt/src/parttable.rs::read_table",
                          "holt/src/probe/mod.rs::call_once"])

    def test_asan_frames_and_class(self):
        c = S.parse_crash(ASAN)
        self.assertEqual(c["class"], "asan-heap-buffer-overflow")
        self.assertEqual(c["frames"], ["holt/src/lzma.rs::decode", "holt/src/lzma.rs::decode_all"])

    def test_panic_parse(self):
        c = S.parse_crash(RUST_BT)
        self.assertEqual(c["class"], "panic")
        self.assertEqual(c["message"], "range end index N out of range for slice of length N")
        old = S.parse_crash("thread 'x' panicked at 'attempt to add with overflow', src/a.rs:1:1")
        self.assertEqual((old["class"], old["message"]), ("panic", "attempt to add with overflow"))

    def test_other_classes(self):
        self.assertEqual(S.parse_crash("thread 'main' has overflowed its stack")["class"], "stack-overflow")
        self.assertEqual(S.parse_crash("==1== ERROR: libFuzzer: out-of-memory (malloc(3))")["class"], "oom")
        self.assertEqual(S.parse_crash("==1== ERROR: libFuzzer: timeout after 25 seconds")["class"], "timeout")


class Make(unittest.TestCase):
    def test_line_numbers_and_numbers_do_not_matter(self):
        a = S.raw_sig({"kind": "crash", "report": RUST_BT})
        b = S.raw_sig({"kind": "crash", "report": RUST_BT.replace("210:9", "214:9").replace("135", "999")})
        self.assertEqual(a, b)
        self.assertRegex(a, r"^[0-9a-f]{16}$")

    def test_source_does_not_matter_frames_do(self):
        f = S.parse_crash(RUST_BT)
        self.assertEqual(S.make("crash", dict(f, source="S1")), S.make("crash", dict(f, source="S5")))
        g = dict(f, frames=f["frames"][:2] + ["src/x.rs::other"])
        self.assertNotEqual(S.make("crash", f), S.make("crash", g))

    def test_fork_adds_tool_and_version(self):
        f = {"fault": "kill", "program": "rustic-bko", "operation": "backup", "outcome": "repo-broken",
             "error": "exit 1", "entry_kind": None, "fsmeta_kind": None}
        plain = S.make("fault", f)
        fk = S.make("fault", f, {"tool": "rustic-bko", "version": "0.10+backotter.3"})
        fk2 = S.make("fault", f, {"tool": "rustic-bko", "version": "0.10+backotter.4"})
        self.assertEqual(len({plain, fk, fk2}), 3)

    def test_kinds(self):
        self.assertEqual(S.make("layout", {"tier": 0, "check": "readback", "ops": ["b", "a"]}),
                         S.make("layout", {"tier": 0, "check": "readback", "ops": ["a", "b"]}))
        self.assertEqual(S.make("oracle", {"oracle": "P1", "path": "a[1]", "class": "max", "module": "json"}),
                         S.make("oracle", {"oracle": "P1", "path": "a[7]", "class": "max", "module": "json"}))
        S.make("guest", {"os": "freebsd15", "fs": "ufs", "direction": "restic>restic", "attr": "user.*"})
        S.make("weak-test", {"file": "src/luksfetch.rs", "function": "check_bytes", "operator": "replace -> None"})
        u = S.raw_sig({"kind": "ub", "tool": "miri", "report": "error: Undefined Behavior: out-of-bounds\n"})
        self.assertRegex(u, r"^[0-9a-f]{16}$")
        with self.assertRaises(Og2Error):
            S.make("nope", {})
        with self.assertRaises(Og2Error):
            S.make("fault", {"outcome": "weird"})
        with self.assertRaises(Og2Error):
            S.raw_sig({"kind": "oracle"})


GOLDEN = os.path.join(og2test.OG2_DIR, "sig-golden.tsv")


def unesc(s):
    out, i = [], 0
    while i < len(s):
        c = s[i]
        if c == "\\" and i + 1 < len(s):
            n = s[i + 1]
            if n == "u":
                out.append(chr(int(s[i + 2:i + 6], 16)))
                i += 6
                continue
            out.append({"n": "\n", "t": "\t", "\\": "\\"}[n])
            i += 2
            continue
        out.append(c)
        i += 1
    return "".join(out)


def golden_rows():
    with open(GOLDEN, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            line = line.rstrip("\n")
            if line and not line.startswith("#"):
                yield n, line.split("\t")


class Golden(unittest.TestCase):
    """sig-golden.tsv: the one SIG definition; targets/tests/sig_golden.rs checks the same rows."""

    def test_vectors(self):
        seen = {}
        for n, r in golden_rows():
            t = r[0]
            seen[t] = seen.get(t, 0) + 1
            with self.subTest(line=n, kind=t):
                if t == "norm":
                    self.assertEqual(S.norm_message(unesc(r[1])), unesc(r[2]))
                elif t == "path":
                    self.assertEqual(S.norm_path(unesc(r[1])), unesc(r[2]))
                elif t == "frame":
                    fr = S.frame_of(unesc(r[1]), None if r[2] == "-" else unesc(r[2]))
                    self.assertEqual(fr or "-", r[3])
                elif t == "crash":
                    frames = [] if r[3] == "-" else r[3].split(" | ")
                    self.assertEqual(S.make("crash", {"class": r[1], "message": unesc(r[2]), "frames": frames}), r[4])
                elif t == "oracle":
                    f = {"oracle": r[1], "path": unesc(r[2]), "class": r[3], "module": r[4]}
                    self.assertEqual(S.make("oracle", f), r[5])
                elif t == "log":
                    p = S.parse(unesc(r[1]))
                    if r[3] == "-":
                        self.assertIsNone(p)
                    else:
                        self.assertEqual(S.canonical(*p), unesc(r[2]))
                        self.assertEqual(S.make(*p), r[3])
                        self.assertEqual(S.raw_sig({"kind": "crash", "report": unesc(r[1])}), r[3])
                elif t == "kind":
                    d = json.loads(r[2])
                    self.assertEqual(S.make(r[1], d["fields"], d.get("fork")), r[3])
                elif t == "ck":
                    d = json.loads(r[2])
                    ck = S.cause_key(r[1], d["fields"], d.get("fork"))
                    self.assertEqual(ck or "-", r[3])
                    self.assertEqual(S.ck_file(r[1], d["fields"], ck, d.get("crate")) or "-", r[4])
                else:
                    self.fail(f"unknown row type {t}")
        for t in ("norm", "path", "frame", "crash", "oracle", "log", "kind", "ck"):
            self.assertGreater(seen.get(t, 0), 0, t)

    def test_canonical_text(self):
        self.assertEqual(S.canonical("oracle", {"oracle": "secret", "path": "p", "class": "at-end",
                                                "module": "redact"}), "oracle\nsecret\np\nat-end\nredact")
        self.assertEqual(S.canonical("crash", {"class": "panic", "message": "len 3", "frames": ["a", "b", "c", "d"]}),
                         "crash\npanic\nlen N\na\nb\nc")
        self.assertEqual(S.canonical("layout", {"tier": 0, "check": "c", "ops": ["b", "a"]}, {"tool": "t", "version": "1"}),
                         "layout\n0\nc\na\nb\nfork\nt\n1")

    def test_s1_and_s5_share_a_sig(self):
        logs = [unesc(r[1]) for _, r in golden_rows() if r[0] == "log"]
        self.assertEqual(S.raw_sig({"kind": "crash", "report": logs[0]}), S.raw_sig({"kind": "crash", "report": logs[1]}))

    def test_og2_replay_json_and_its_sig(self):
        line = {"kind": "oracle", "sig": "7b491265c020fd67", "oracle": "secret", "path": "scrub_passwords",
                "class": "at-end", "module": "redact", "detail": "x", "known": False}
        raw, fields, s = S.of(line)
        self.assertEqual((s, fields["class"]), ("7b491265c020fd67", "at-end"))
        with self.assertRaises(Og2Error):
            S.of(dict(line, sig="0000000000000000"))
        raw, _, s = S.of({"kind": "crash", "report": "OG2-FINDING oracle=secret path=scrub_passwords class=at-end "
                                                     "module=redact: found\n"})
        self.assertEqual((raw["kind"], s), ("oracle", "7b491265c020fd67"))
        self.assertEqual(S.of({"kind": "crash", "report": "exit 3"})[1]["class"], "abort")


if __name__ == "__main__":
    unittest.main()
