"""Signatures (ottergrind2.md §5.2): normalization, own frames, every kind, the fork suffix."""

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

    def test_rust_frames(self):
        self.assertEqual(S.own_frames(RUST_BT),
                         ["src/parttable.rs::read_gpt", "src/parttable.rs::read_table", "src/probe/mod.rs::call_once"])

    def test_asan_frames_and_class(self):
        c = S.parse_crash(ASAN)
        self.assertEqual(c["class"], "asan-heap-buffer-overflow")
        self.assertEqual(c["frames"], ["src/lzma.rs::decode", "src/lzma.rs::decode_all"])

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
        self.assertEqual(S.make("oracle", {"oracle": "P1", "path": "a[1]", "value_class": "max", "module": "json"}),
                         S.make("oracle", {"oracle": "P1", "path": "a[7]", "value_class": "max", "module": "json"}))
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


if __name__ == "__main__":
    unittest.main()
