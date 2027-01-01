"""K4's unit tests: boot-test.py's manifest, img.py (parsing, the panel, the flow against fake
hosts), tool_img.py (the pin), stick/img-one.sh's commit file, boot.sh.

No host, no VM.  Run from the worktree: python3 -m unittest discover testvm/test2/tests.
"""

import contextlib
import errno
import fcntl
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
WT = os.path.dirname(os.path.dirname(T2))
sys.path.insert(0, T2)
sys.path.insert(0, HERE)

from t2lib import hostjob, img, run as runmod, tool_img  # noqa: E402
import test_img_inputs as TI  # noqa: E402  (stub_zoo: boot-modes.sh's zoo; BUILD_STUB, stub_pair: img-one.sh's)

FX = os.path.join(HERE, "fixtures", "img")
_SAVED, _TMP = {}, None


def setUpModule():
    global _TMP
    _TMP = tempfile.mkdtemp(prefix="t2-k4-roots-")
    env = {"T2_MAC_ROOT": os.path.join(_TMP, "mac"), "T2_HOST_ROOT": os.path.join(_TMP, "host"),
           "T2_COPY_ROOT": os.path.join(_TMP, "copy"), "T2_SSH": "false"}
    for k, v in env.items():
        _SAVED[k] = os.environ.get(k)
        os.environ[k] = v
    for k in ("T2_LEDGER", "T2_WORK", "T2_IMAGES", "BKO_WORK", "BKO_IMG_DIR"):
        _SAVED[k] = os.environ.pop(k, None)


def tearDownModule():
    for k, v in _SAVED.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    shutil.rmtree(_TMP, True)


def rd(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def wr(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    if mode:
        os.chmod(path, mode)


def jdump(path, obj):
    wr(path, json.dumps(obj))


def sha_text(text):
    return hashlib.sha256(text.encode()).hexdigest()


def load_boot_test():
    spec = importlib.util.spec_from_file_location("boot_test", os.path.join(WT, "stick", "boot-test.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class BootTest(unittest.TestCase):
    def test_manifest_fields_from_a_console_log(self):
        bt = load_boot_test()
        log = b"junk\r\nBKO-MF kernel 7.0.0\r\nBKO-MF tool:lvm abc\r\nBKO-MF empty \r\nBKO-CHECK x ok y\r\n"
        self.assertEqual(bt.manifest_fields(log), {"kernel": "7.0.0", "tool:lvm": "abc", "empty": ""})

    def test_manifest_fields_as_real_serial_logs_have_them(self):
        # The 11-07 logs' BKO-CHECK lines, scrubbed (the prompts' user@ too), with the marker changed: the prompt and,
        # on Linux, OSC 3008 sequences are on the marker's line.
        bt = load_boot_test()
        osc = (b"\x1b]3008;end=UUID;exit=success\x1b\\\x1b]3008;start=UUID;type=shell;machineid=MID;user=root;cwd=/\x1b\\"
               b"backotter:/# \x1b]3008;start=UUID;type=command;cwd=/\x1b\\")
        log = (b">           echo \"BKO-MF $n $(echo \"$out\" | tr '\\n' ' ' | cut -c1-200)\"; }\r\n"
               + osc + b"BKO-MF kernel 7.0.0-43-generic \r\n"
               + b"backotter:/ # > > > > backotter:/ # BKO-MF tool:gpart abc \r\n"
               + b"backotter:~$ > > > backotter:~$ BKO-MF zfs zfs-2.4.1 \r\n"
               + b"BKO-MF bin:bko-holt cafe \r\n")
        self.assertEqual(bt.manifest_fields(log), {"kernel": "7.0.0-43-generic", "tool:gpart": "abc", "zfs": "zfs-2.4.1",
                                                   "bin:bko-holt": "cafe"})

    def test_each_platform_has_manifest_lines_under_the_typing_limit(self):
        bt = load_boot_test()
        for p in bt.PLATFORMS:
            lines = bt.manifest_script(p).splitlines()
            self.assertTrue(lines, p)
            self.assertFalse(lines[0].startswith("#"), p)
            self.assertTrue(all(len(x) < 300 for x in lines), p)
            keys = [x.split()[1] for x in lines if x.startswith("mf ")]
            self.assertEqual(len(keys), len(set(keys)), p)
            for need in ("kernel", "image_id", "bin:rustic-bko", "bin:bko-holt"):
                self.assertIn(need, keys, p)
            self.assertTrue(any(k.startswith("tool:") for k in keys), p)
            if p != "haiku":
                self.assertIn("bin:restic-bko", keys, p)
            self.assertTrue(all(x.startswith("mf ") or p == "illumos" for x in lines), p)

    def test_the_other_sticks_copy_must_fit_in_what_tmpdir_has_left(self):
        bt = load_boot_test()
        top = tempfile.mkdtemp(prefix="t2-2stick-room-")
        self.addCleanup(shutil.rmtree, top, True)
        img = os.path.join(top, "src.img")      # (outside: TMPDIR's tree is what's counted)
        with open(img, "wb") as f:
            f.write(b"x" * (1 << 20))
        tdir = os.path.join(top, "tmpdir")
        tmp = os.path.join(tdir, "tmpabc")
        os.makedirs(tmp)
        with open(os.path.join(tdir, "boot-modes.1.x.img"), "wb") as f:   # the main copy, 1 MiB
            f.write(b"y" * (1 << 20))
        used = bt.tmp_used(tdir)
        self.assertGreaterEqual(used, 1 << 20)
        bt.room_for(img, tmp, None)
        bt.room_for(img, tmp, (used + (1 << 20)) / 1073741824)
        with self.assertRaises(bt.NoRoom) as e:
            bt.room_for(img, tmp, (used + (1 << 20) - 4096) / 1073741824)
        self.assertIn(f"{tdir} holds {used} of its", str(e.exception))
        # No copy is made, for either copy, when it doesn't fit.
        with self.assertRaises(bt.NoRoom):
            bt.other_copy(img, tmp, True, gib=0.001)
        with self.assertRaises(bt.NoRoom):
            bt.without_esp_menu(img, tmp, gib=0.001)
        self.assertEqual(os.listdir(tmp), [])

    def test_no_room_fails_the_mode_before_qemu(self):
        bt = load_boot_test()
        d = tempfile.mkdtemp(prefix="t2-2stick-run-")
        self.addCleanup(shutil.rmtree, d, True)
        img = os.path.join(d, "x.img")
        wr(img, "image\n")
        started = []
        bt.image_id = lambda i, t: "id"
        bt.subprocess = type("S", (), {"Popen": lambda *a, **k: started.append(a), "PIPE": -1, "run": subprocess.run})
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            ok = bt.run(img, "linux", "uefi", "usb", os.path.join(d, "log"), 5, "u", other=img, tmp_gib=1e-9)
        self.assertFalse(ok)
        self.assertEqual(started, [])
        self.assertRegex(out.getvalue(), r"^uefi: no room for the other stick's copy: .* \(see .*/log\)\n$")

    def test_tmp_gib_goes_with_other_stick(self):
        r = subprocess.run([sys.executable, os.path.join(WT, "stick", "boot-test.py"), "x.img", "uefi", "--tmp-gib", "1"],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertIn("--tmp-gib goes with --other-stick", r.stderr)

    def test_a_command_gets_no_terminal_stdin(self):
        self.assertIn("</dev/null", load_boot_test().MANIFEST_FUNCTION)

    def test_mf_runs_in_a_shell(self):
        bt = load_boot_test()
        script = bt.MANIFEST_FUNCTION + "mf a 'echo hello; echo there'\nmf b 'true'\nmf c 'cat'\n"
        r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual(r.stdout.splitlines(), ["BKO-MF a hello there ", "BKO-MF b - ", "BKO-MF c - "])


class Parse(unittest.TestCase):
    def test_a_passing_mode(self):
        got = img.parse_boot_out(rd(os.path.join(FX, "boot-linux-bios.out")))
        self.assertTrue(got["reached"])
        self.assertEqual(len(got["checks"]), 35)
        self.assertTrue(all(ok for _, ok, _ in got["checks"]))
        self.assertIn(("kernel", True, "7.0.0-43-generic"), got["checks"])

    def test_the_illumos_smf_fail(self):
        files = {"boot-bios.out": rd(os.path.join(FX, "boot-illumos-bios.out")), "boot-bios.rc": "1\n"}
        needs, fails = img.boot_needs(("bios",), files)
        self.assertEqual(needs["boot:bios:smf"], "FAIL")
        self.assertEqual(needs["boot:bios:kernel"], "PASS")
        self.assertEqual([f for f in fails if ":smf" in f],
                         ["boot:bios:smf: in trouble: svc:/application/backotter/console-release:default"])
        self.assertEqual(sum(1 for v in needs.values() if v == "FAIL"), 1)

    def test_a_boot_that_failed_before_its_checks(self):
        for name, mode in (("boot-failed.out", "bios"), ("boot-timeout.out", "uefi")):
            files = {f"boot-{mode}.out": rd(os.path.join(FX, name)), f"boot-{mode}.rc": "1\n"}
            needs, fails = img.boot_needs((mode,), files)
            self.assertEqual(needs, {f"boot:{mode}": "FAIL"})
            self.assertTrue(fails[0].startswith(f"boot:{mode}: "), fails)

    def test_missing_output(self):
        self.assertEqual(img.boot_needs(("bios",), {})[0], {"boot:bios": "FAIL"})

    def test_passing_checks_with_a_failing_exit_arent_a_pass(self):
        files = {"boot-bios.out": "bios (usb): reached login in 3 s\n  ok   a  b\n", "boot-bios.rc": "1\n"}
        needs, _ = img.boot_needs(("bios",), files)
        self.assertEqual(needs, {"boot:bios:a": "PASS", "boot:bios": "FAIL"})

    def test_a_first_boot_that_failed_says_why(self):
        # bios-boot-env on an image from before the A100 fix (boot-menu.md, "Headless boxes"): the
        # first boot's countdown stopped at the serial noise, the second boot's checks passed.
        out = ("  note: boot-env-serial-noise FAIL: sent '\\x00 ' to the serial line at 5 s of GRUB's countdown, "
               "which stopped: no tick and no kernel in 15 s (keys read from the serial line)\n"
               "bios: GRUB's countdown stopped at 5 s after the serial noise (see /o/boot-bios-boot-env.log)\n"
               "bios: boot.env naming bko-restore-ram, a second boot (serial log /o/boot-bios-boot-env.ignored.log)\n"
               "bios (usb): reached login in 22 s\n"
               "  ok   boot-env-ignored     console=tty0 console=ttyS0,115200n8\n"
               "  ok   boot-env-ignored-countdown GRUB counted down from 3 s, as 3\n")
        needs, fails = img.boot_needs(("bios-boot-env",), {"boot-bios-boot-env.out": out, "boot-bios-boot-env.rc": "1\n"})
        self.assertEqual(needs, {"boot:bios-boot-env:boot-env-ignored": "PASS",
                                 "boot:bios-boot-env:boot-env-ignored-countdown": "PASS", "boot:bios-boot-env": "FAIL"})
        self.assertEqual(fails, ["boot:bios-boot-env: exit 1 though its checks passed: "
                                 "GRUB's countdown stopped at 5 s after the serial noise"])

    NOTED = ("bios (usb): reached login in 41 s\n  ok   tools  all present\n"
             "  note: stall woken: the console was quiet 15 s waiting for b'BKO-CHECK x .*\\n': nudged 1 time(s) with '\\x14', and it answered within 2 s\n"
             "  note: slow, no stall: the console was quiet 15 s waiting for b'BKO-CHECK y .*\\n': nudged 1 time(s) with '\\x14'; nothing held back came at once\n"
             "  note: the console was quiet 15 s waiting for b'BKO-CHECK z .*\\n': nudged 1 time(s) with '\\x14', then it answered\n")

    def test_the_nudge_notes_are_read(self):
        got = img.parse_boot_out(self.NOTED)
        self.assertEqual(len(got["notes"]), 3)
        self.assertEqual([img.note_kind(n) for n in got["notes"]], ["woken", "slow", "woken"])
        self.assertEqual([c[0] for c in got["checks"]], ["tools"])

    def test_a_silent_console_is_counted_from_boot_tests_own_words(self):
        # run()'s real output: the failure line alone names it, and there is no note: line of it.
        bt = load_boot_test()
        bt.QUIET_S = 0.3
        bt.qemu_command = lambda *a, **k: [sys.executable, "-c", "import os\nos.write(1, b'Choose [1-4]: ')\nwhile os.read(0, 4096): pass\n"]
        real = bt.Console.expect
        bt.Console.expect = lambda s, *p, timeout, nudge=None: real(s, *p, timeout=min(timeout, 2), nudge=nudge)
        out = io.StringIO()
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(out):
            self.assertFalse(bt.run("x.img", "netbsd", "uefi", "usb", os.path.join(d, "log"), 5, "u"))
        c = img.console_counts(("uefi",), {"boot-uefi.out": out.getvalue()})
        self.assertEqual((c["boots"], c["silent"], c["woken"]), (1, 1, 0), out.getvalue())

    def test_the_notes_are_counted_per_boot(self):
        files = {"boot-bios.out": self.NOTED, "boot-bios.rc": "0\n",
                 "boot-uefi.out": "uefi (usb): reached login in 3 s\n  ok   tools  all\n", "boot-uefi.rc": "0\n"}
        c = img.console_counts(("bios", "uefi", "cdrom"), files)
        self.assertEqual(c, {"boots": 2, "woken": 2, "slow": 1, "silent": 0, "modes": {"bios": ["woken", "slow", "woken"]}})
        self.assertEqual(img.console_text(c), "console: 2 stall(s) woken, 1 slow, no stall in 2 boot(s) (boot:bios)")
        self.assertEqual(img.console_text(img.console_counts(("uefi",), files)), "")

    def test_the_stall_rate_warning(self):
        w = img.console_warning
        self.assertIsNone(w("netbsd", {"boots": 2, "woken": 1}, {}))                    # one is no trend
        self.assertIsNone(w("netbsd", {"boots": 2, "woken": 1}, {"boots": 120, "woken": 1}))
        self.assertIn("3 console stall(s) woken in 102 boot(s), past 1 in 50 (this round 1 in 2)",
                      w("netbsd", {"boots": 2, "woken": 1}, {"boots": 100, "woken": 2}))
        self.assertIn("2 console stall(s) woken in 2 boot(s)", w("netbsd", {"boots": 2, "woken": 2}, {}))
        self.assertIn("1 console(s) stayed silent", w("netbsd", {"boots": 2, "silent": 1}, {"boots": 500}))
        self.assertIsNone(w("linux", {"boots": 2}, {}))


class ManifestBins(unittest.TestCase):
    M = {"bin:rustic-bko": "a", "bin:bko-holt": "b", "kernel": "k"}

    def test_match(self):
        self.assertEqual(img.check_manifest_bins(self.M, {"rustic-bko": "a", "bko-holt": "b"}), ("PASS", []))

    def test_wrong_sum(self):
        n, f = img.check_manifest_bins(self.M, {"rustic-bko": "x", "bko-holt": "b"})
        self.assertEqual(n, "FAIL")
        self.assertIn("rustic-bko", f[0])

    def test_a_binary_in_the_image_and_not_recorded(self):
        n, f = img.check_manifest_bins(dict(self.M, **{"bin:restic-bko": "c"}), {"rustic-bko": "a", "bko-holt": "b"})
        self.assertEqual(n, "FAIL")
        self.assertIn("restic-bko", f[0])

    def test_no_manifest(self):
        self.assertEqual(img.check_manifest_bins(None, {"a": "b"})[0], "FAIL")


def mf(**kw):
    m = {"kernel": "k1", "zfs": "z1", "image_id": "i1", "tool:lvm": "t1", "pkg:lvm2": "v1", "bin:bko-holt": "b1"}
    m.update(kw)
    return m


def passrow(manifest, t="2026-11-09T00:00:00Z", result="pass", verdict="PASS", valid=True, cell="img:linux"):
    return {"cell": cell, "kind": "run", "committed": True, "verdict": verdict, "valid": valid, "t": t,
            "extra": {"manifest": manifest, "panel": {"result": result}}}


class PanelDecision(unittest.TestCase):
    CFG = {"guests": ["debian12", "ubuntu24"]}

    def test_no_earlier_panel(self):
        d = img.panel_decision("linux", mf(), [], self.CFG)
        self.assertEqual((d["needed"], d["result"], d["why"]), (True, "owed", "no earlier panel"))
        self.assertEqual(d["cells"], ["holt:debian12+img", "holt:ubuntu24+img"])

    def test_unchanged(self):
        d = img.panel_decision("linux", mf(image_id="i2", **{"bin:bko-holt": "b2"}), [passrow(mf())], self.CFG)
        self.assertEqual((d["needed"], d["result"], d["why"]), (False, "none", "storage pieces unchanged"))

    def test_each_storage_field_moves_it(self):
        for kw, word in (({"kernel": "k2"}, "kernel"), ({"zfs": "z2"}, "zfs"), ({"tool:lvm": "t2"}, "storage tools"),
                         ({"pkg:lvm2": "v2"}, "storage tools")):
            d = img.panel_decision("linux", mf(**kw), [passrow(mf())], self.CFG)
            self.assertEqual((d["result"], d["why"]), ("owed", f"{word} changed"))

    def test_a_tool_removed_counts(self):
        m = mf()
        del m["tool:lvm"]
        self.assertEqual(img.panel_decision("linux", m, [passrow(mf())], self.CFG)["result"], "owed")

    def test_only_a_row_whose_panel_passed_is_the_reference(self):
        rows = [passrow(mf(kernel="old"), "2026-11-01T00:00:00Z"), passrow(mf(), "2026-11-09T00:00:00Z", result="owed"),
                passrow(mf(), "2026-11-09T01:00:00Z", result="none"),
                passrow(mf(), "2026-11-09T03:00:00Z", valid=False), passrow(mf(), "2026-11-09T04:00:00Z", cell="img:netbsd")]
        self.assertEqual(img.panel_decision("linux", mf(), rows, self.CFG)["why"], "kernel changed")

    def test_a_panel_that_failed_makes_the_next_one_owed(self):
        """Not that of an older image, which passed: a third image with those storage pieces has what broke since."""
        rows = [passrow(mf(), "2026-11-01T00:00:00Z"), dict(passrow(mf(), "2026-11-09T02:00:00Z", result="fail", verdict="FAIL"), id="x")]
        self.assertEqual(img.panel_decision("linux", mf(), rows[:1], self.CFG)["result"], "none")
        d = img.panel_decision("linux", mf(), rows, self.CFG)
        self.assertEqual((d["result"], d["why"]), ("owed", "the last panel failed: x"))
        rows.append(passrow(mf(), "2026-11-10T00:00:00Z"))
        self.assertEqual(img.panel_decision("linux", mf(), rows, self.CFG)["result"], "none")

    def test_a_row_from_a_dirty_copy_is_no_reference(self):
        d = img.panel_decision("linux", mf(), [dict(passrow(mf()), committed=False)], self.CFG)
        self.assertEqual((d["needed"], d["why"]), (True, "no earlier panel"))
        d = img.panel_decision("linux", mf(), [dict(passrow(mf()), kind="class")], self.CFG)
        self.assertEqual((d["needed"], d["why"]), (True, "no earlier panel"))

    def test_the_manifest_fixture(self):
        m = json.loads(rd(os.path.join(FX, "manifest-linux.json")))
        self.assertEqual(sorted(img.storage_fields(m)),
                         ["kernel", "pkg:mdadm", "pkg:zfsutils-linux", "tool:mdadm", "tool:zpool", "zfs"])
        self.assertFalse(img.panel_decision("linux", dict(m, image_id="another"), [passrow(m)], self.CFG)["needed"])
        d = img.panel_decision("linux", dict(m, **{"tool:mdadm": "9999"}), [passrow(m)], self.CFG)
        self.assertEqual((d["needed"], d["why"]), (True, "storage tools changed"))

    def test_the_newest_reference_wins(self):
        rows = [passrow(mf(), "2026-11-01T00:00:00Z"), passrow(mf(kernel="k9"), "2026-11-08T00:00:00Z")]
        self.assertEqual(img.panel_decision("linux", mf(kernel="k9"), rows, self.CFG)["needed"], False)

    def test_release_and_all_force_it(self):
        rows = [passrow(mf())]
        self.assertEqual(img.panel_decision("linux", mf(), rows, self.CFG, release=True)["why"], "release")
        self.assertEqual(img.panel_decision("linux", mf(), rows, self.CFG, all_form=True)["why"], "ImgTest2All")

    def test_blocked(self):
        cfg = dict(self.CFG, blocked="no bsd client")
        d = img.panel_decision("openbsd", mf(), [], cfg)
        self.assertEqual((d["needed"], d["result"], d["why"]), (True, "blocked", "blocked: no bsd client"))
        d = img.panel_decision("linux", mf(), [passrow(mf())], cfg)
        self.assertEqual(d["result"], "none")


class PanelCells(unittest.TestCase):
    class P:
        def __init__(self, keys):
            self.keys = keys

        def cell(self, c):
            return self

    def row(self, verdict, key="k", t="2026-11-09T00:00:00Z", valid=True):
        return {"cell": "holt:a+img", "verdict": verdict, "key": key, "t": t, "valid": valid}

    def test_results(self):
        p = self.P({"h": "k"})
        self.assertEqual(img.panel_cell_results(p, [self.row("PASS")], ["holt:a+img"]), {"holt:a+img": "PASS"})
        self.assertEqual(img.panel_cell_results(p, [self.row("FAIL")], ["holt:a+img"]), {"holt:a+img": "FAIL"})
        self.assertEqual(img.panel_cell_results(p, [self.row("HARNESS")], ["holt:a+img"]), {"holt:a+img": None})
        self.assertEqual(img.panel_cell_results(p, [], ["holt:a+img"]), {"holt:a+img": None})

    def test_another_key_or_an_invalid_row_says_nothing(self):
        p = self.P({"h": "k"})
        self.assertEqual(img.panel_cell_results(p, [self.row("PASS", key="old")], ["holt:a+img"]), {"holt:a+img": None})
        self.assertEqual(img.panel_cell_results(p, [self.row("PASS", valid=False)], ["holt:a+img"]), {"holt:a+img": None})

    def test_no_keys_is_not_any_key(self):
        old = self.row("PASS", key="old")
        self.assertEqual(img.panel_cell_results(self.P({}), [old], ["holt:a+img"]), {"holt:a+img": None})
        self.assertEqual(img.panel_cell_results(None, [old], ["holt:a+img"]), {"holt:a+img": None})

    def test_a_cell_the_plan_cant_run_says_nothing(self):
        p = self.P({"h": "k"})
        p.status = "not-runnable"
        self.assertEqual(img.panel_cell_results(p, [self.row("PASS")], ["holt:a+img"]), {"holt:a+img": None})

    def test_only_the_boot_rows_image_counts(self):
        p = self.P({"chopin": "k1", "cinqcent": "k2"})
        other = dict(self.row("PASS", key="k2"), meta={"img": {"sha256": "other"}})
        same = dict(self.row("PASS", key="k1"), meta={"img": {"sha256": "boot"}})
        by_input = dict(self.row("PASS", key="k2"), inputs={"rescuer": {"rescuer/img-linux": "sha256:boot"}})
        self.assertEqual(img.panel_cell_results(p, [other], ["holt:a+img"], {"holt:a+img": "boot"}), {"holt:a+img": None})
        self.assertEqual(img.panel_cell_results(p, [same], ["holt:a+img"], {"holt:a+img": "boot"}), {"holt:a+img": "PASS"})
        self.assertEqual(img.panel_cell_results(p, [by_input], ["holt:a+img"], {"holt:a+img": "boot"}), {"holt:a+img": "PASS"})
        self.assertEqual(img.panel_cell_results(p, [same], ["holt:a+img"], {"holt:a+img": None}), {"holt:a+img": None})

    def test_the_newest_row_decides(self):
        rows = [self.row("FAIL", t="2026-11-09T00:00:00Z"), self.row("PASS", t="2026-11-09T01:00:00Z")]
        self.assertEqual(img.panel_cell_results(self.P({"h": "k"}), rows, ["holt:a+img"]), {"holt:a+img": "PASS"})


# --- the pin -------------------------------------------------------------------------------------

class PathOnMount(unittest.TestCase):
    MI = ("52 31 259:5 / /bkoscratch rw,noatime shared:91 - xfs /dev/x rw\n"
          "56 31 259:5 /work /home/m/backotter-work rw,noatime shared:91 - xfs /dev/x rw\n"
          "59 56 259:5 /vms /home/m/backotter-work/vms rw,noatime shared:91 - xfs /dev/x rw\n"
          "70 31 8:1 / / rw - ext4 /dev/y rw\n")

    def setUp(self):
        self.real = os.path.realpath
        os.path.realpath = lambda p: p
        self.addCleanup(lambda: setattr(os.path, "realpath", self.real))
        self.mounts = tool_img.parse_mountinfo(self.MI)

    def test_two_mounts_of_one_filesystem(self):
        self.assertEqual(tool_img.path_on_mount("/home/m/backotter-work/images/linux/test/x.img", "/bkoscratch/test2/img-pin/linux", self.mounts),
                         "/bkoscratch/work/images/linux/test/x.img")

    def test_the_same_mount(self):
        self.assertEqual(tool_img.path_on_mount("/bkoscratch/a/x.img", "/bkoscratch/t", self.mounts), "/bkoscratch/a/x.img")

    def test_another_filesystem(self):
        self.assertIsNone(tool_img.path_on_mount("/etc/x", "/bkoscratch/t", self.mounts))

    def test_a_path_the_target_mount_doesnt_show(self):
        self.assertIsNone(tool_img.path_on_mount("/bkoscratch/other/x.img", "/home/m/backotter-work/p", self.mounts))
        self.assertIsNone(tool_img.path_on_mount("/home/m/backotter-work/vms/g/x", "/home/m/backotter-work/images", self.mounts[:2]) and None)

    def test_the_longest_mount_point_holds_it(self):
        self.assertEqual(tool_img.mount_of("/home/m/backotter-work/vms/g/d.qcow2", self.mounts)["root"], "/vms")


class Pin(unittest.TestCase):
    IMG, RST, RUS, HOL = "test image bytes\n", "restic\n", "rustic\n", "holt\n"

    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="t2-k4-pin-")
        self.addCleanup(shutil.rmtree, self.t, True)
        self.images = os.path.join(self.t, "work", "images")
        self.work = os.path.join(self.t, "work")
        self.root = os.path.join(self.t, "state")
        self.make()

    def make(self, plat="netbsd"):
        d = os.path.join(self.images, plat)
        wr(os.path.join(d, "test", "bko.img"), self.IMG)
        wr(os.path.join(d, "done.exit"), "0\n")
        wr(os.path.join(d, "bko-bin.sha256"), f"{sha_text(self.RST)}  ./restic-bko\n{sha_text(self.RUS)}  ./rustic-bko\n{sha_text(self.HOL)}  ./bko-holt\n")
        wr(os.path.join(self.work, "bko-bin", plat, "restic-bko"), self.RST, 0o755)
        wr(os.path.join(self.work, "bko-bin", plat, "rustic-bko"), self.RUS, 0o755)
        wr(os.path.join(self.work, "holt-bin", plat, "bko-holt"), self.HOL, 0o755)

    def pin(self, plat="netbsd", **kw):
        kw.setdefault("copy", shutil.copy)   # (cp --reflink is Linux's)
        return tool_img.pin_one(plat, self.images, self.work, self.root, **kw)

    def pdir(self, plat="netbsd"):
        return os.path.join(self.root, "img-pin", plat)

    def test_a_hard_link_on_the_same_filesystem(self):
        src = os.path.join(self.images, "netbsd", "test", "bko.img")
        r = self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))
        self.assertEqual(r["how"], "link")
        self.assertEqual(os.stat(src).st_ino, os.stat(os.path.join(self.pdir(), "rescuer.img")).st_ino)
        self.assertEqual(rd(os.path.join(self.pdir(), "rescuer.img.sha256")).split()[0], sha_text(self.IMG))

    def test_exdev_falls_back_to_a_temp_reflink_and_rename(self):
        calls = []

        def link(a, b):
            calls.append(("link", a, b))
            raise OSError(errno.EXDEV, "cross-device")

        def copy(a, b):
            calls.append(("copy", a, b))
            shutil.copy(a, b)

        mounts = tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n")
        r = self.pin(mounts=mounts, link=link, copy=copy)
        self.assertEqual((r["ok"], r["how"]), (True, "reflink"))
        self.assertEqual([c[0] for c in calls], ["link", "copy"])
        self.assertIn("rescuer.img.tmp.", calls[1][2])
        self.assertEqual(rd(os.path.join(self.pdir(), "rescuer.img")), self.IMG)
        self.assertEqual([n for n in os.listdir(self.pdir()) if ".tmp." in n], [])

    def test_a_rename_keeps_a_running_tests_inode(self):
        mounts = tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n")
        self.pin(mounts=mounts)
        p = os.path.join(self.pdir(), "rescuer.img")
        with open(p, encoding="utf-8") as held:
            test = os.path.join(self.images, "netbsd", "test", "bko.img")
            os.unlink(test)
            wr(test, "a newer image\n")
            r = self.pin(mounts=mounts)
            self.assertEqual(r["how"], "link")
            self.assertEqual(held.read(), self.IMG)
        self.assertEqual(rd(p), "a newer image\n")

    def test_source_json_current_and_not(self):
        mounts = tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n")
        r = self.pin(mounts=mounts)
        sj = json.loads(rd(os.path.join(self.pdir(), "source.json")))
        test = os.path.join(self.images, "netbsd", "test", "bko.img")
        s = os.stat(test)
        self.assertEqual(sj, {"path": test, "size": s.st_size, "mtime_ns": s.st_mtime_ns, "inode": s.st_ino, "sha256": r["sha256"]})
        self.assertEqual(self.pin(mounts=mounts)["how"], "current")
        os.utime(test, ns=(s.st_atime_ns, s.st_mtime_ns + 1000))
        self.assertEqual(self.pin(mounts=mounts)["how"], "link")

    def test_refused_while_building(self):
        os.unlink(os.path.join(self.images, "netbsd", "done.exit"))
        r = self.pin()
        self.assertFalse(r["ok"])
        self.assertIn("no done.exit", r["why"])

    def test_refused_while_the_lock_is_held(self):
        lk = os.path.join(self.images, ".lock-netbsd")
        with open(lk, "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.pin()
        self.assertFalse(r["ok"])
        self.assertIn("is held", r["why"])

    def test_a_free_lock_is_nothing(self):
        wr(os.path.join(self.images, ".lock-netbsd"), "")
        self.assertTrue(self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))["ok"])

    def test_no_test_image(self):
        os.unlink(os.path.join(self.images, "netbsd", "test", "bko.img"))
        r = self.pin()
        self.assertEqual((r["ok"], r["why"]), (False, "no test image"))

    def test_the_binaries_land_checked(self):
        r = self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))
        self.assertEqual(r["stale"], [])
        for n, t in (("restic-bko", self.RST), ("rustic-bko", self.RUS), ("bko-holt", self.HOL)):
            self.assertEqual(rd(os.path.join(self.pdir(), n)), t)
        self.assertFalse(os.path.exists(os.path.join(self.pdir(), "bins-stale")))

    def test_stale_binaries(self):
        wr(os.path.join(self.work, "holt-bin", "netbsd", "bko-holt"), "another build\n", 0o755)
        r = self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))
        self.assertTrue(r["ok"])
        self.assertEqual(r["stale"], ["bko-holt"])
        note = rd(os.path.join(self.pdir(), "bins-stale"))
        self.assertEqual(note.count("\n"), 1)
        self.assertEqual(r["stale_why"], {"bko-holt": note.rstrip("\n")})
        # (Where it looked, what it found, what the image records, what to run.)
        src = os.path.join(self.work, "holt-bin", "netbsd", "bko-holt")
        self.assertTrue(note.startswith("bko-holt: %s is %s, " % (src, sha_text("another build\n")[:12])), note)
        self.assertIn(f"bko-bin.sha256 records {sha_text(self.HOL)[:12]}", note)
        self.assertIn("stick/img-xcopy.sh", note)
        self.assertIn("stick/img-refresh-holt.sh COMMIT CODE netbsd", note)
        self.assertFalse(os.path.exists(os.path.join(self.pdir(), "bko-holt")))
        # the set is back: the file goes
        wr(os.path.join(self.work, "holt-bin", "netbsd", "bko-holt"), self.HOL, 0o755)
        self.assertEqual(self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))["stale"], [])
        self.assertFalse(os.path.exists(os.path.join(self.pdir(), "bins-stale")))

    def test_a_stale_note_names_the_commit_and_a_missing_binary(self):
        wr(os.path.join(self.images, "netbsd", "bko-holt.commit"), "e" * 40 + "\n")
        os.unlink(os.path.join(self.work, "holt-bin", "netbsd", "bko-holt"))
        os.unlink(os.path.join(self.work, "bko-bin", "netbsd", "rustic-bko"))
        r = self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))
        self.assertEqual(r["stale"], ["bko-holt", "rustic-bko"])
        lines = rd(os.path.join(self.pdir(), "bins-stale")).splitlines()
        self.assertEqual([x.split(":")[0] for x in lines], ["bko-holt", "rustic-bko"])
        self.assertIn("no " + os.path.join(self.work, "holt-bin", "netbsd", "bko-holt"), lines[0])
        self.assertIn("(commit eeeeeee)", lines[0])
        self.assertIn(f"stick/img-refresh-holt.sh {'e' * 40} CODE netbsd", lines[0])
        self.assertIn("no " + os.path.join(self.work, "bko-bin", "netbsd", "rustic-bko"), lines[1])
        self.assertIn("stick/img-lanes.sh netbsd", lines[1])

    def test_no_bko_bin_sha256_is_its_own_note(self):
        os.unlink(os.path.join(self.images, "netbsd", "bko-bin.sha256"))
        r = self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))
        self.assertEqual(r["stale"], ["bko-bin.sha256"])
        self.assertIn("rebuild the image", rd(os.path.join(self.pdir(), "bins-stale")))

    def test_no_writes_under_images_or_the_binaries(self):
        before = self.tree()
        self.pin(mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"))
        self.assertEqual(self.tree(), before)

    def tree(self):
        out = {}
        for base in (self.images, os.path.join(self.work, "bko-bin"), os.path.join(self.work, "holt-bin")):
            for d, _, ns in os.walk(base):
                for n in ns:
                    p = os.path.join(d, n)
                    s = os.stat(p)
                    out[p] = (s.st_size, s.st_mtime_ns, rd(p))
        return out

    def fake_xorriso(self, release, test):
        def run(argv, **kw):
            tag = release if "/test/" not in argv[4] else test
            if tag is not None:
                wr(argv[7], tag)
            return subprocess.CompletedProcess(argv, 0)
        return run

    def linux(self, release, test, rel_img=True):
        self.make("linux")
        if rel_img:
            wr(os.path.join(self.images, "linux", "rel.img"), "release\n")
        return self.pin("linux", mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"), xorriso=self.fake_xorriso(release, test))

    def test_the_pair_check_of_this_very_test_image(self):
        """What img-one.sh's provenance says of the release image, when it is of the image pinned (docs/design/img-speed.md, C2)."""
        mounts = tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n")
        self.assertNotIn("pair", self.pin(mounts=mounts))       # (no provenance)
        pair = {"platform": "netbsd", "release_sha256": "9" * 64, "test_sha256": sha_text(self.IMG), "entries": 5,
                "differs": ["root:/boot.cfg"]}
        want = {k: pair[k] for k in ("release_sha256", "test_sha256", "differs")}
        for got, says in ((pair, want), (None, None), (dict(pair, test_sha256="8" * 64), None)):
            wr(os.path.join(self.images, "netbsd", "provenance.json"), json.dumps({"schema": 1, "pair": got}))
            r = self.pin(mounts=mounts)
            self.assertEqual((r["ok"], r["how"], r.get("pair")), (True, "current", says))
        wr(os.path.join(self.images, "netbsd", "provenance.json"), json.dumps({"schema": 1}))       # (from before the check)
        self.assertNotIn("pair", self.pin(mounts=mounts))

    def test_release_same(self):
        t = "aaa  ./casper/a.squashfs\nbbb  ./boot/grub/grub.cfg\n"
        r = self.linux(t, t.replace("bbb", "ccc"))
        self.assertTrue(r["release_same"]["same"], r["release_same"])
        sj = json.loads(rd(os.path.join(self.pdir("linux"), "source.json")))
        self.assertTrue(sj["release_same"]["same"])

    def test_release_different(self):
        r = self.linux("aaa  ./casper/a.squashfs\n", "bbb  ./casper/a.squashfs\n")
        self.assertIs(r["release_same"]["same"], False)
        self.assertIn("casper/a.squashfs", r["release_same"]["why"])

    def test_release_unreadable(self):
        self.assertIs(self.linux(None, "a  ./x.squashfs\n")["release_same"]["same"], None)
        d = os.path.join(self.images, "linux")
        os.unlink(os.path.join(d, "rel.img"))
        os.unlink(os.path.join(self.pdir("linux"), "source.json"))
        r = self.pin("linux", mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"), xorriso=self.fake_xorriso("x", "x"))
        self.assertEqual(r["release_same"], {"same": None, "why": "no release image"})

    def test_a_comparison_that_failed_is_made_again(self):
        t = "aaa  ./casper/a.squashfs\n"
        self.assertIs(self.linux(None, t)["release_same"]["same"], None)
        r = self.pin("linux", mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"), xorriso=self.fake_xorriso(t, t))
        self.assertEqual(r["how"], "current")
        self.assertIs(r["release_same"]["same"], True)

    def test_an_answer_is_kept(self):
        t = "aaa  ./casper/a.squashfs\n"
        self.linux(t, t)

        def boom(argv, **kw):
            raise AssertionError("compared again")
        r = self.pin("linux", mounts=tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n"), xorriso=boom)
        self.assertIs(r["release_same"]["same"], True)

    def test_a_relink_over_the_same_inode_leaves_no_temp_name(self):
        mounts = tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n")
        self.pin(mounts=mounts)
        os.unlink(os.path.join(self.pdir(), "source.json"))
        self.assertEqual(self.pin(mounts=mounts)["how"], "link")
        self.assertEqual([n for n in os.listdir(self.pdir()) if ".tmp." in n], [])

    def test_an_empty_sha_file_is_not_current(self):
        mounts = tool_img.parse_mountinfo("1 0 1:1 / / rw - x y z\n")
        self.pin(mounts=mounts)
        wr(os.path.join(self.pdir(), "rescuer.img.sha256"), "")
        r = self.pin(mounts=mounts)
        self.assertEqual((r["ok"], r["how"], r["sha256"]), (True, "link", sha_text(self.IMG)))

    def test_one_platforms_error_isnt_the_others(self):
        ctx = type("C", (), {"work": self.work, "host_root": self.root, "env": {"T2_IMAGES": self.images}})()
        self.make("haiku")
        real, realw = tool_img.pin_one, sys.stdout.write
        wrote = []

        def pin_one(p, *a, **k):
            if p == "netbsd":
                raise IndexError("boom")
            return {"ok": True}
        tool_img.pin_one, sys.stdout.write = pin_one, wrote.append
        try:
            self.assertEqual(tool_img.main(["pin", "netbsd", "haiku"], ctx), 0)
        finally:
            tool_img.pin_one, sys.stdout.write = real, realw
        got = json.loads("".join(wrote))
        self.assertIs(got["netbsd"]["ok"], False)
        self.assertIn("IndexError", got["netbsd"]["why"])
        self.assertIs(got["haiku"]["ok"], True)

    def test_other_platforms_have_no_release_same(self):
        self.assertNotIn("release_same", self.pin(mounts=[]))

    def test_main_prints_one_object(self):
        ctx = type("C", (), {"work": self.work, "host_root": self.root, "env": {"T2_IMAGES": self.images}})()
        wrote = []
        real, realc = sys.stdout.write, tool_img.copy_reflink
        sys.stdout.write = lambda s: wrote.append(s)
        tool_img.copy_reflink = shutil.copy
        try:
            rc = tool_img.main(["pin", "netbsd", "haiku"], ctx)
        finally:
            sys.stdout.write, tool_img.copy_reflink = real, realc
        self.assertEqual(rc, 0)
        got = json.loads("".join(wrote))
        self.assertTrue(got["netbsd"]["ok"])
        self.assertFalse(got["haiku"]["ok"])

    def test_main_refuses_bad_usage(self):
        ctx = type("C", (), {"work": self.work, "host_root": self.root, "env": {}})()
        err = sys.stderr
        sys.stderr = open(os.devnull, "w")
        try:
            self.assertEqual(tool_img.main(["pin", "plan9"], ctx), 2)
            self.assertEqual(tool_img.main(["unpin", "linux"], ctx), 2)
        finally:
            sys.stderr.close()
            sys.stderr = err


# --- the flow ----------------------------------------------------------------------------------

BINS = {"restic-bko": "a" * 64, "rustic-bko": "b" * 64, "bko-holt": "c" * 64}


class PC:
    family = "img"

    def __init__(self, cell, rule="img:new", status="due", keys_=None, refused=False):
        self.cell, self.rule, self.status, self.reasons = cell, rule, status, ["why"]
        self.keys = {"chopin": "1" * 64} if keys_ is None else keys_
        self.placed, self.host, self.refused = None, None, refused
        self.binaries = {"restic-bko": {"state": "real"}, "rustic-bko": {"state": "carried"}, "bko-holt": {"state": "real"}}


class Plan:
    def __init__(self, cells):
        self.cells, self.set, self.notes = cells, None, []

    def cell(self, c):
        return next((x for x in self.cells if x.cell == c), None)


class Stops:
    def __init__(self):
        self.fed, self.stop = [], False

    def feed(self, res):
        self.fed.append(res)
        return "ok"

    def feed_host(self, host, swap_out_bytes=None, ours_bytes=None):
        return "ok"

    def may_start(self, c=None):
        return not self.stop


class Word:
    family, word, text, form, release = "img", "ImgTest2", "ImgTest2", "bare", False


class RS:
    def __init__(self, mac, plan, word=None):
        self.run, self.word, self.family = "t2i-20261110T0312-4f2a", word or Word(), "img"
        self.mac_dir, self.mac_root, self.host_root, self.hosts = mac, mac, "/bkoscratch/t2test", ["chopin"]
        self.copy = {"chopin": {"id": "c", "path": "/copy/c", "commit": "x"}}
        self.stops, self.plan, self.flakes = Stops(), plan, []
        self.logged, self.made = [], []

    def log(self, t):
        self.logged.append(t)

    def record_made(self, h, p, pid=None):
        self.made.append((h, p, pid))

    def replan(self, facts=None, rows=None):
        return self.plan, [], []

    def write_cells(self, plan):
        return {}


class IO:
    """One host's job and row machinery.  MODES names each attempt's outcome per mode."""

    def __init__(self, results, manifest, pins=None):
        self.results = results           # attempt -> {mode: (rc, out text)}
        self.manifest = manifest
        self.pins = pins
        self.calls, self.rows, self.started = [], [], []
        self.pid = 100
        self.fin = {}

    def sh(self, host, cmd, timeout=60, input=None):
        self.calls.append(cmd)
        if " tool img pin " in cmd:
            names = cmd.split(" tool img pin ")[1].split(" </dev/null")[0].split()
            if self.pins is None:
                return 0, json.dumps({n: {"ok": True, "sha256": "d" * 64, "how": "link", "stale": [], "bins": BINS, "release_same": {"same": True, "why": "ok"}} for n in names}) + "\n", ""
            return 0, json.dumps(self.pins) + "\n", ""
        if "cat .exit" in cmd:
            a = self.attempt_of(cmd)
            return 0, str(self.exit_of(a)) + "\n1\n", ""
        return 0, "", ""

    def attempt_of(self, cmd):
        return 2 if "-r2/img/" in cmd else 1

    def exit_of(self, attempt):
        return 1 if any(rc for rc, _ in self.results.get(attempt, {}).values()) else 0

    def script(self, host, script, data, timeout=120):
        if data.get("append"):
            r = data["append"][0]
            self.rows.append(r)
            return {"ids": [[f"id{len(self.rows)}", True]]}
        return {"measure": {c: {"inputs": {}, "key": "1" * 64, "spec": None, "unknown": []} for c in data["measure"]}}

    def start(self, host, cmd, log, pidfile):
        self.pid += 1
        self.started.append(cmd)
        return self.pid

    def alive(self, host, pid, needle=None):
        return False

    def fetch(self, host, d, names):
        a = 2 if "-r2/img/" in d else 1
        out = {}
        for m, (rc, text) in self.results.get(a, {}).items():
            out[f"boot-{m}.out"] = text
            out[f"boot-{m}.rc"] = f"{rc}\n"
        if self.manifest is not None:
            out["manifest.json"] = json.dumps(self.manifest)
        for k in (".submitted", ".began", ".ended"):
            out[k] = "1000\n"
        out[".ended"] = "1100\n"
        return {k: v for k, v in out.items() if k in names}

    def sleep(self, s):
        pass


def passing(modes=("bios", "uefi")):
    return {m: (0, f"{m} (usb): reached login in 3 s\n  ok   tools  all present\n") for m in modes}


def failing(mode="bios"):
    return dict(passing(), **{mode: (1, f"{mode} (usb): reached login in 3 s\n  FAIL tools  missing gpart\n")})


def manifest(kernel="k1"):
    return dict({"bin:" + k: v for k, v in BINS.items()}, kernel=kernel, zfs="z1", **{"tool:gpart": "t"})


class Flow(unittest.TestCase):
    CLASSES = {"holt": {"img_panel": {"netbsd": {"guests": ["netbsd11"]}, "linux": {"guests": ["debian12", "ubuntu24"]},
                                      "openbsd": {"guests": ["openbsd8"], "blocked": "no way in yet"}}},
               "policy": {"sweep": {"days": 7}}}

    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="t2-k4-flow-")
        self.addCleanup(shutil.rmtree, self.t, True)

    def ctx(self, plan, rows=(), word=None):
        self.rs = RS(self.t, plan, word)
        facts = {"chopin": {"images": {p: {"bins": dict(BINS), "pin": {}} for p in ("linux", "netbsd", "openbsd", "haiku")}}}
        for p, size in (getattr(self, "sizes", None) or {}).items():
            facts["chopin"]["images"][p]["test"] = {"size": size}
        if getattr(self, "ceiling", None):
            facts["chopin"]["preflight"] = {"ram": {"ceiling": list(self.ceiling)}}
        specs = type("S", (), {"get": staticmethod(lambda n: None)})()
        return type("Ctx", (), {"run": self.rs, "classes": self.CLASSES, "options": {}, "ledger": list(rows), "facts": facts,
                                "specs": specs, "hosts": ["chopin"]})()

    def go(self, cells, io, rows=(), word=None, panel=None):
        plan = Plan(cells)
        c = self.ctx(plan, rows, word)
        with_measure = img.Runner.measure
        img.Runner.measure = lambda s, h, cell: {"inputs": {}, "key": "1" * 64, "spec": None, "unknown": []}
        self.addCleanup(lambda: setattr(img.Runner, "measure", with_measure))
        self.io = io
        from t2lib import gate as gmod
        self.assertTrue(hasattr(gmod, "HOST_SCRIPT"))
        return img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, panel=panel, pull=lambda: None)

    def test_a_boot_pass_needing_no_panel(self):
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, rows=[passrow(manifest(), cell="img:netbsd")])
        self.assertEqual(res["exit"], 0)
        r = io.rows[0]
        self.assertEqual((r["origin"], r["verdict"], r["class"]), ("img:t2i-20261110T0312-4f2a:netbsd:1", "PASS", "pass"))
        self.assertEqual(r["needs"]["boot:bios:tools"], "PASS")
        self.assertEqual(r["needs"]["manifest:bins"], "PASS")
        self.assertEqual(r["needs"]["release-same"], "SKIP")
        self.assertEqual(r["needs"]["refuse:rustic-bko"], "PASS")
        self.assertEqual(r["extra"]["refuse"]["rustic-bko"], "carried")
        self.assertEqual(r["extra"]["panel"], {"needed": False, "why": "storage pieces unchanged", "cells": ["holt:netbsd11+img"], "result": "none"})
        self.assertEqual(r["extra"]["release_tested"], False)
        self.assertEqual(r["extra"]["manifest"]["kernel"], "k1")
        self.assertEqual(res["blocks"][0], "img:netbsd   boot PASS   panel not needed (storage pieces unchanged)    release build not tested")
        job = next(c for c in io.started)
        # No ceiling and no image size in the facts: width 1, a 1.6 GB image's room (img-speed.md §9).
        self.assertIn("cmp-run.sh --reserve 2 4.5", job)
        self.assertIn("boot.sh --ram /mnt/bko-ram/t2i-20261110T0312-4f2a-img-netbsd --ram-gib 2 --width 1 netbsd", job)
        self.assertIn("WEAR_TAG=img:t2i-20261110T0312-4f2a:netbsd", job)
        self.assertIn("boot.sh", job)
        self.assertEqual(len(io.started), 1)

    def test_a_bko_rescue_no_run_tested_is_said(self):
        """docs/design/rescue-tui.md, "The +rescue cells": an image let by with a gap of plan.py's
        judge_rescue says it in its row (refuse:bko-rescue SKIP, never PASS, when no run drove that
        binary at all) and in the report's line; one with neither says nothing of it."""
        no_pair = "not tested with its image's own bko-holt"
        for state, gap, need in (("untested", "untested at its digest", "SKIP"), ("real", no_pair, "PASS"), ("real", None, "PASS")):
            pc = PC("img:netbsd")
            pc.binaries["bko-rescue"] = dict({"state": state, "why": "w"}, **({"gap": gap} if gap else {}))
            self.setUp()       # (a run dir of its own)
            io = IO({1: passing()}, manifest())
            res = self.go([pc], io, rows=[passrow(manifest(), cell="img:netbsd")])
            r = io.rows[0]
            self.assertEqual((res["exit"], r["verdict"], r["needs"]["refuse:bko-rescue"], r["extra"]["refuse"]["bko-rescue"]),
                             (0, "PASS", need, state))
            for text in (r["note"] or "", res["blocks"][0]):
                self.assertEqual("bko-rescue" in text, bool(gap), text)
                self.assertIn(f"bko-rescue {gap}" if gap else "", text)
        # where the hosts' images differ, the row has its own host's
        pc = PC("img:netbsd")
        old = {"state": "untested", "gap": "untested at its digest"}
        pc.binaries["bko-rescue"] = dict(old, hosts={"chopin": {"state": "real"}, "cinqcent": old})
        self.setUp()
        io = IO({1: passing()}, manifest())
        res = self.go([pc], io, rows=[passrow(manifest(), cell="img:netbsd")])
        r = io.rows[0]
        self.assertEqual((res["cells"][0]["host"], r["needs"]["refuse:bko-rescue"], r["extra"]["refuse"]["bko-rescue"]), ("chopin", "PASS", "real"))
        self.assertNotIn("bko-rescue", (r["note"] or "") + res["blocks"][0])

    def test_the_console_notes_reach_the_row_and_the_report(self):
        res1 = dict(passing(), bios=(0, Parse.NOTED))
        io = IO({1: res1}, manifest())
        history = dict(passrow(manifest(), cell="img:netbsd"), run="t2i-earlier", origin="img:t2i-earlier:netbsd:1",
                       extra={"manifest": manifest(), "panel": {"result": "pass"}, "console": {"boots": 40, "woken": 0}})
        panel = dict(history, origin="img:t2i-earlier:netbsd:1.panel", extra=dict(history["extra"], console={"boots": 40, "woken": 9}))
        res = self.go([PC("img:netbsd")], io, rows=[history, panel])
        r = io.rows[0]
        self.assertEqual(r["extra"]["console"], {"boots": 2, "woken": 2, "slow": 1, "silent": 0,
                                                 "modes": {"bios": ["woken", "slow", "woken"]}})
        self.assertIn("console: 2 stall(s) woken, 1 slow, no stall in 2 boot(s) (boot:bios)", r["note"])
        self.assertIn("img:netbsd console: 2 stall(s) woken, 1 slow, no stall in 2 boot(s) (boot:bios)", res["notes"])
        # 2 in 42 boots (the panel row's copy of the boot row's counts is not counted again)
        self.assertIn("warning: img:netbsd: 2 console stall(s) woken in 42 boot(s), past 1 in 50 (this round 2 in 2)", res["notes"])
        self.assertEqual(res["exit"], 0)

    def test_old_boots_dont_hide_a_rate_that_has_risen(self):
        def row(i, boots, woken):
            return dict(passrow(manifest(), cell="img:netbsd"), run=f"t2i-{i}", t=f"2026-11-{i:02}T00:00:00Z",
                        extra={"manifest": manifest(), "panel": {"result": "pass"}, "console": {"boots": boots, "woken": woken}})
        # Oldest last in time: 5000 good boots, then 100 with 3 stalls.
        res = self.go([PC("img:netbsd")], IO({1: passing()}, manifest()), rows=[row(1, 5000, 0), row(9, 100, 3)])
        self.assertIn("warning: img:netbsd: 3 console stall(s) woken in 102 boot(s), past 1 in 50 (this round 0 in 2)", res["notes"])

    def test_a_round_with_no_console_notes_says_nothing_of_them(self):
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, rows=[passrow(manifest(), cell="img:netbsd")])
        self.assertEqual(io.rows[0]["extra"]["console"], {"boots": 2, "woken": 0, "slow": 0, "silent": 0, "modes": {}})
        self.assertNotIn("console", io.rows[0]["note"] or "")
        self.assertFalse([n for n in res["notes"] if "console" in n], res["notes"])

    def test_the_job_is_as_wide_as_the_hosts_ceiling_holds(self):
        # img-speed.md §9, D8: Chopin's 23.2 GiB holds 4 guests, NetBSD has 2 modes; its image + 0.5 GiB.
        self.ceiling, self.sizes = (29.0, 23.2), {"netbsd": 536870912}
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, rows=[passrow(manifest(), cell="img:netbsd")])
        self.assertEqual(res["exit"], 0)
        job = io.started[0]
        self.assertIn("cmp-run.sh --reserve 1 9 ", job)
        self.assertIn("--ram-gib 1 --width 2 netbsd", job)
        st = json.loads(rd(os.path.join(self.rs.mac_dir, "img.json")))
        rec = st["cells"]["netbsd"]["attempts"]["1"]
        self.assertEqual((rec["width"], rec["reserve"]), (2, [1.0, 9.0]))

    def test_a_panel_that_passes_writes_a_second_row(self):
        io = IO({1: passing()}, manifest())
        seen = []

        def panel(cells):
            seen.append(cells)
            return {c: "PASS" for c in cells}

        res = self.go([PC("img:netbsd")], io, panel=panel)
        self.assertEqual(seen, [["holt:netbsd11+img"]])
        self.assertEqual([r["origin"] for r in io.rows], ["img:t2i-20261110T0312-4f2a:netbsd:1", "img:t2i-20261110T0312-4f2a:netbsd:1.panel"])
        self.assertEqual(io.rows[0]["extra"]["panel"]["result"], "owed")
        self.assertEqual(io.rows[1]["extra"]["panel"]["result"], "pass")
        self.assertEqual(io.rows[1]["needs"]["panel"], "PASS")
        self.assertEqual(io.rows[1]["verdict"], "PASS")
        self.assertEqual(io.rows[1]["needs"]["boot:bios:tools"], "PASS")
        self.assertEqual(res["exit"], 0)
        self.assertEqual(res["cells"][0]["rows"], ["id1", "id2"])
        self.assertEqual(res["blocks"][0], "img:netbsd   boot PASS   panel 1/1 PASS (no earlier panel)    release build not tested")

    def test_the_release_image_is_one_build_with_the_tested_one(self):
        """The row's note, its release_tested and the report's line, by the pin's `pair`; without one they are as before."""
        T, separate = "d" * 64, "release-same: separate builds; release build not tested"
        for pair, note, line in (
                ({"release_sha256": T, "test_sha256": T, "differs": []},
                 "release-same: one build with the release image, the same bytes", "one build with the release image, the same bytes"),
                ({"release_sha256": "9" * 64, "test_sha256": T, "differs": ["root:/boot.cfg"]},
                 "release-same: one build with the release image, but for /boot.cfg",
                 "one build with the release image, but for /boot.cfg"),
                (None, separate, "release build not tested")):
            with self.subTest(pair=pair):
                self.setUp()        # (a run of its own)
                pin = {"ok": True, "sha256": T, "how": "link", "stale": [], "bins": BINS}
                io = IO({1: passing()}, manifest(), pins={"netbsd": dict(pin, **({"pair": pair} if pair else {}))})
                res = self.go([PC("img:netbsd")], io, panel=lambda cells: {c: "PASS" for c in cells})
                self.assertEqual(len(io.rows), 2)
                for r in io.rows:
                    self.assertIn(note, r["note"])
                    self.assertEqual((r["needs"]["release-same"], r["extra"]["release_tested"]), ("SKIP", bool(pair)))
                self.assertEqual(res["blocks"][0], "img:netbsd   boot PASS   panel 1/1 PASS (no earlier panel)    " + line)

    def test_a_panel_that_fails(self):
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, panel=lambda cells: {c: "FAIL" for c in cells})
        self.assertEqual((io.rows[1]["extra"]["panel"]["result"], io.rows[1]["needs"]["panel"], io.rows[1]["verdict"]), ("fail", "FAIL", "FAIL"))
        self.assertEqual(res["exit"], 1)
        self.assertTrue(res["blocks"][0].startswith("img:netbsd   boot PASS   panel 0/1 PASS"))

    def test_a_panel_that_didnt_run_stays_owed(self):
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, panel=lambda cells: {c: None for c in cells})
        self.assertEqual(len(io.rows), 1)
        self.assertEqual(res["exit"], 1)
        self.assertIn("panel OWED (stopped before it ran)", res["blocks"][0])

    def test_a_stop_before_the_panel(self):
        io = IO({1: passing()}, manifest())
        calls = []

        def panel(cells):
            calls.append(cells)
            return {}

        class T:
            def tripped(self):
                return True

        plan = Plan([PC("img:netbsd")])
        c = self.ctx(plan)
        self.rs.stops.guards = T()
        real = img.Runner.measure
        img.Runner.measure = lambda s, h, cell: {"inputs": {}, "key": "1" * 64, "spec": None, "unknown": []}
        self.addCleanup(lambda: setattr(img.Runner, "measure", real))
        # the guard trips only after the boot row
        orig = hostjob.tripped
        n = {"i": 0}

        def trip(rs):
            n["i"] += 1
            return n["i"] > 2
        hostjob.tripped = trip
        self.addCleanup(lambda: setattr(hostjob, "tripped", orig))
        res = img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, panel=panel, pull=lambda: None)
        self.assertEqual(calls, [])
        self.assertEqual(res["exit"], 1)
        self.assertIn("OWED (stopped before it ran)", res["blocks"][0])

    def test_a_fail_reruns_once_as_flaky(self):
        io = IO({1: failing(), 2: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, rows=[passrow(manifest(), cell="img:netbsd")])
        self.assertEqual([r["verdict"] for r in io.rows], ["FAIL", "FLAKY-FAIL"])
        self.assertEqual(io.rows[1]["origin"].rsplit(":", 1)[1], "2")
        self.assertEqual(io.rows[1]["rule"], "rerun")
        self.assertEqual(len(io.started), 2)
        self.assertEqual(res["exit"], 1)

    def test_a_known_flake_passes_on_its_rerun(self):
        io = IO({1: failing(), 2: passing()}, manifest())
        plan = Plan([PC("img:netbsd")])
        c = self.ctx(plan, [passrow(manifest(), cell="img:netbsd")])
        self.rs.flakes = [{"guest": "*", "pattern": "missing gpart", "why": "w", "ref": "r"}]
        real = img.Runner.measure
        img.Runner.measure = lambda s, h, cell: {"inputs": {}, "key": "1" * 64, "spec": None, "unknown": []}
        self.addCleanup(lambda: setattr(img.Runner, "measure", real))
        res = img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, pull=lambda: None)
        self.assertEqual((io.rows[1]["verdict"], io.rows[1]["class"]), ("PASS", "known-flake"))
        self.assertEqual(res["exit"], 0)

    def test_a_second_fail_stands(self):
        io = IO({1: failing(), 2: failing()}, manifest())
        res = self.go([PC("img:netbsd")], io)
        self.assertEqual([r["verdict"] for r in io.rows], ["FAIL", "FAIL"])
        self.assertEqual(res["exit"], 1)
        self.assertIn("boot FAIL   panel not run", res["blocks"][0])

    def test_a_boot_fail_runs_no_panel(self):
        io = IO({1: failing(), 2: failing()}, manifest())
        res = self.go([PC("img:netbsd")], io, panel=lambda c: self.fail("no panel"))
        self.assertEqual(res["cells"][0]["verdict"], "FAIL")

    def test_the_manifest_catches_a_wrong_binary(self):
        io = IO({1: passing(), 2: passing()}, dict(manifest(), **{"bin:bko-holt": "e" * 64}))
        res = self.go([PC("img:netbsd")], io)
        self.assertEqual(io.rows[0]["needs"]["manifest:bins"], "FAIL")
        self.assertEqual(res["exit"], 1)

    def test_a_job_that_didnt_finish_is_harness(self):
        class J(IO):
            def start(self, host, cmd, log, pidfile):
                return None
        io = J({1: {}}, manifest())
        res = self.go([PC("img:netbsd")], io)
        self.assertEqual(io.rows[0]["verdict"], "HARNESS")
        self.assertEqual(len(io.rows), 1)
        self.assertEqual(res["exit"], 1)

    def test_a_refused_pin_is_not_runnable_and_exits_2(self):
        io = IO({}, None, pins={"netbsd": {"ok": False, "why": "a build is under way (no done.exit)"}})
        res = self.go([PC("img:netbsd")], io)
        self.assertEqual(res["cells"][0]["outcome"], "not-runnable")
        self.assertIn("a build is under way (no done.exit)", res["cells"][0]["reasons"])
        self.assertEqual(io.rows, [])
        self.assertEqual(res["exit"], 2)

    def test_a_refused_cell_of_the_plan_exits_2_after_the_rest(self):
        io = IO({1: passing()}, manifest())
        cells = [PC("img:netbsd"), PC("img:haiku", status="not-runnable", refused=True)]
        res = self.go(cells, io, rows=[passrow(manifest(), cell="img:netbsd")])
        self.assertEqual(len(io.rows), 1)
        self.assertEqual(res["exit"], 2)

    def test_panel_owed_goes_straight_to_the_panel(self):
        io = IO({1: passing()}, manifest())
        boot = dict(passrow(manifest(), result="owed", cell="img:netbsd"), key="1" * 64, id="boot1", host="chopin", attempt=1,
                    origin="img:t2i-old:netbsd:1", needs={"boot:bios:tools": "PASS"}, fails=[])
        boot["extra"]["panel"] = {"needed": True, "why": "no earlier panel", "cells": ["holt:netbsd11+img"], "result": "owed"}
        res = self.go([PC("img:netbsd", rule="img:panel-owed")], io, rows=[boot], panel=lambda cs: {c: "PASS" for c in cs})
        self.assertEqual(io.started, [])
        self.assertEqual(len(io.rows), 1)
        self.assertEqual(io.rows[0]["origin"], "img:t2i-20261110T0312-4f2a:netbsd:1.panel")
        self.assertEqual((io.rows[0]["needs"], io.rows[0]["extra"]["panel"]["result"]), ({"boot:bios:tools": "PASS", "panel": "PASS"}, "pass"))
        self.assertEqual(res["exit"], 0)

    def test_a_panel_owed_stands_on_the_boot_that_passed(self):
        """Not on a newer boot row at its key that said nothing, or failed: the panel's PASS would be that one's too."""
        panel = {"needed": True, "why": "no earlier panel", "cells": ["holt:netbsd11+img"], "result": "owed"}
        boot = dict(passrow(manifest(), cell="img:netbsd"), key="1" * 64, id="boot1", host="chopin", attempt=1,
                    origin="img:t2i-old:netbsd:1", needs={"boot:bios:tools": "PASS"}, fails=[])
        boot["extra"]["panel"] = panel
        for verdict, valid in (("HARNESS", True), ("FAIL", True), ("PASS", False)):
            with self.subTest((verdict, valid)):
                self.setUp()    # (a new run's dir)
                late = dict(passrow(manifest(), "2026-11-09T01:00:00Z", "none", verdict, valid, "img:netbsd"), key="1" * 64, id="boot2",
                            host="chopin", attempt=1, origin="img:t2i-late:netbsd:1", needs={"boot:bios:tools": "FAIL"}, fails=["boot"])
                io = IO({}, manifest())
                self.go([PC("img:netbsd", rule="img:panel-owed")], io, rows=[boot, late], panel=lambda cs: {c: "PASS" for c in cs})
                r = io.rows[0]
                self.assertEqual((r["verdict"], r["needs"], r["extra"]["boot_row"]), ("PASS", {"boot:bios:tools": "PASS", "panel": "PASS"}, "boot1"))
        # with none that passed in sight, nothing is written
        self.setUp()
        io = IO({}, manifest())
        self.go([PC("img:netbsd", rule="img:panel-owed")], io, rows=[late], panel=lambda cs: {c: "PASS" for c in cs})
        self.assertEqual(io.rows, [])

    def test_a_panel_owed_by_release_says_release(self):
        # (its boot row's panel wasn't needed: "storage pieces unchanged" isn't why it runs now)
        class W(Word):
            release = True
            form = "names"
        io = IO({1: passing()}, manifest())
        boot = dict(passrow(manifest(), cell="img:netbsd"), key="1" * 64, id="boot1", host="chopin", attempt=1,
                    origin="img:t2i-old:netbsd:1", needs={"boot:bios:tools": "PASS"}, fails=[])
        boot["extra"]["panel"] = {"needed": False, "why": "storage pieces unchanged", "cells": ["holt:netbsd11+img"], "result": "none"}
        res = self.go([PC("img:netbsd", rule="img:panel-owed")], io, rows=[boot], word=W(), panel=lambda cs: {c: "PASS" for c in cs})
        self.assertEqual(io.rows[0]["extra"]["panel"]["why"], "release")
        self.assertNotIn("storage pieces unchanged", res["blocks"][0])

    def test_blocked_without_release_only_reports(self):
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:openbsd")], io, panel=lambda c: self.fail("no panel"))
        self.assertEqual(io.rows[0]["extra"]["panel"]["result"], "blocked")
        self.assertEqual(res["exit"], 0)
        self.assertIn("panel NOT TESTED: blocked: no way in yet", res["blocks"][0])

    def test_blocked_fails_release(self):
        class W(Word):
            release = True
            form = "names"
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:openbsd")], io, word=W(), panel=lambda c: self.fail("no panel"))
        self.assertEqual(res["exit"], 1)

    def test_release_needs_the_panel(self):
        class W(Word):
            release = True
            form = "names"
        io = IO({1: passing()}, manifest())
        res = self.go([PC("img:netbsd")], io, word=W(), rows=[passrow(manifest(), cell="img:netbsd")],
                      panel=lambda cs: {c: "PASS" for c in cs})
        self.assertEqual(res["exit"], 0)
        self.assertEqual(io.rows[0]["extra"]["panel"]["why"], "release")
        self.assertEqual(io.rows[0]["extra"]["release"], True)
        self.assertTrue(any("no complete SweepTest2" in n for n in res["notes"]))

    def test_linux_release_same_comes_from_the_pin(self):
        modes = ("bios", "uefi", "uefi-secureboot", "cdrom")
        io = IO({1: passing(modes)}, manifest())
        plan = Plan([PC("img:linux")])
        c = self.ctx(plan, [passrow(manifest())])
        real = img.Runner.measure
        img.Runner.measure = lambda s, h, cell: {"inputs": {}, "key": "1" * 64, "spec": None, "unknown": []}
        self.addCleanup(lambda: setattr(img.Runner, "measure", real))
        spec = {"linux": {"modes": list(modes)}}
        c.specs = type("S", (), {"get": staticmethod(lambda n: type("F", (), {"entry": staticmethod(lambda p: spec[p])})() if n == "img" else None)})()
        res = img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, pull=lambda: None)
        self.assertEqual(res["exit"], 0)
        self.assertEqual(io.rows[0]["needs"]["release-same"], "PASS")
        self.assertEqual(io.rows[0]["extra"]["release_tested"], True)
        self.assertEqual(io.rows[0]["extra"]["modes"], list(modes))
        self.assertEqual(res["blocks"][0], "img:linux    boot PASS   panel not needed (storage pieces unchanged)")

    def test_an_unexpected_key_invalidates_the_row(self):
        io = IO({1: passing()}, manifest())
        plan = Plan([PC("img:netbsd")])
        c = self.ctx(plan, [passrow(manifest(), cell="img:netbsd")])
        real = img.Runner.measure
        img.Runner.measure = lambda s, h, cell: {"inputs": {}, "key": "2" * 64, "spec": None, "unknown": []}
        self.addCleanup(lambda: setattr(img.Runner, "measure", real))
        img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, pull=lambda: None)
        self.assertFalse(io.rows[0]["valid"])

    def test_a_resume_reuses_a_finished_image(self):
        io = IO({1: passing()}, manifest())
        rows = [passrow(manifest(), cell="img:netbsd")]
        self.go([PC("img:netbsd")], io, rows=rows)
        self.assertEqual(len(io.rows), 1)
        io2 = IO({1: passing()}, manifest())
        plan = Plan([PC("img:netbsd")])
        c = self.ctx(plan, rows)
        res = img.resume(c, plan, io=io2, sleep=lambda s: None, poll=0.01, pull=lambda: None)
        self.assertEqual((len(io2.rows), io2.started), (0, []))
        self.assertEqual(res["cells"][0]["verdict"], "PASS")

    # --- what isn't the image's fault is a HARNESS, never a FAIL ------------------------------
    def assert_harness(self, res, io, text):
        self.assertEqual(len(io.rows), 1)
        r = io.rows[0]
        self.assertEqual((r["verdict"], r["class"], r["needs"]), ("HARNESS", "harness", {}))
        self.assertIn(text, r["fails"][0])
        self.assertEqual(res["exit"], 1)

    def test_records_that_cant_be_read_are_a_harness(self):
        class F(IO):
            def fetch(self, host, d, names):
                return {} if any(n.startswith("boot-") for n in names) else super().fetch(host, d, names)
        io = F({1: passing()}, manifest())
        self.assert_harness(self.go([PC("img:netbsd")], io), io, "never began")

    def test_a_job_that_never_began_is_a_harness(self):
        class F(IO):
            def exit_of(self, attempt):
                return 1

            def fetch(self, host, d, names):
                return {} if any(n.startswith("boot-") for n in names) else {k: v for k, v in super().fetch(host, d, names).items() if k != ".began"}
        io = F({1: failing()}, manifest())
        self.assert_harness(self.go([PC("img:netbsd")], io), io, "never began")

    def test_a_missing_mode_is_a_harness(self):
        class F(IO):
            def fetch(self, host, d, names):
                return {k: v for k, v in super().fetch(host, d, names).items() if k != "boot-uefi.rc"}
        io = F({1: passing()}, manifest())
        self.assert_harness(self.go([PC("img:netbsd")], io), io, "boot-uefi.rc")

    def test_a_fetch_that_failed_once_is_read_again(self):
        class F(IO):
            n = 0

            def fetch(self, host, d, names):
                if any(x.startswith("boot-") for x in names):
                    F.n += 1
                    if F.n == 1:
                        return {}
                return super().fetch(host, d, names)
        io = F({1: passing()}, manifest())
        self.go([PC("img:netbsd")], io, rows=[passrow(manifest(), cell="img:netbsd")])
        self.assertEqual(io.rows[0]["verdict"], "PASS")

    def test_a_traceback_is_a_harness(self):
        tb = "Traceback (most recent call last):\n  File \"boot-test.py\", line 1\nValueError: x\n"
        io = IO({1: {"bios": (1, tb), "uefi": (0, passing()["uefi"][1])}}, manifest())
        self.assert_harness(self.go([PC("img:netbsd")], io), io, "crashed")

    def console(self, log):
        class F(IO):
            def fetch(self, host, d, names):
                return dict(super().fetch(host, d, names), **({"boot-bios.log": log} if "boot-bios.log" in names else {}))
        return F({1: {"bios": (1, "bios: QEMU exited (see /x/boot-bios.log)\n"), "uefi": (0, passing()["uefi"][1])},
                  2: {"bios": (1, "bios: QEMU exited (see /x/boot-bios.log)\n"), "uefi": (0, passing()["uefi"][1])}}, manifest())

    def test_qemu_exiting_with_no_console_is_a_harness(self):
        io = self.console("")
        self.assert_harness(self.go([PC("img:netbsd")], io), io, "no console output")

    def test_qemu_exiting_after_the_console_is_a_fail(self):
        io = self.console("SeaBIOS\nsome kernel panic\n")
        self.go([PC("img:netbsd")], io)
        self.assertEqual(io.rows[0]["verdict"], "FAIL")
        self.assertEqual(io.rows[0]["needs"]["boot:bios"], "FAIL")

    def test_a_mode_whose_exit_isnt_a_verdict_is_a_harness(self):
        io = IO({1: {"bios": (2, "boot-test.py: error: bad arguments\n"), "uefi": (0, passing()["uefi"][1])}}, manifest())
        self.assert_harness(self.go([PC("img:netbsd")], io), io, "exited 2")

    # --- resume -----------------------------------------------------------------------------
    def two_hosts(self, io, state_host="cinqcent"):
        wr(os.path.join(self.t, "img.json"), json.dumps({
            "v": 1, "cells": {"netbsd": {"attempts": {"1": {"started": "2026-11-10T00:00:00Z", "host": state_host}}, "host": state_host}},
            "pins": {h: {"netbsd": {"ok": True, "sha256": "d" * 64, "stale": [], "bins": BINS}} for h in ("chopin", "cinqcent")},
            "copy": {h: {"id": "c", "path": "/copy/c"} for h in ("chopin", "cinqcent")}}))
        pc = PC("img:netbsd", keys_={"chopin": "1" * 64, "cinqcent": "1" * 64})
        pc.placed = "chopin"
        plan = Plan([pc])
        c = self.ctx(plan, [passrow(manifest(), cell="img:netbsd")])
        self.rs.hosts = ["chopin", "cinqcent"]
        self.rs.copy = {h: {"id": "c", "path": "/copy/c"} for h in ("chopin", "cinqcent")}
        real = img.Runner.measure
        img.Runner.measure = lambda s, h, cell: {"inputs": {}, "key": "1" * 64, "spec": None, "unknown": []}
        self.addCleanup(lambda: setattr(img.Runner, "measure", real))
        return img.resume(c, plan, io=io, sleep=lambda s: None, poll=0.01, pull=lambda: None)

    def test_a_resume_reattaches_where_the_job_was_started(self):
        fetched, written = [], []

        class F(IO):
            def fetch(self, host, d, names):
                fetched.append(host)
                if host != "cinqcent":
                    return {}
                return dict(super().fetch(host, d, names), **({".exit": "0\n"} if ".exit" in names else {}))

            def script(self, host, script, data, timeout=120):
                if data.get("append"):
                    written.append(host)
                return super().script(host, script, data, timeout)
        io = F({1: passing()}, manifest())
        res = self.two_hosts(io)
        self.assertEqual(set(fetched), {"cinqcent"})
        self.assertEqual(written, ["cinqcent"])
        self.assertEqual((io.rows[0]["verdict"], res["exit"], io.started), ("PASS", 0, []))

    def test_a_resume_reads_exit_again_when_the_job_is_gone(self):
        seen = []

        class F(IO):
            def fetch(self, host, d, names):
                got = super().fetch(host, d, names)
                if ".exit" in names:
                    seen.append(1)
                    if len(seen) >= 2:   # (the job ended between the first look and alive())
                        got[".exit"] = "0\n"
                return got

            def sh(self, host, cmd, timeout=60, input=None):
                return (0, "500\n", "") if "/.pid" in cmd else super().sh(host, cmd, timeout, input)
        io = F({1: passing()}, manifest())
        self.two_hosts(io, "chopin")
        self.assertEqual(io.rows[0]["verdict"], "PASS")

    def test_a_resume_with_no_job_is_a_harness(self):
        class F(IO):
            def sh(self, host, cmd, timeout=60, input=None):
                return (0, "", "") if "/.pid" in cmd else super().sh(host, cmd, timeout, input)
        io = F({1: passing()}, manifest())
        self.two_hosts(io, "chopin")
        self.assertEqual(io.rows[0]["verdict"], "HARNESS")
        self.assertIn("no exit status", io.rows[0]["fails"][0])

    def test_a_silent_host_isnt_a_job_that_ended(self):
        class F(IO):
            def sh(self, host, cmd, timeout=60, input=None):
                return (255, "", "no route") if "/.pid" in cmd else super().sh(host, cmd, timeout, input)
        io = F({1: passing()}, manifest())
        self.two_hosts(io, "chopin")
        self.assertIn("no answer", io.rows[0]["fails"][0])

    # --- bins-stale, and whose image a panel is ----------------------------------------------
    def stale_pin(self, stale=("bko-holt",)):
        return {"netbsd": {"ok": True, "sha256": "d" * 64, "how": "link", "stale": list(stale), "bins": BINS}}

    def test_a_bins_stale_panel_is_not_runnable(self):
        def panel(cells):
            raise AssertionError("no child for a bins-stale panel")
        io = IO({1: passing()}, manifest(), pins=self.stale_pin())
        res = self.go([PC("img:netbsd")], io, panel=panel)
        self.assertEqual(res["exit"], 1)
        self.assertEqual(len(io.rows), 1)
        self.assertEqual(io.rows[0]["extra"]["panel"]["result"], "owed")
        self.assertIn("panel not runnable: bins-stale: bko-holt", res["blocks"][0])

    def test_a_panel_gets_the_boot_rows_image(self):
        got = {}

        def run_panel(self, cells):
            got.update(self.panel_images, hosts=self.panel_hosts)
            return {c: "PASS" for c in cells}
        real = img.Runner.run_panel
        img.Runner.run_panel = run_panel
        self.addCleanup(lambda: setattr(img.Runner, "run_panel", real))
        self.go([PC("img:netbsd")], IO({1: passing()}, manifest()))
        self.assertEqual(got, {"holt:netbsd11+img": "d" * 64, "hosts": {"holt:netbsd11+img": ["chopin"]}})

    def test_an_owed_panel_is_its_own_hosts(self):
        """The hosts' images differ: the newest boot row is the other one's, and the panel may run on this one alone."""
        class F(IO):
            def sh(self, host, cmd, timeout=60, input=None):
                rc, out, err = super().sh(host, cmd, timeout, input)
                return rc, out.replace("d" * 64, "e" * 64) if " tool img pin " in cmd and host == "cinqcent" else out, err
        got, keys_ = {}, {"chopin": "1" * 64, "cinqcent": "2" * 64}
        panel = {"needed": True, "why": "no earlier panel", "cells": ["holt:netbsd11+img"]}

        def boot(host, t, result):
            r = dict(passrow(manifest(), t, cell="img:netbsd"), key=keys_[host], id=host, host=host, attempt=1,
                     origin=f"img:t2i-{host}:netbsd:1", needs={"boot:bios:tools": "PASS"}, fails=[])
            r["extra"]["panel"] = dict(panel, result=result)
            return r

        def run_panel(self, cells):
            got.update(images=self.panel_images, hosts=self.panel_hosts)
            return {c: "PASS" for c in cells}
        real = img.Runner.run_panel
        img.Runner.run_panel = run_panel
        self.addCleanup(lambda: setattr(img.Runner, "run_panel", real))
        for on, sha in (("chopin", "d"), ("cinqcent", "e")):
            with self.subTest(on):
                self.setUp()    # (a new run's dir)
                other = next(h for h in keys_ if h != on)
                pc = PC("img:netbsd", rule="img:panel-owed", keys_=keys_)
                pc.placed = on
                io, plan = F({}, manifest()), Plan([pc])
                c = self.ctx(plan, [boot(on, "2026-11-09T01:00:00Z", "owed"), boot(other, "2026-11-09T02:00:00Z", "pass")])
                self.rs.hosts = list(keys_)
                self.rs.copy = {h: {"id": "c", "path": "/copy/c"} for h in keys_}
                img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, pull=lambda: None)
                self.assertEqual(got, {"images": {"holt:netbsd11+img": sha * 64}, "hosts": {"holt:netbsd11+img": [on]}})
                self.assertEqual((io.rows[0]["extra"]["boot_row"], io.rows[0]["extra"]["panel"]["result"]), (on, "pass"))

    def test_an_owed_panel_is_of_the_image_that_booted(self):
        """chopin booted it and has another image now, and cinqcent still has it: that one's panel, there."""
        class F(IO):
            def sh(self, host, cmd, timeout=60, input=None):
                rc, out, err = super().sh(host, cmd, timeout, input)
                return rc, out.replace("d" * 64, "e" * 64) if " tool img pin " in cmd and host == "chopin" else out, err
        boot = dict(passrow(manifest(), cell="img:netbsd"), key="2" * 64, id="b", host="chopin", attempt=1, origin="img:t2i-x:netbsd:1",
                    needs={"boot:bios:tools": "PASS"}, fails=[])
        boot["extra"]["panel"] = {"needed": True, "why": "no earlier panel", "cells": ["holt:netbsd11+img"], "result": "owed"}
        got = {}

        def run_panel(self, cells):
            got.update(self.panel_images)
            return {c: "PASS" for c in cells}
        for keys_ in ({"cinqcent": "2" * 64}, {"chopin": "1" * 64, "cinqcent": "2" * 64}):    # (as run_at leaves them, and all)
            with self.subTest(len(keys_)), unittest.mock.patch.object(img.Runner, "run_panel", run_panel):
                self.setUp()    # (a new run's dir)
                pc = PC("img:netbsd", rule="img:panel-owed", keys_=keys_)
                pc.placed = "cinqcent"
                io, plan = F({}, manifest()), Plan([pc])
                c = self.ctx(plan, [boot])
                self.rs.hosts = ["chopin", "cinqcent"]
                self.rs.copy = {h: {"id": "c", "path": "/copy/c"} for h in self.rs.hosts}
                img.run(c, plan, io=io, sleep=lambda s: None, poll=0.01, pull=lambda: None)
                self.assertEqual(got, {"holt:netbsd11+img": "d" * 64})
                self.assertEqual([(r["extra"]["boot_row"], r["extra"]["panel"]["result"]) for r in io.rows], [("b", "pass")])

    def test_the_panel_row_carries_the_boots_cost(self):
        io = IO({1: passing()}, manifest())
        self.go([PC("img:netbsd")], io, panel=lambda cells: {c: "PASS" for c in cells})
        self.assertEqual(len(io.rows), 2)
        self.assertEqual((io.rows[1]["wall_s"], io.rows[1]["gm"]), (io.rows[0]["wall_s"], io.rows[0]["gm"]))
        self.assertEqual(io.rows[0]["wall_s"], 100)

    def test_rows_are_ledger_rows(self):
        from t2lib import keys, ledger
        io = IO({1: passing()}, manifest())
        self.go([PC("img:netbsd")], io, panel=lambda cells: {c: "PASS" for c in cells})
        inputs = {"bin": {"netbsd/bko-holt": "sha256:" + "c" * 64}}
        for r in io.rows:
            r2 = dict(r, inputs=inputs, planned_key=None, spec={"path": "x", "sha256": "0" * 64}, commit="a" * 40, committed=True, dirty={}, copy="c")
            self.assertEqual(keys.key(r2["cell"], inputs), keys.key("img:netbsd", inputs))
            c = ledger.complete(r2, host="chopin")
            self.assertEqual(ledger.validate(c), [])

    def test_a_run_id_of_a_panel_doesnt_collide(self):
        stamp = "20261110T0312-4f2a"
        panel = runmod.new_run_id("holt", stamp, "img")
        self.assertEqual(panel, f"t2h-{stamp}-img")
        self.assertNotEqual(panel, runmod.new_run_id("holt", stamp))
        self.assertTrue(runmod.RUN_RE.match(panel))
        self.assertEqual(img.Runner.stamp(type("R", (), {"run_id": f"t2i-{stamp}"})()), stamp)


class PanelChild(unittest.TestCase):
    """run_panel starts one child holt lifecycle: t2h-STAMP-img, universe or names."""

    def go(self, form):
        from t2lib import facts as factsmod, plan as planmod, words
        t = tempfile.mkdtemp(prefix="t2-k4-panel-")
        self.addCleanup(shutil.rmtree, t, True)
        got = {}

        class W(Word):
            pass

        W.form = form
        pc = PC("img:linux")
        plan = Plan([pc])
        rs = RS(t, plan, W())
        ctx = type("Ctx", (), {"run": rs, "classes": {}, "options": {"universe": ["x"], "pull": lambda: [{"id": 1}]}, "ledger": [],
                               "facts": {"chopin": {}}, "specs": type("S", (), {"get": staticmethod(lambda n: None)})(), "hosts": ["chopin"]})()

        def lifecycle(w, c, mac_root=None, host_root=None, out=None, pull=None, shared=None):
            got.update(word=w, universe=c.options.get("universe"), shared=shared, ctx=c, mac_root=mac_root)
            return 0

        def make(w, c):
            got["after_universe"] = c.options.get("universe")
            self.assertEqual(c.options["cell_hosts"], got["ctx"].options["cell_hosts"])
            got["after_facts"] = c.facts
            return Plan([])

        saved = [(runmod, "lifecycle", runmod.lifecycle), (planmod, "known_names", planmod.known_names), (planmod, "make", planmod.make),
                 (words, "parse", words.parse), (factsmod, "probe_all", factsmod.probe_all)]
        self.addCleanup(lambda: [setattr(m, n, v) for m, n, v in saved])
        runmod.lifecycle, planmod.known_names, planmod.make = lifecycle, lambda c: {}, make
        words.parse = lambda args, known: list(args)
        factsmod.probe_all = lambda hosts, want, **kw: {"chopin": {"ok": True, "fresh": 1}}
        runner = img.Runner(ctx, plan, io=IO({}, None), pull=None)
        runner.panel_hosts = {"holt:debian12+img": ["chopin"], "holt:ubuntu24+img": ["chopin"]}
        res = runner.run_panel(["holt:debian12+img", "holt:ubuntu24+img"])
        return got, res

    def test_bare_uses_the_universe(self):
        got, res = self.go("bare")
        self.assertEqual(got["word"], ["HoltTest2"])
        self.assertEqual(got["universe"], ["holt:debian12+img", "holt:ubuntu24+img"])
        self.assertEqual(got["after_universe"], got["universe"])
        self.assertEqual(got["ctx"].options["cell_hosts"], {"holt:debian12+img": ["chopin"], "holt:ubuntu24+img": ["chopin"]})
        self.assertEqual((got["shared"].suffix, got["shared"].stamp), ("img", "20261110T0312-4f2a"))
        self.assertEqual(got["ctx"].facts, {"chopin": {"ok": True, "fresh": 1}})
        self.assertEqual(res, {"holt:debian12+img": None, "holt:ubuntu24+img": None})
        self.assertIs(got["after_facts"], got["ctx"].facts)   # (what the child's rows were keyed with)

    def test_all_names_its_cells(self):
        got, _ = self.go("All")
        self.assertEqual(got["word"], ["HoltTest2", "debian12+img", "ubuntu24+img"])
        self.assertNotIn("x", got["universe"] or [])


# --- the shell ---------------------------------------------------------------------------------

BASH = shutil.which("bash")


class ImgOne(unittest.TestCase):
    """stick/img-one.sh with stub builders: the commit file, and nothing of a real build."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-k4-one-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w = os.path.join(self.t, "work")
        self.s = os.path.join(self.t, "stick")
        self.path = os.path.join(self.t, "path")
        wr(os.path.join(self.w, "bko-bin", "netbsd", "rustic-bko"), "rustic\n", 0o755)
        wr(os.path.join(self.w, "bko-bin", "BUILD-INFO"), "bko-bin set\n")
        self.holt = os.path.join(self.w, "holt-bin", "netbsd", "bko-holt")
        wr(self.holt, "holt\n", 0o755)
        self.commit = "ab" * 20
        wr(os.path.join(self.w, "holt-bin", "netbsd", "COMMIT"), self.commit + "\n")
        # (every image carries bko-rescue: img-one.sh refuses a rescue-bin without it)
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "bko-rescue"), "rescue\n", 0o755)
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "COMMIT"), self.commit + "\n")
        wr(os.path.join(self.s, "make-img-bsd.sh"), TI.BUILD_STUB, 0o755)
        wr(os.path.join(self.s, "boot-test.py"), "print('  ok   tools  all')\n")
        wr(os.path.join(self.s, "compress-images.sh"), "#!/bin/sh\nexit 0\n", 0o755)
        # The digests and the provenance (I1) are the real ones', and so is the boot runner (I6).
        for f in ("img_inputs.py", "img-inputs.tsv", "img-swap.tsv", "boot-modes.sh"):
            shutil.copy2(os.path.join(WT, "stick", f), os.path.join(self.s, f))
        TI.stub_zoo(self.s)
        TI.stub_pair(self.s)
        wr(os.path.join(self.path, "flock"), "#!/bin/sh\nexit 0\n", 0o755)

    def run_one(self, env=None):
        e = dict(os.environ, BKO_WORK=self.w, S=self.s, PATH=self.path + ":" + os.environ["PATH"])
        e.update(env or {})
        return subprocess.run([BASH, os.path.join(WT, "stick", "img-one.sh"), "netbsd"], env=e, capture_output=True, text=True)

    def images(self):
        return os.path.join(self.w, "images", "netbsd")

    def test_written_when_the_binary_is_the_recorded_one(self):
        r = self.run_one()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(rd(os.path.join(self.images(), "result.txt")), r"(?m)^boot bios rc=0 \(1 ok, 0 FAIL, 0 stall woken\) ")

    def test_the_report_counts_the_console_notes(self):
        wr(os.path.join(self.s, "boot-test.py"),
           "print('  ok   tools  all')\n"
           "print(\"  note: stall woken: the console was quiet 15 s waiting for b'x': nudged 1 time(s) with '\\\\x14', and it answered within 2 s\")\n"
           "print(\"  note: slow, no stall: the console was quiet 15 s waiting for b'y': nudged 1 time(s) with '\\\\x14'; nothing held back came at once\")\n"
           "print(\"bios: no match for [b'z']; the console stayed silent through 2 nudge(s) with '\\\\x14' (see l)\")\n")
        r = self.run_one()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(rd(os.path.join(self.images(), "result.txt")),
                         r"(?m)^boot bios rc=0 \(1 ok, 0 FAIL, 1 stall woken, 1 slow, 1 silent\) ")
        self.assertEqual(rd(os.path.join(self.images(), "bko-holt.commit")), self.commit + "\n")
        self.assertEqual(rd(os.path.join(self.images(), "done.exit")), "0\n")

    def test_not_written_when_the_binary_changed(self):
        real = shutil.which("sha256sum")
        wr(os.path.join(self.path, "sha256sum"),
           f'#!/bin/sh\nif [ "$1" = ./bko-holt ] && [ ! -e {self.t}/changed ]; then {real} "$@"; r=$?; : >{self.t}/changed; echo another >{self.holt}; exit $r; fi\nexec {real} "$@"\n', 0o755)
        r = self.run_one()
        self.assertFalse(os.path.exists(os.path.join(self.images(), "bko-holt.commit")), r.stdout)
        self.assertIn("no bko-holt.commit", rd(os.path.join(self.images(), "result.txt")))

    def test_not_written_without_a_good_commit(self):
        wr(os.path.join(self.w, "holt-bin", "netbsd", "COMMIT"), "bef913e\n")
        self.run_one()
        self.assertFalse(os.path.exists(os.path.join(self.images(), "bko-holt.commit")))

    @unittest.skipUnless(shutil.which("flock"), "no flock here")
    def test_a_held_lock_refuses(self):
        os.makedirs(os.path.join(self.w, "images", "netbsd"), exist_ok=True)
        os.remove(os.path.join(self.path, "flock"))
        with open(os.path.join(self.w, "images", ".lock-netbsd"), "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.run_one()
        self.assertEqual(r.returncode, 3)
        self.assertIn("under way", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.images(), "done.exit")))


LINUX = sys.platform.startswith("linux") and shutil.which("flock")


class Guards(unittest.TestCase):
    """A test's T2_HOST_ROOT never reaches the real images or holt-bin.  A stub stat makes the
    world's directories "the real one", so nothing real is named."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-k4-guard-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w = os.path.join(self.t, "w")
        self.stubs = os.path.join(self.t, "path")
        self.calls = os.path.join(self.t, "calls")
        wr(os.path.join(self.stubs, "stat"), "#!/bin/sh\necho 1:1\n", 0o755)
        for x in ("ssh", "rsync"):
            wr(os.path.join(self.stubs, x), f'#!/bin/sh\necho {x} "$@" >>{self.calls}\nexit 0\n', 0o755)
        os.makedirs(os.path.join(self.w, "images", "netbsd"))
        os.makedirs(os.path.join(self.w, "holt-bin"))

    def run_it(self, script, *args, **env):
        e = dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=os.path.join(self.t, "state"), PATH=self.stubs + ":" + os.environ["PATH"])
        e.update(env)
        return subprocess.run([BASH, os.path.join(WT, "stick", script), *args], env=e, capture_output=True, text=True)

    def test_img_one(self):
        r = self.run_it("img-one.sh", "netbsd")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("the real set", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w, "images", ".lock-netbsd")))

    def test_img_lanes(self):
        wr(os.path.join(self.w, "images", "lanes.done"), "x")
        r = self.run_it("img-lanes.sh", "netbsd")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("the real set", r.stderr)
        self.assertTrue(os.path.exists(os.path.join(self.w, "images", "lanes.done")))

    def test_img_refresh_holt(self):
        r = self.run_it("img-refresh-holt.sh", "a" * 40, "c" * 64, "netbsd")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("the real set", r.stderr)

    def test_img_xcopy_needs_a_dest_images(self):
        r = self.run_it("img-xcopy.sh", "dest", "netbsd")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("BKO_DEST_IMAGES", r.stderr)
        self.assertFalse(os.path.exists(self.calls))

    def test_img_xcopy_from_a_world_needs_one_with_no_test_root_too(self):
        os.unlink(os.path.join(self.stubs, "stat"))
        r = self.run_it("img-xcopy.sh", "dest", "netbsd", T2_HOST_ROOT="/bkoscratch/test2")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertFalse(os.path.exists(self.calls))

    @unittest.skipUnless(LINUX, "needs flock and bash 4")
    def test_img_xcopy_refuses_a_source_with_no_done_exit(self):
        r = self.run_it("img-xcopy.sh", "dest", "netbsd", BKO_DEST_IMAGES="w/images")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("no ", r.stderr)
        self.assertFalse(os.path.exists(self.calls))

    def built(self):
        """An image of netbsd here that holt-bin/netbsd built."""
        d = os.path.join(self.w, "images", "netbsd")
        wr(os.path.join(d, "done.exit"), "0\n")
        wr(os.path.join(d, "bko-bin.sha256"), "%s  ./bko-holt\n" % sha_text("holt\n"))
        wr(os.path.join(d, "bko-holt.commit"), "b" * 40 + "\n")
        wr(os.path.join(self.w, "holt-bin", "netbsd", "bko-holt"), "holt\n", 0o755)

    @unittest.skipUnless(LINUX, "needs flock and bash 4")
    def test_img_xcopy_holds_dests_lock_across_the_rsync(self):
        self.built()
        r = self.run_it("img-xcopy.sh", "dest", "netbsd", BKO_DEST_IMAGES="w/images")
        self.assertEqual(r.returncode, 0, r.stderr)
        calls = rd(self.calls).splitlines()
        rs = [c for c in calls if c.startswith("rsync")]
        self.assertEqual(len(rs), 3)
        for c in rs:
            self.assertIn("flock -n w/images/.lock-netbsd rsync", c)
        for c in (rs[0], rs[2]):
            self.assertIn("--rsync-path=flock -n w/images/.lock-netbsd rsync", c)
            self.assertIn("dest:w/images/netbsd/", c)
        # (DEST's holt-bin is beside its images; the binary lands by temp name.)
        self.assertIn("--rsync-path=mkdir -p w/holt-bin/netbsd && flock -n w/images/.lock-netbsd rsync", rs[1])
        self.assertIn("dest:w/holt-bin/netbsd/.bko-holt.xcopy.", rs[1])
        self.assertTrue(rs[2].endswith("dest:w/images/netbsd/done.exit"), rs[2])
        self.assertEqual(calls[0], "ssh -n -o BatchMode=yes dest true")
        self.assertIn("cd w/images &&", calls[1])
        fin = [c for c in calls if " bash -s -- " in c]
        self.assertEqual(len(fin), 1)
        self.assertIn("bash -s -- w/holt-bin w/images netbsd %s %s .bko-holt.xcopy." % (sha_text("holt\n"), "b" * 40), fin[0])
        self.assertLess(calls.index(fin[0]), calls.index(rs[2]))

    @unittest.skipUnless(LINUX, "needs flock and bash 4")
    def test_img_xcopy_says_when_holt_bin_here_is_no_longer_the_images(self):
        self.built()
        wr(os.path.join(self.w, "holt-bin", "netbsd", "bko-holt"), "a later refresh\n", 0o755)
        r = self.run_it("img-xcopy.sh", "dest", "netbsd", BKO_DEST_IMAGES="w/images")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("NOT brought in line", r.stderr)
        self.assertIn("stick/img-refresh-holt.sh %s CODE netbsd" % ("b" * 40), r.stderr)
        calls = rd(self.calls).splitlines()
        self.assertFalse([c for c in calls if "holt-bin" in c])
        # (The image itself still lands: its pin writes bins-stale.)
        self.assertTrue(calls[-2].endswith("dest:w/images/netbsd/done.exit"), calls)

    @unittest.skipUnless(LINUX, "needs flock and bash 4")
    def test_img_xcopy_refuses_a_dest_ssh_cant_reach(self):
        self.built()
        wr(os.path.join(self.stubs, "ssh"), f'#!/bin/sh\necho ssh "$@" >>{self.calls}\necho "ssh: Could not resolve hostname dest" >&2\nexit 255\n', 0o755)
        r = self.run_it("img-xcopy.sh", "dest", "netbsd", "freebsd", BKO_DEST_IMAGES="w/images")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("ssh can't reach 'dest': name a farm host (", r.stderr)
        self.assertEqual(rd(self.calls).splitlines(), ["ssh -n -o BatchMode=yes dest true"])

    def test_img_xcopy_maps_a_farm_hosts_name_to_its_ssh(self):
        with open(os.path.join(WT, "testvm", "hosts.json"), encoding="utf-8") as f:
            row = [h for h in json.load(f)["hosts"] if h.get("enabled")][0]
        r = self.run_it("img-xcopy.sh", row["name"], "netbsd", BKO_DEST_IMAGES="w/images")
        self.assertIn("img-xcopy: %s is %s (testvm/hosts.json)" % (row["name"], row["ssh"]), r.stdout)
        self.assertEqual(r.returncode, 1, r.stderr)   # (no done.exit: refused before any ssh)
        r = self.run_it("img-xcopy.sh", "m@elsewhere.local", "netbsd", BKO_DEST_IMAGES="w/images")
        self.assertNotIn("testvm/hosts.json", r.stdout)

    @unittest.skipUnless(LINUX, "needs flock and bash 4")
    def test_img_xcopy_refuses_while_a_build_here_holds_the_lock(self):
        wr(os.path.join(self.w, "images", "netbsd", "done.exit"), "0\n")
        with open(os.path.join(self.w, "images", ".lock-netbsd"), "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.run_it("img-xcopy.sh", "dest", "netbsd", BKO_DEST_IMAGES="w/images")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse(os.path.exists(self.calls))


@unittest.skipUnless(LINUX and shutil.which("rsync"), "needs flock, bash 4 and rsync")
class XcopyHolt(unittest.TestCase):
    """stick/img-xcopy.sh brings DEST's holt-bin along with the image: an ssh stub runs the
    remote side in a directory here (DEST's home), real rsync goes through it."""
    SHA, OLD = sha_text("new holt\n"), "a" * 40
    NEW = "b" * 40

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-k4-xcopy-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w, self.dest = os.path.join(self.t, "w"), os.path.join(self.t, "dest")
        self.stubs, self.calls = os.path.join(self.t, "path"), os.path.join(self.t, "calls")
        wr(os.path.join(self.stubs, "stat"), "#!/bin/sh\necho 1:1\n", 0o755)
        wr(os.path.join(self.stubs, "ssh"), f"""#!/bin/bash
echo ssh "$@" >>{self.calls}
n=
while [ $# -gt 0 ]; do case $1 in -n) n=1; shift;; -o|-l|-p|-i) shift 2;; -*) shift;; *) break;; esac; done
shift
case "$*" in *cmp-run.sh*) exit 0;; esac
cd {self.dest} || exit 255
case "$*" in *"bash -s"*) if [ -e {self.t}/hold ]; then exec 9>>w/images/.lock-netbsd; flock 9; sh -c "$*" 9>&-; exit; fi;; esac
if [ -n "$n" ]; then exec sh -c "$*" </dev/null; fi
exec sh -c "$*"
""", 0o755)
        d = os.path.join(self.w, "images", "netbsd")
        wr(os.path.join(d, "done.exit"), "0\n")
        wr(os.path.join(d, "test", "bko.img"), "image\n")
        wr(os.path.join(d, "bko-bin.sha256"), "%s  ./bko-holt\n" % self.SHA)
        wr(os.path.join(d, "bko-holt.commit"), self.NEW + "\n")
        wr(os.path.join(self.w, "holt-bin", "netbsd", "bko-holt"), "new holt\n", 0o755)
        wr(os.path.join(self.w, "holt-bin", "netbsd", "COMMIT"), self.NEW + "\n")
        self.dh = os.path.join(self.dest, "w", "holt-bin")
        wr(os.path.join(self.dest, "w", "images", "netbsd", "done.exit"), "0\n")
        wr(os.path.join(self.dh, "netbsd", "bko-holt"), "old holt\n", 0o755)
        wr(os.path.join(self.dh, "netbsd", "COMMIT"), self.OLD + "\n")
        wr(os.path.join(self.dh, "freebsd", "bko-holt"), "fb\n", 0o755)
        wr(os.path.join(self.dh, "SHA256SUMS"), "%s  netbsd/bko-holt\n" % ("0" * 64))

    def run_it(self, **env):
        e = dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=os.path.join(self.t, "state"),
                 BKO_DEST_IMAGES="w/images", PATH=self.stubs + ":" + os.environ["PATH"])
        e.update(env)
        return subprocess.run([BASH, os.path.join(WT, "stick", "img-xcopy.sh"), "dest", "netbsd"], env=e, capture_output=True, text=True)

    def test_dests_holt_bin_is_the_images(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("netbsd: DEST's holt-bin/netbsd is bko-holt %s, commit bbbbbbb" % self.SHA[:12], r.stdout)
        self.assertEqual((rd(os.path.join(self.dh, "netbsd", "bko-holt")), rd(os.path.join(self.dh, "netbsd", "COMMIT"))),
                         ("new holt\n", self.NEW + "\n"))
        self.assertEqual(sorted(os.listdir(os.path.join(self.dh, "netbsd"))), ["COMMIT", "bko-holt"])
        self.assertEqual(rd(os.path.join(self.dh, "SHA256SUMS")),
                         "%s  freebsd/bko-holt\n%s  netbsd/bko-holt\n" % (sha_text("fb\n"), self.SHA))
        self.assertEqual(sorted(os.listdir(self.dh)), ["SHA256SUMS", "freebsd", "netbsd"])
        di = os.path.join(self.dest, "w", "images", "netbsd")
        self.assertEqual(rd(os.path.join(di, "bko-holt.commit")), self.NEW + "\n")
        self.assertEqual(rd(os.path.join(di, "done.exit")), "0\n")

    def test_a_held_lock_there_leaves_its_holt_bin(self):
        # (A build there takes the platform's lock as the binary lands: it isn't replaced, and
        # SHA256SUMS stays.)
        wr(os.path.join(self.t, "hold"), "")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("NOT brought in line", r.stderr)
        self.assertIn("a build of netbsd holds", r.stderr)
        self.assertEqual(rd(os.path.join(self.dh, "netbsd", "bko-holt")), "old holt\n")
        self.assertEqual(rd(os.path.join(self.dh, "netbsd", "COMMIT")), self.OLD + "\n")
        self.assertEqual(sorted(os.listdir(os.path.join(self.dh, "netbsd"))), ["COMMIT", "bko-holt"])
        self.assertEqual(rd(os.path.join(self.dh, "SHA256SUMS")), "%s  netbsd/bko-holt\n" % ("0" * 64))
        self.assertEqual(rd(os.path.join(self.dest, "w", "images", "netbsd", "done.exit")), "0\n")

    def test_a_bad_copy_there_is_refused(self):
        real = shutil.which("rsync")
        wr(os.path.join(self.stubs, "rsync"), f"""#!/bin/bash
{real} "$@" || exit
case "$*" in *holt-bin*) for f in {self.dh}/netbsd/.bko-holt.xcopy.*; do echo torn >"$f"; done;; esac
""", 0o755)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("its copy there is", r.stderr)
        self.assertEqual(rd(os.path.join(self.dh, "netbsd", "bko-holt")), "old holt\n")
        self.assertEqual(sorted(os.listdir(os.path.join(self.dh, "netbsd"))), ["COMMIT", "bko-holt"])


@unittest.skipUnless(LINUX, "needs flock and bash 4")
class Refresh(unittest.TestCase):
    """stick/img-refresh-holt.sh: the binary and its COMMIT never mismatched."""
    OLD, NEW, CODE = "a" * 40, "b" * 40, "c" * 64

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-k4-refresh-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w, self.hr = os.path.join(self.t, "w"), os.path.join(self.t, "state")
        self.stubs = os.path.join(self.t, "path")
        os.makedirs(self.stubs)
        self.d = os.path.join(self.w, "holt-bin", "netbsd")
        self.src = os.path.join(self.hr, "holt-bin", self.CODE)
        wr(os.path.join(self.src, "netbsd", "bko-holt"), "new\n", 0o755)
        # HoltTest2's CODE files (t2lib/holt.py's write_code_files) for that build.
        wr(os.path.join(self.src, "SHA256SUMS"), self.line("netbsd", "new\n"))
        self.build_info(self.NEW[:7])
        wr(os.path.join(self.d, "bko-holt"), "old\n", 0o755)
        wr(os.path.join(self.d, "COMMIT"), self.OLD + "\n")
        os.makedirs(os.path.join(self.w, "images"))

    RUSTC = "rustc 1.95.0 (x 2026-01-01) -C llvm-args=-unroll-runtime=false"   # (Rust issue 164297)

    def build_info(self, short, code=None, rustc=RUSTC):
        wr(os.path.join(self.src, "BUILD-INFO"),
           f"bko-holt code {code or self.CODE} (holt {short}), HoltTest2's builds (testvm/test2/t2lib/holt.py)\n"
           f"sha256 {hashlib.sha256(b'new').hexdigest()} netbsd/bko-holt {rustc} host cage time 0 run r1\n")

    def run_it(self, **env):
        e = dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=self.hr, PATH=self.stubs + ":" + os.environ["PATH"])
        e.pop("BKO_ALLOW_NO_UNROLL_FIX", None)
        e.update(env)
        return subprocess.run([BASH, os.path.join(WT, "stick", "img-refresh-holt.sh"), self.NEW, self.CODE, "netbsd"],
                              env=e, capture_output=True, text=True)

    def test_a_refresh(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((rd(os.path.join(self.d, "bko-holt")), rd(os.path.join(self.d, "COMMIT"))), ("new\n", self.NEW + "\n"))
        self.assertEqual(sorted(os.listdir(self.d)), ["COMMIT", "bko-holt"])

    def sums(self):
        return rd(os.path.join(self.w, "holt-bin", "SHA256SUMS"))

    def line(self, plat, text):
        return "%s  %s/bko-holt\n" % (hashlib.sha256(text.encode()).hexdigest(), plat)

    def test_a_refresh_writes_the_sets_sha256sums(self):
        # Every PLATFORM/bko-holt there gets its line, refreshed or not; a stale file is replaced.
        wr(os.path.join(self.w, "holt-bin", "freebsd", "bko-holt"), "fb\n", 0o755)
        wr(os.path.join(self.w, "holt-bin", "SHA256SUMS"), "%s  netbsd/bko-holt\n" % ("0" * 64))
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.sums(), self.line("freebsd", "fb\n") + self.line("netbsd", "new\n"))
        self.assertEqual(sorted(os.listdir(os.path.join(self.w, "holt-bin"))), ["SHA256SUMS", "freebsd", "netbsd"])
        c = subprocess.run(["sha256sum", "-c", "--strict", "--quiet", "SHA256SUMS"], cwd=os.path.join(self.w, "holt-bin"))
        self.assertEqual(c.returncode, 0)

    def test_a_failed_copy_still_leaves_true_sums(self):
        wr(os.path.join(self.w, "holt-bin", "SHA256SUMS"), "%s  netbsd/bko-holt\n" % ("0" * 64))
        self.fail_mv_on("/bko-holt")
        self.assertEqual(self.run_it().returncode, 1)
        self.assertEqual(self.sums(), self.line("netbsd", "old\n"))

    def test_cut_short_at_the_sums_leaves_none(self):
        wr(os.path.join(self.w, "holt-bin", "SHA256SUMS"), "%s  netbsd/bko-holt\n" % ("0" * 64))
        self.fail_mv_on("/SHA256SUMS")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("SHA256SUMS not written", r.stderr)
        self.assertEqual(rd(os.path.join(self.d, "bko-holt")), "new\n")
        self.assertEqual(sorted(os.listdir(os.path.join(self.w, "holt-bin"))), ["netbsd"])

    def fail_mv_on(self, what):
        real = shutil.which("mv")
        wr(os.path.join(self.stubs, "mv"), f'#!/bin/sh\nfor a; do case $a in *{what}) exit 1;; esac; done\nexec {real} "$@"\n', 0o755)

    def test_cut_short_at_commit_leaves_no_commit(self):
        self.fail_mv_on("/COMMIT")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertEqual(rd(os.path.join(self.d, "bko-holt")), "new\n")
        self.assertFalse(os.path.exists(os.path.join(self.d, "COMMIT")))

    def test_cut_short_at_the_binary_leaves_no_commit(self):
        self.fail_mv_on("/bko-holt")
        self.assertEqual(self.run_it().returncode, 1)
        self.assertEqual(rd(os.path.join(self.d, "bko-holt")), "old\n")
        self.assertFalse(os.path.exists(os.path.join(self.d, "COMMIT")))

    def test_a_held_lock_refuses_and_writes_nothing(self):
        with open(os.path.join(self.w, "images", ".lock-netbsd"), "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.run_it()
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertEqual(rd(os.path.join(self.d, "COMMIT")), self.OLD + "\n")

    def assert_refused(self, r, why):
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(why, r.stderr)
        self.assertEqual((rd(os.path.join(self.d, "bko-holt")), rd(os.path.join(self.d, "COMMIT"))),
                         ("old\n", self.OLD + "\n"))

    def test_no_sha256sums_or_no_line_for_the_binary_refuses(self):
        os.unlink(os.path.join(self.src, "SHA256SUMS"))
        self.assert_refused(self.run_it(), f"no {self.src}/SHA256SUMS: nothing to check the builds against")
        wr(os.path.join(self.src, "SHA256SUMS"), self.line("freebsd", "new\n"))
        self.assert_refused(self.run_it(), "SHA256SUMS has no line for netbsd/bko-holt")
        wr(os.path.join(self.src, "SHA256SUMS"), self.line("netbsd", "other\n"))
        self.assert_refused(self.run_it(), "its SHA256SUMS says")

    def test_no_build_info_refuses(self):
        os.unlink(os.path.join(self.src, "BUILD-INFO"))
        self.assert_refused(self.run_it(), "BUILD-INFO: nothing says which commit CODE was built from")
        wr(os.path.join(self.src, "BUILD-INFO"), "something else\n")
        self.assert_refused(self.run_it(), "BUILD-INFO's first line isn't HoltTest2's")

    def test_a_commit_build_info_doesnt_name_refuses(self):
        self.build_info("aaaaaaa")
        self.assert_refused(self.run_it(), f"was built from holt aaaaaaa, not {self.NEW[:7]}")

    def test_a_dirty_or_unknown_build_refuses(self):
        self.build_info(self.NEW[:7] + ".dirty")
        self.assert_refused(self.run_it(), "was built from a dirty tree, holt bbbbbbb.dirty")
        self.build_info("?")
        self.assert_refused(self.run_it(), "was built from an unknown commit")

    def test_a_build_without_the_flag_of_164297_refuses(self):
        self.build_info(self.NEW[:7], rustc="rustc 1.98.1 (x 2026-01-01)")
        self.assert_refused(self.run_it(), "netbsd/bko-holt's record names no -unroll-runtime=false (its Rust: 'rustc 1.98.1 (x")
        # (Another platform's line has it; this one has none of its own.)
        wr(os.path.join(self.src, "BUILD-INFO"), f"bko-holt code {self.CODE} (holt {self.NEW[:7]}), HoltTest2's builds\n"
           f"sha256 {'1' * 64} bko-holt {self.RUSTC} host cage time 0 run r1\n")
        self.assert_refused(self.run_it(), "Rust issue 164297")
        r = self.run_it(BKO_ALLOW_NO_UNROLL_FIX="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("netbsd/bko-holt is without the flag against Rust issue 164297: taken anyway", r.stderr)

    def test_another_codes_build_info_refuses(self):
        self.build_info(self.NEW[:7], code="d" * 64)
        self.assert_refused(self.run_it(), "BUILD-INFO names code dddddddddddd, not cccccccccccc")

    def lines(self, first, own):
        """BUILD-INFO as HoltTest2 writes it since builds carry their commit: the first
        line naming FIRST ('?' when the builds' commits differ), netbsd's its own OWN."""
        wr(os.path.join(self.src, "BUILD-INFO"),
           f"bko-holt code {self.CODE} (holt {first}), HoltTest2's builds (testvm/test2/t2lib/holt.py)\n"
           f"sha256 {'1' * 64} bko-holt rustc 1.92 host chopin time 0 run r0 commit eeeeeee.dirty\n"
           f"sha256 {hashlib.sha256(b'new').hexdigest()} netbsd/bko-holt {self.RUSTC} host cage time 0 run r1 commit {own}\n")

    def test_each_platforms_own_line_names_its_commit(self):
        # Audit F19 review 2: the first line says '?' (or .dirty) once one build came
        # from another commit or a dirty tree, and no run of HoltTest2 at that CODE
        # rebuilds it: the platforms refreshed are taken by their own lines.
        self.lines(self.NEW[:7], self.NEW[:7] + ".dirty")
        self.assert_refused(self.run_it(), "netbsd: ")
        self.assertIn("was built from a dirty tree, holt bbbbbbb.dirty", self.run_it().stderr)
        self.lines(self.NEW[:7], "?")
        self.assertIn("was built from an unknown commit", self.run_it().stderr)
        self.lines(self.NEW[:7], self.OLD[:7])
        self.assertIn(f"was built from holt {self.OLD[:7]}, not {self.NEW[:7]}", self.run_it().stderr)
        self.lines("?.dirty", self.NEW[:7])
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((rd(os.path.join(self.d, "bko-holt")), rd(os.path.join(self.d, "COMMIT"))), ("new\n", self.NEW + "\n"))

    def git(self, repo, *args):
        e = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
                 GIT_COMMITTER_EMAIL="t@t", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        return subprocess.run(["git", "-C", repo] + list(args), env=e, capture_output=True, text=True, check=True).stdout.strip()

    def test_a_build_of_an_earlier_commit_with_the_same_code_is_taken(self):
        # A Mac run built linux at m1; Bigfoot's round at b1 (only testvm/ and holt's
        # *.md and tests/ changed since: the same CODE) reuses it: taken for b1, said;
        # never once bko-holt's code differs.
        repo = os.path.join(self.t, "repo")
        os.makedirs(os.path.join(repo, "stick"))
        shutil.copy(os.path.join(WT, "stick", "img-refresh-holt.sh"), os.path.join(repo, "stick"))
        self.git(repo, "init", "-q")
        wr(os.path.join(repo, "holt", "src", "main.rs"), "fn main() {}\n")
        wr(os.path.join(repo, "holt", "README.md"), "a\n")
        wr(os.path.join(repo, "testvm", "x"), "1\n")
        self.git(repo, "add", "-A")
        self.git(repo, "commit", "-qm", "m1")
        m1 = self.git(repo, "rev-parse", "HEAD")
        for f, text in (("testvm/x", "2\n"), ("holt/README.md", "b\n"), ("holt/tests/t.rs", "#[test] fn t() {}\n")):
            wr(os.path.join(repo, f), text)
        self.git(repo, "add", "-A")
        self.git(repo, "commit", "-qm", "b1")
        b1 = self.git(repo, "rev-parse", "HEAD")
        wr(os.path.join(repo, "holt", "src", "main.rs"), "fn main() { () }\n")
        self.git(repo, "commit", "-qam", "b2")
        b2 = self.git(repo, "rev-parse", "HEAD")
        self.lines("?", m1[:7])
        e = dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=self.hr, PATH=self.stubs + ":" + os.environ["PATH"])
        go = lambda commit: subprocess.run([BASH, os.path.join(repo, "stick", "img-refresh-holt.sh"), commit, self.CODE, "netbsd"],
                                           env=e, capture_output=True, text=True)
        r = go(b2)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(f"netbsd: {self.src} was built from holt {m1[:7]}, not {b2[:7]}, and bko-holt's code differs", r.stderr)
        self.assertEqual(rd(os.path.join(self.d, "COMMIT")), self.OLD + "\n")
        r = go("f" * 40)
        self.assertIn("doesn't know both to compare their bko-holt code", r.stderr)
        r = go(b1)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"netbsd: built from holt {m1[:7]}, whose bko-holt code is {b1[:7]}'s", r.stdout)
        self.assertEqual((rd(os.path.join(self.d, "bko-holt")), rd(os.path.join(self.d, "COMMIT"))), ("new\n", b1 + "\n"))
        # A dirty build is never taken so: its tree wasn't m1's.
        self.lines("?", m1[:7] + ".dirty")
        self.assertIn("was built from a dirty tree", go(b1).stderr)

    def test_a_binary_that_changed_after_the_check_is_not_installed(self):
        # (cp's stub copies something else: a build that landed between check and copy.)
        wr(os.path.join(self.stubs, "cp"), f'#!/bin/sh\nfor a; do last=$a; done\necho changed >"$last"\n', 0o755)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("netbsd: not refreshed", r.stderr)
        self.assertEqual(rd(os.path.join(self.d, "bko-holt")), "old\n")
        self.assertEqual(sorted(os.listdir(self.d)), ["COMMIT", "bko-holt"])

    def test_the_lock_is_held_while_it_copies(self):
        # (cp's stub tries the lock: it must find it taken.)
        lk = os.path.join(self.w, "images", ".lock-netbsd")
        wr(os.path.join(self.stubs, "cp"), f'#!/bin/sh\nflock -n {lk} true && echo free >{self.t}/seen || echo held >{self.t}/seen\nexec {shutil.which("cp")} "$@"\n', 0o755)
        self.assertEqual(self.run_it().returncode, 0)
        self.assertEqual(rd(os.path.join(self.t, "seen")), "held\n")


class BootSh(unittest.TestCase):
    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-k4-bootsh-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        # A copy's layout, with boot-test.py a stub that notes its arguments.
        self.root = os.path.join(self.t, "copy")
        os.makedirs(os.path.join(self.root, "testvm", "test2", "img"))
        shutil.copy(os.path.join(T2, "img", "boot.sh"), os.path.join(self.root, "testvm", "test2", "img", "boot.sh"))
        os.makedirs(os.path.join(self.root, "stick"))
        shutil.copy(os.path.join(WT, "stick", "boot-modes.sh"), os.path.join(self.root, "stick", "boot-modes.sh"))
        TI.stub_zoo(os.path.join(self.root, "stick"))
        wr(os.path.join(self.root, "stick", "boot-test.py"),
           "import json, sys\nprint(' '.join(sys.argv[1:]))\n"
           "if '--manifest' in sys.argv:\n    json.dump({'kernel': 'k'}, open(sys.argv[sys.argv.index('--manifest') + 1], 'w'))\n"
           "sys.exit(1 if sys.argv[2] == 'uefi' else 0)\n")
        self.pin = os.path.join(self.t, "rescuer.img")
        wr(self.pin, "x")

    def boot(self, *modes):
        out = os.path.join(self.t, "out")
        r = subprocess.run([BASH, os.path.join(self.root, "testvm", "test2", "img", "boot.sh"), "linux", self.pin, out] + list(modes),
                           capture_output=True, text=True)
        return r, out

    def test_modes_media_and_one_manifest(self):
        r, out = self.boot("bios", "uefi", "cdrom")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("--manifest", rd(os.path.join(out, "boot-bios.out")))
        self.assertNotIn("--manifest", rd(os.path.join(out, "boot-uefi.out")))
        self.assertIn("bios --platform linux --media cdrom", rd(os.path.join(out, "boot-cdrom.out")))
        self.assertEqual(rd(os.path.join(out, "boot-uefi.rc")).strip(), "1")
        self.assertEqual(json.loads(rd(os.path.join(out, "manifest.json"))), {"kernel": "k"})

    def test_a_pass(self):
        r, _ = self.boot("bios")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_no_pin(self):
        os.unlink(self.pin)
        self.assertEqual(self.boot("bios")[0].returncode, 2)

    @unittest.skipUnless(LINUX, "GNU rm")
    def test_a_signal_removes_the_ram_dir(self):
        for sig in (signal.SIGTERM, signal.SIGHUP):
            wr(os.path.join(self.root, "stick", "boot-test.py"), "import time\ntime.sleep(30)\n")
            ram = os.path.join(self.t, f"ram-{int(sig)}")
            p = subprocess.Popen([BASH, os.path.join(self.root, "testvm", "test2", "img", "boot.sh"), "--ram", ram, "linux", self.pin,
                                  os.path.join(self.t, "out"), "bios"], start_new_session=True)
            for _ in range(200):
                if os.path.isdir(ram):
                    break
                time.sleep(0.05)
            time.sleep(0.3)
            os.killpg(p.pid, sig)
            self.assertEqual(p.wait(30), 128 + int(sig))
            self.assertFalse(os.path.exists(ram))

    def test_the_handlers_ignore_a_second_signal(self):
        text = rd(os.path.join(T2, "img", "boot.sh"))
        for code, name in ((143, "TERM"), (130, "INT"), (129, "HUP")):
            self.assertIn(f"""trap 'trap "" TERM INT HUP; exit {code}' {name}""", text)


class BootModes(unittest.TestCase):
    """stick/boot-modes.sh (img-speed.md §9, I6): modes side by side, the RAM copy, the manifest."""
    STUB = (
        "import json, os, signal, sys, time\n"
        "a = sys.argv[1:]\nmode = a[1] + ('-cd' if 'cdrom' in a else '')\n"
        "cfg = json.loads(os.environ.get('STUB', '{}')).get(mode, {})\n"
        "log = os.environ['STUB_LOG']\n"
        "with open(log, 'a') as f:\n    f.write(f'start {mode} {time.time()} {a[0]}\\n')\n"
        "signal.signal(signal.SIGTERM, lambda n, _f: (open(log, 'a').write(f'term {mode}\\n'), sys.exit(143)))\n"
        "time.sleep(cfg.get('sleep', 0.6))\n"
        "print(' '.join(a))\n"
        "if cfg.get('reached', True):\n    print(f'{a[1]} (usb): reached login in 3 s')\n    print('  ok   tools  all')\n"
        "if '--manifest' in a and cfg.get('reached', True):\n"
        "    json.dump({'kernel': mode}, open(a[a.index('--manifest') + 1], 'w'))\n"
        "with open(log, 'a') as f:\n    f.write(f'end {mode} {time.time()}\\n')\n"
        "sys.exit(cfg.get('rc', 0))\n")

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-i6-modes-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.s = os.path.join(self.t, "stick")
        os.makedirs(self.s)
        shutil.copy(os.path.join(WT, "stick", "boot-modes.sh"), os.path.join(self.s, "boot-modes.sh"))
        TI.stub_zoo(self.s)
        wr(os.path.join(self.s, "boot-test.py"), self.STUB)
        self.img = os.path.join(self.t, "x.img")
        wr(self.img, "image bytes\n")
        self.log = os.path.join(self.t, "stub.log")
        self.out = os.path.join(self.t, "out")

    def run_modes(self, *args, stub=None, modes=("bios", "uefi")):
        env = dict(os.environ, STUB=json.dumps(stub or {}), STUB_LOG=self.log)
        return subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh")] + list(args) + ["linux", self.img, self.out] + list(modes),
                              env=env, capture_output=True, text=True, timeout=60)

    def events(self):
        ev = {}
        for line in rd(self.log).splitlines():
            f = line.split()
            if f[0] in ("start", "end"):
                ev.setdefault(f[1], {})[f[0]] = float(f[2])
                if f[0] == "start":
                    ev[f[1]]["img"] = f[3]
        return ev

    def overlap(self, ev, a, b):
        return ev[a]["start"] < ev[b]["end"] and ev[b]["start"] < ev[a]["end"]

    def test_width_1_is_one_after_another_in_order(self):
        r = self.run_modes()
        self.assertEqual(r.returncode, 0, r.stderr)
        ev = self.events()
        self.assertFalse(self.overlap(ev, "bios", "uefi"))
        self.assertLess(ev["bios"]["start"], ev["uefi"]["start"])
        self.assertIn("width: 1, modes: bios uefi", rd(os.path.join(self.out, "boot-modes.txt")))

    def test_width_2_runs_two_at_once_and_no_more(self):
        modes = ("bios", "uefi", "uefi-secureboot", "cdrom")
        r = self.run_modes("--width", "2", modes=modes, stub={"bios": {"sleep": 1.5}, "uefi": {"sleep": 1.5}})
        self.assertEqual(r.returncode, 0, r.stderr)
        ev = self.events()
        self.assertTrue(self.overlap(ev, "bios", "uefi"))
        # Never three at once: the third starts only once one of the first two ended.
        for m in ("uefi-secureboot", "bios-cd"):
            at = ev[m]["start"]
            self.assertLessEqual(sum(1 for o in ev.values() if o["start"] <= at < o.get("end", 1e18)), 2, m)
        for m in modes:
            self.assertEqual(rd(os.path.join(self.out, f"boot-{m}.rc")).strip(), "0", m)
        self.assertIn("bios --platform linux --media cdrom", rd(os.path.join(self.out, "boot-cdrom.out")))

    def test_each_modes_verdict_is_its_own(self):
        r = self.run_modes("--width", "2", stub={"uefi": {"rc": 1}})
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertEqual(rd(os.path.join(self.out, "boot-bios.rc")).strip(), "0")
        self.assertEqual(rd(os.path.join(self.out, "boot-uefi.rc")).strip(), "1")
        self.assertIn("failed: 1 of 2", rd(os.path.join(self.out, "boot-modes.txt")))

    def test_the_manifest_is_the_first_modes(self):
        mf = os.path.join(self.out, "manifest.json")
        r = self.run_modes("--width", "2", "--manifest", mf)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(rd(mf)), {"kernel": "bios"})
        self.assertIn("--manifest", rd(os.path.join(self.out, "boot-bios.out")))
        self.assertNotIn("--manifest", rd(os.path.join(self.out, "boot-uefi.out")))
        self.assertFalse(os.path.exists(os.path.join(self.out, "manifest-uefi.out")))

    def test_a_first_mode_that_never_reached_its_checks_hands_the_manifest_on(self):
        mf = os.path.join(self.out, "manifest.json")
        modes = ("bios", "uefi", "cdrom")
        r = self.run_modes("--width", "3", "--manifest", mf, modes=modes,
                           stub={"bios": {"rc": 1, "reached": False}, "uefi": {"rc": 1, "reached": False}})
        self.assertEqual(r.returncode, 1, r.stderr)
        # cdrom is the next that completed its checks: booted once more, alone, after the batch.
        self.assertEqual(json.loads(rd(mf)), {"kernel": "bios-cd"})
        self.assertIn("--manifest", rd(os.path.join(self.out, "manifest-cdrom.out")))
        self.assertNotIn("--manifest", rd(os.path.join(self.out, "boot-cdrom.out")))
        starts = [l.split()[1] for l in rd(self.log).splitlines() if l.startswith("start")]
        self.assertEqual(starts[-1], "bios-cd")
        self.assertEqual(len(starts), 4)
        ends = [float(l.split()[2]) for l in rd(self.log).splitlines() if l.startswith("end")]
        self.assertGreaterEqual(float([l for l in rd(self.log).splitlines() if l.startswith("start")][-1].split()[2]), max(ends[:3]))
        # The verdicts stay the batch's.
        self.assertEqual([rd(os.path.join(self.out, f"boot-{m}.rc")).strip() for m in modes], ["1", "1", "0"])
        self.assertFalse(os.path.exists(os.path.join(self.out, "boot-manifest-cdrom.rc")))

    def test_the_modes_boot_a_checked_copy_in_the_ram_dir(self):
        ram = os.path.join(self.t, "ram")
        r = self.run_modes("--width", "2", "--ram", ram, "--sha256", sha_text("image bytes\n"))
        self.assertEqual(r.returncode, 0, r.stderr)
        ev = self.events()
        for m in ("bios", "uefi"):
            self.assertTrue(ev[m]["img"].startswith(ram + "/boot-modes."), ev[m]["img"])
        self.assertEqual(os.listdir(ram), [])   # the copy is gone
        self.assertIn("image: a copy in " + ram, rd(os.path.join(self.out, "boot-modes.txt")))

    def test_no_copy_when_it_differs_or_has_no_room(self):
        ram = os.path.join(self.t, "ram")
        r = self.run_modes("--ram", ram, "--sha256", "0" * 64)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.events()["bios"]["img"], self.img)
        self.assertIn("the copy's SHA-256 is", rd(os.path.join(self.out, "boot-modes.txt")))
        self.assertEqual(os.listdir(ram), [])
        os.unlink(self.log)
        r = self.run_modes("--ram", ram, "--ram-gib", "0.4")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.events()["bios"]["img"], self.img)
        self.assertIn("+ 0.5 GiB is over what", rd(os.path.join(self.out, "boot-modes.txt")))

    def test_two_stick_modes_boot_a_second_stick_of_the_image(self):
        modes = {"uefi-2stick": "uefi", "bios-2stick": "bios", "uefi-secureboot-2stick": "uefi-secureboot",
                 "uefi-2stick-oldmenu": "uefi"}
        r = self.run_modes(modes=tuple(modes))
        self.assertEqual(r.returncode, 0, r.stderr)
        for m, fw in modes.items():
            out = rd(os.path.join(self.out, f"boot-{m}.out")).splitlines()[0]
            self.assertTrue(out.startswith(f"{self.img} {fw} --platform linux --media usb "), out)
            self.assertIn(f"--other-stick {self.img}", out)
            self.assertEqual("--no-esp-menu" in out.split(), m.endswith("-oldmenu"), out)
        for m in modes:
            bsd = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "freebsd", self.img, self.out, m],
                                 capture_output=True, text=True, timeout=60)
            self.assertEqual(bsd.returncode, 2, bsd.stderr)

    def test_toram_modes_and_the_swap_disk(self):
        # docs/design/rescue-ram.md: --toram, --low-memory; --swap-disk on uefi and the *-toram modes.
        # R5d: *-toram-repo, the toram modes with --repo-disk.
        modes = {"bios-toram": ("bios", "--toram", True), "uefi-secureboot-toram": ("uefi-secureboot", "--toram", True),
                 "uefi-toram-lowmem": ("uefi", "--low-memory", False), "bios": ("bios", None, False),
                 "uefi-toram-repo": ("uefi", "--toram", True), "uefi-secureboot-toram-repo": ("uefi-secureboot", "--toram", True),
                 "bios-toram-repo": ("bios", "--toram", True)}
        r = self.run_modes(modes=tuple(modes))
        self.assertEqual(r.returncode, 0, r.stderr)
        for m, (fw, flag, swap) in modes.items():
            out = rd(os.path.join(self.out, f"boot-{m}.out")).splitlines()[0].split()
            self.assertEqual(out[1], fw, out)
            self.assertEqual([f for f in out if f in ("--toram", "--low-memory")], [flag] if flag else [], out)
            self.assertEqual("--swap-disk" in out, swap, out)
            self.assertEqual("--repo-disk" in out, m.endswith("-toram-repo"), out)
        r = self.run_modes(modes=("uefi",))
        self.assertIn("--swap-disk", rd(os.path.join(self.out, "boot-uefi.out")).split())
        for m in ("uefi-toram", "bios-toram-lowmem", "uefi-toram-repo"):
            bsd = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "freebsd", self.img, self.out, m],
                                 capture_output=True, text=True, timeout=60)
            self.assertEqual(bsd.returncode, 2, bsd.stderr)
        bsd = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "--no-zoo", "freebsd", self.img, self.out, "uefi"],
                             env=dict(os.environ, STUB="{}", STUB_LOG=self.log), capture_output=True, text=True, timeout=60)
        self.assertEqual(bsd.returncode, 0, bsd.stderr)
        self.assertNotIn("--swap-disk", rd(os.path.join(self.out, "boot-uefi.out")).split())

    def test_boot_menu_modes(self):
        # docs/design/boot-menu.md: uefi-backup-ram, uefi-restore-ram-otherdisk (--guest DIR, BKO_WORK's
        # vms/ubuntu26-uefi by default), uefi-boot-env and bios-boot-env (its serial noise); the first
        # two never get the zoo.
        modes = {"uefi-backup-ram": ["--backup-ram"], "uefi-boot-env": ["--boot-env"], "bios-boot-env": ["--boot-env"],
                 "uefi-restore-ram-otherdisk": ["--restore-otherdisk", "/g/ubuntu26-uefi"]}
        r = self.run_modes("--guest", "/g/ubuntu26-uefi", modes=tuple(modes))
        self.assertEqual(r.returncode, 0, r.stderr)
        notes = rd(os.path.join(self.out, "boot-modes.txt"))
        zoo = "zoo: ro-boot-zoo@" in notes   # (none on an arm64 host)
        for m, flags in modes.items():
            out = rd(os.path.join(self.out, f"boot-{m}.out")).splitlines()[0].split()
            self.assertEqual(out[1], m.split("-")[0], out)
            at = out.index(flags[0])
            self.assertEqual(out[at:at + len(flags)], flags, out)
            self.assertEqual("--zoo" in out, zoo and m.endswith("-boot-env"), out)
            self.assertNotIn("--swap-disk", out)
        self.assertIn("zoo: not for uefi-backup-ram", notes)
        self.assertIn("zoo: not for uefi-restore-ram-otherdisk", notes)
        env = dict(os.environ, STUB="{}", STUB_LOG=self.log, BKO_WORK="/w")
        r = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "linux", self.img, self.out,
                            "uefi-restore-ram-otherdisk"], env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("--restore-otherdisk /w/vms/ubuntu26-uefi", rd(os.path.join(self.out, "boot-uefi-restore-ram-otherdisk.out")))
        for m in modes:
            bsd = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "freebsd", self.img, self.out, m],
                                 capture_output=True, text=True, timeout=60)
            self.assertEqual(bsd.returncode, 2, bsd.stderr)

    def test_splash_modes(self):
        # docs/design/plymouth.md, "Tests": the entries whose console is the screen (boot-test.py
        # --screen), Esc in uefi-splash alone, the run from RAM twin's --toram; no swap disk; the
        # zoo as in any mode; Linux only.
        modes = {"uefi-splash": ("uefi", ["--screen", "splash", "--esc"]),
                 "uefi-secureboot-splash": ("uefi-secureboot", ["--screen", "splash"]),
                 "bios-splash": ("bios", ["--screen", "splash"]),
                 "uefi-toram-splash": ("uefi", ["--screen", "splash", "--toram"]),
                 "bios-safe": ("bios", ["--screen", "safe"])}
        r = self.run_modes(modes=tuple(modes))
        self.assertEqual(r.returncode, 0, r.stderr)
        zoo = "zoo: ro-boot-zoo@" in rd(os.path.join(self.out, "boot-modes.txt"))
        for m, (fw, flags) in modes.items():
            out = rd(os.path.join(self.out, f"boot-{m}.out")).splitlines()[0].split()
            self.assertEqual(out[1], fw, out)
            at = out.index("--screen")
            self.assertEqual(out[at:at + len(flags)], flags, out)
            self.assertEqual("--esc" in out, m == "uefi-splash", out)
            self.assertEqual("--toram" in out, m == "uefi-toram-splash", out)
            self.assertNotIn("--swap-disk", out)
            self.assertEqual("--zoo" in out, zoo, out)
        for m in modes:
            bsd = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "freebsd", self.img, self.out, m],
                                 capture_output=True, text=True, timeout=60)
            self.assertEqual(bsd.returncode, 2, bsd.stderr)

    def test_two_stick_copies_are_held_to_the_ram_gib_when_tmpdir_is_the_ram_dir(self):
        ram = os.path.join(self.t, "ram")
        os.makedirs(ram)
        modes = ("bios", "uefi-2stick", "bios-2stick", "uefi-2stick-oldmenu")
        for tmpdir, want in ((ram, True), (self.t, False)):
            env = dict(os.environ, STUB="{}", STUB_LOG=self.log, TMPDIR=tmpdir)
            r = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "--width", "2", "--ram", ram, "--ram-gib", "4.1",
                                "linux", self.img, self.out] + list(modes), env=env, capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            for m in modes:
                out = rd(os.path.join(self.out, f"boot-{m}.out")).splitlines()[0].split()
                self.assertEqual("--tmp-gib" in out, want and m != "bios", (tmpdir, m, out))
                if "--tmp-gib" in out:
                    self.assertEqual(out[out.index("--tmp-gib") + 1], "4.1")
        # No --ram-gib: nothing to hold them to.
        env = dict(os.environ, STUB="{}", STUB_LOG=self.log, TMPDIR=ram)
        r = subprocess.run([BASH, os.path.join(self.s, "boot-modes.sh"), "--ram", ram, "linux", self.img, self.out, "uefi-2stick"],
                           env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("--tmp-gib", rd(os.path.join(self.out, "boot-uefi-2stick.out")))

    def test_cdrom_modes_attach_the_image_as_a_cd(self):
        r = self.run_modes(modes=("cdrom", "cdrom-uefi"))
        self.assertEqual(r.returncode, 0, r.stderr)
        for m, fw in (("cdrom", "bios"), ("cdrom-uefi", "uefi")):
            out = rd(os.path.join(self.out, f"boot-{m}.out")).splitlines()[0]
            self.assertTrue(out.startswith(f"{self.img} {fw} --platform linux --media cdrom "), out)
            self.assertNotIn("--other-stick", out)

    def test_bad_usage(self):
        for args, modes in ((["--width", "0"], ("bios",)), (["--width", "x"], ("bios",)), ([], ("floppy",)),
                            (["--sha256", "abc"], ("bios",)), (["--nope", "1"], ("bios",))):
            self.assertEqual(self.run_modes(*args, modes=modes).returncode, 2, args)
        self.assertFalse(os.path.exists(self.log))

    def test_a_stop_stops_the_modes_and_removes_the_copy(self):
        ram = os.path.join(self.t, "ram")
        env = dict(os.environ, STUB=json.dumps({"bios": {"sleep": 30}, "uefi": {"sleep": 30}}), STUB_LOG=self.log)
        p = subprocess.Popen([BASH, os.path.join(self.s, "boot-modes.sh"), "--width", "2", "--ram", ram, "linux", self.img,
                              self.out, "bios", "uefi"], env=env, start_new_session=True)
        for _ in range(200):
            if os.path.exists(self.log) and rd(self.log).count("start") == 2:
                break
            time.sleep(0.05)
        p.send_signal(signal.SIGTERM)   # (the script alone, not its group)
        self.assertEqual(p.wait(30), 143)
        self.assertEqual(sorted(l for l in rd(self.log).splitlines() if l.startswith("term")), ["term bios", "term uefi"])
        self.assertEqual(os.listdir(ram), [])


class LanesSize(unittest.TestCase):
    """stick/img-lanes.sh's size(): D GiB of RAM disk for a platform's lane (img-speed.md §9), with a
    copy more of the test image for each of img-one.sh's 2-stick modes that run at once."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-lanes-size-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.here = os.path.join(self.t, "stick")
        self.i = os.path.join(self.t, "images")
        self.one = rd(os.path.join(WT, "stick", "img-one.sh"))
        wr(os.path.join(self.here, "img-one.sh"), self.one)
        # GNU stat's -Lc %s, wherever the test runs.
        self.path = os.path.join(self.t, "path")
        wr(os.path.join(self.path, "stat"), '#!/bin/sh\nfor a; do f=$a; done\nwc -c <"$f" | tr -d " "\n', 0o755)

    def size(self, p):
        fns = subprocess.run(["sed", "-n", "/^MEM=/p;/^WIDTH=/p;/^twostick() {/,/^}/p;/^modetmp() {/,/^}/p;/^size() {/,/^}/p",
                              os.path.join(WT, "stick", "img-lanes.sh")], capture_output=True, text=True, check=True).stdout
        self.assertIn("size() {", fns)
        r = subprocess.run([BASH, "-c", f'set -uo pipefail; HERE={self.here}; I={self.i}\n{fns}\nsize {p}'],
                           env=dict(os.environ, PATH=self.path + ":" + os.environ["PATH"]), capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def image(self, p, size):
        os.makedirs(os.path.join(self.i, p, "test"), exist_ok=True)
        with open(os.path.join(self.i, p, "test", "t.img"), "wb") as f:
            f.truncate(size)

    def modes(self, line):
        wr(os.path.join(self.here, "img-one.sh"), re.sub(r'(?m)^MODES_linux="[^"]*"', f'MODES_linux="{line}"', self.one))

    def test_the_round_tests_the_two_stick_modes(self):
        self.assertRegex(self.one, r'(?m)^MODES_linux="bios uefi uefi-secureboot cdrom uefi-2stick bios-2stick uefi-toram uefi-toram-repo uefi-backup-ram uefi-restore-ram-otherdisk bios-boot-env uefi-splash uefi-secureboot-splash bios-splash uefi-toram-splash bios-safe"$')
        self.assertRegex(self.one, r'(?m)^MODES_other="bios uefi"$')

    def test_two_stick_copies_on_the_current_numbers(self):
        self.image("linux", 1278279680)
        wr(os.path.join(self.i, "linux", "peak-kib"), "1021400\n")
        self.assertEqual(self.size("linux"), "9.6")      # 3 x 1.19 + 0.5 + 5.5 (uefi-restore-ram-otherdisk) = 9.57
        self.modes("bios uefi uefi-secureboot cdrom uefi-2stick bios-2stick uefi-toram uefi-toram-repo uefi-backup-ram")
        self.assertEqual(self.size("linux"), "4.1")      # 3 x 1.19 + 0.5 = 4.07; the peak's 1.32
        self.modes("bios uefi uefi-secureboot cdrom")
        self.assertEqual(self.size("linux"), "1.7")      # the image + 0.5, as before
        self.modes("bios uefi-2stick cdrom")
        self.assertEqual(self.size("linux"), "2.9")
        self.modes("uefi-2stick bios-2stick uefi-secureboot-2stick uefi")
        self.assertEqual(self.size("linux"), "4.1")      # two at once: WIDTH
        wr(os.path.join(self.i, "linux", "peak-kib"), str(4 << 20) + "\n")
        self.assertEqual(self.size("linux"), "4.7")      # a peak that measured them is larger

    def test_no_peak_and_no_image(self):
        self.assertEqual(self.size("linux"), "10.5")     # 1.6 GB counted: 3 x 1.49 + 0.5 + 5.5 = 10.47
        self.modes("bios uefi uefi-2stick bios-2stick")
        self.assertEqual(self.size("linux"), "5.0")      # 3 x 1.49 + 0.5 = 4.97
        self.modes("bios uefi-restore-ram-otherdisk")
        self.assertEqual(self.size("linux"), "6.0")      # no test image, no 2-stick mode: 0.5 + 5.5
        self.modes("bios uefi")
        self.assertEqual(self.size("linux"), "1.0")
        self.assertEqual(self.size("netbsd"), "6.0")
        self.image("netbsd", 400 << 20)
        self.assertEqual(self.size("netbsd"), "6.0")     # the BSDs have no 2-stick modes


class BootTestSignals(unittest.TestCase):
    """stick/boot-test.py itself, its QEMU a stub that sleeps: a TERM unwinds it and kills that
    QEMU; a HUP ignored on entry (nohup) stays ignored."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-i6-btsig-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        bin_ = os.path.join(self.t, "bin")
        os.makedirs(bin_)
        self.qpid = os.path.join(self.t, "qemu.pid")
        wr(os.path.join(bin_, "qemu-system-x86_64"), f"#!/bin/sh\necho $$ >{self.qpid}\nexec sleep 60\n", 0o755)
        self.img = os.path.join(self.t, "x.img")
        wr(self.img, "x")
        self.env = dict(os.environ, PATH=bin_ + os.pathsep + os.environ.get("PATH", ""))

    def start(self, ignore_hup=False):
        def pre():
            if ignore_hup:
                signal.signal(signal.SIGHUP, signal.SIG_IGN)
        p = subprocess.Popen([sys.executable, "-B", os.path.join(WT, "stick", "boot-test.py"), self.img, "bios",
                              "--platform", "linux", "--media", "cdrom", "--arch", "amd64",
                              "--log", os.path.join(self.t, "boot.log")],
                             env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True, preexec_fn=pre)
        self.addCleanup(lambda: p.poll() is None and (os.killpg(p.pid, signal.SIGKILL), p.wait()))
        for _ in range(200):
            if os.path.exists(self.qpid) and rd(self.qpid).strip():
                break
            time.sleep(0.05)
        time.sleep(0.2)
        return p, int(rd(self.qpid))

    def gone(self, pid):
        for _ in range(100):
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                return True
            time.sleep(0.05)
        return False

    def test_a_term_kills_its_qemu(self):
        p, q = self.start()
        p.send_signal(signal.SIGTERM)   # (boot-test.py alone, not its group)
        self.assertEqual(p.wait(30), 143)
        self.assertTrue(self.gone(q))

    def test_a_hup_ignored_on_entry_stays_ignored(self):
        p, q = self.start(ignore_hup=True)
        p.send_signal(signal.SIGHUP)
        time.sleep(0.5)
        self.assertIsNone(p.poll())
        p.send_signal(signal.SIGTERM)
        self.assertEqual(p.wait(30), 143)
        self.assertTrue(self.gone(q))


class BootPlan(unittest.TestCase):
    """img.boot_width and boot_reserve: the width from the host's ceiling (D8), the room for the copy."""

    def test_width_by_ceiling(self):
        self.assertEqual(img.boot_width((29.0, 23.2), 4), 4)    # a big host
        self.assertEqual(img.boot_width((29.0, 23.2), 2), 2)    # never more than the modes
        self.assertEqual(img.boot_width((9.0, 10.1), 4), 2)     # a small host
        self.assertEqual(img.boot_width((3.0, 6.0), 4), 1)      # choubox
        self.assertEqual(img.boot_width((3.0, 4.0), 4), 1)      # at least 1
        self.assertEqual(img.boot_width((9.0, 9.0), 4), 2)
        self.assertEqual(img.boot_width(None, 4), 1)            # not known

    def test_reserve(self):
        self.assertEqual(img.boot_reserve(1374389535, 4), (1.8, 18.0))   # Linux's 1.28 GB + 0.5, up to a tenth
        self.assertEqual(img.boot_reserve(536870912, 2), (1.0, 9.0))
        self.assertEqual(img.boot_reserve(None, 1), (2.0, 4.5))           # 1.6 GB, the largest
        # uefi-restore-ram-otherdisk's guest in the RAM disk (MODE_TMP_GIB); other modes add nothing.
        self.assertEqual(img.boot_reserve(1374389535, 2, ("bios", "uefi-restore-ram-otherdisk")), (7.3, 9.0))
        self.assertEqual(img.boot_reserve(1374389535, 2, ("bios", "uefi-backup-ram")), (1.8, 9.0))
        for ceil, n in (((29.0, 23.2), 4), ((9.0, 10.1), 4), ((3.0, 6.0), 4), ((9.0, 10.1), 2)):
            w = img.boot_width(ceil, n)
            self.assertLessEqual(img.boot_reserve(1374389535, w)[1], ceil[1], ceil)

    def test_the_runner_reserves_by_host(self):
        r = img.Runner.__new__(img.Runner)
        r.ctx = type("C", (), {"facts": {
            "chopin": {"preflight": {"ram": {"ceiling": [29.0, 23.2]}}, "images": {"linux": {"test": {"size": 1374389535}}}},
            "cage": {"preflight": {"ram": {"ceiling": [9.0, 10.1]}}, "images": {"netbsd": {"test": {"size": 536870912}}}},
            "choubox": {"preflight": {"ram": {"ceiling": [3.0, 6.0]}}}}})()
        r.sf = None
        r.modes = lambda plat: ("bios", "uefi", "uefi-secureboot", "cdrom") if plat == "linux" else ("bios", "uefi")
        self.assertEqual(r.boot_plan("linux", "chopin"), (4, (1.8, 18.0)))
        self.assertEqual(r.boot_plan("netbsd", "chopin"), (2, (2.0, 9.0)))
        self.assertEqual(r.boot_plan("netbsd", "cage"), (2, (1.0, 9.0)))
        self.assertEqual(r.boot_plan("linux", "choubox"), (1, (2.0, 4.5)))
        r.modes = lambda plat: ("bios", "uefi", "uefi-restore-ram-otherdisk")
        self.assertEqual(r.boot_plan("linux", "chopin"), (3, (7.3, 13.5)))
        # The spec's own list, through modes_of.
        r = img.Runner.__new__(img.Runner)
        r.ctx = type("C", (), {"facts": {"chopin": {"preflight": {"ram": {"ceiling": [29.0, 23.2]}},
                                                    "images": {"linux": {"test": {"size": 1374389535}}}}}})()
        r.sf = type("S", (), {"entry": lambda self, p: {"modes": json.load(open(os.path.join(T2, "img", "spec.json")))
                                                                  ["entries"][p]["modes"]}})()
        self.assertEqual(r.boot_plan("linux", "chopin"), (4, (7.3, 18.0)))
        self.assertEqual(img.modes_of(None, "linux"), img.DEFAULT_MODES)


class ImgBoot(unittest.TestCase):
    def test_no_arguments_prints_the_usage_line(self):
        r = subprocess.run([sys.executable, "-B", os.path.join(WT, "testvm", "holttest1d", "img-boot.py")], capture_output=True, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertTrue(r.stderr.startswith("Usage: img-boot.py LOG"), r.stderr)


class SshdSettings(unittest.TestCase):
    """stick/bsd/sshd_config.backotter, the lines every BSD, illumos and Haiku image's build.sh
    puts first in its sshd_config (sshd keeps the first value it reads)."""
    CONF = os.path.join(WT, "stick", "bsd", "sshd_config.backotter")
    BUILDS = ("freebsd", "dragonfly", "netbsd", "openbsd", "illumos", "haiku")

    def settings(self):
        with open(self.CONF, encoding="utf-8") as f:
            return [x.split(None, 1) for x in f.read().splitlines() if x.strip() and not x.lstrip().startswith("#")]

    def test_no_reverse_lookup_of_the_client(self):
        # FreeBSD's sshd defaults to UseDNS yes: a lost PTR answer for 10.0.2.2 held a
        # rescuer's login 5 s (choubox 2026-11-19).
        self.assertIn(["UseDNS", "no"], self.settings())

    def test_every_image_puts_the_lines_first(self):
        for plat in self.BUILDS:
            with open(os.path.join(WT, "stick", plat, "build.sh"), encoding="utf-8") as f:
                b = f.read()
            self.assertRegex(b, r"\{ cat \S*in/sshd_config\.backotter\"?; echo; cat \S*sshd_config\"?; \}", plat)

    def test_it_wins_over_a_stock_usedns_yes(self):
        sshd = "/usr/sbin/sshd" if os.access("/usr/sbin/sshd", os.X_OK) else shutil.which("sshd")
        if not sshd or not shutil.which("ssh-keygen"):
            self.skipTest("no sshd here")
        with tempfile.TemporaryDirectory() as t:
            hk, c = os.path.join(t, "hk"), os.path.join(t, "sshd_config")
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", hk], check=True, timeout=60)
            with open(self.CONF, encoding="utf-8") as f, open(c, "w", encoding="utf-8") as o:
                o.write(f.read() + "\nUseDNS yes\n")
            r = subprocess.run([sshd, "-T", "-f", c, "-h", hk], capture_output=True, text=True, timeout=60)
            if r.returncode != 0 and "usedns" not in r.stdout:
                self.skipTest("sshd -T can't run here: " + r.stderr.strip()[:200])
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("usedns no", r.stdout.lower().splitlines())


class Spec(unittest.TestCase):
    def test_the_seven(self):
        with open(os.path.join(T2, "img", "spec.json"), encoding="utf-8") as f:
            d = json.load(f)
        self.assertEqual(sorted(d["entries"]), sorted(tool_img.PLATFORMS))
        self.assertEqual(d["entries"]["linux"]["modes"], ["bios", "uefi", "uefi-secureboot", "cdrom", "uefi-toram", "uefi-toram-repo",
                                                          "uefi-backup-ram", "uefi-restore-ram-otherdisk", "bios-boot-env"])
        self.assertEqual(d["entries"]["netbsd"]["modes"], ["bios", "uefi"])
        self.assertEqual(d["soft"], ["qemu", "ovmf"])
        self.assertTrue(d["kinds"]["image"]["bins_from_image"])
        for x in d["kinds"]["image"]["harness"]:
            if "{plat}" not in x:
                self.assertTrue(os.path.exists(os.path.join(WT, x.lstrip("?"))), x)

    def test_it_resolves_the_images_binaries(self):
        from t2lib import keys
        src = keys.TreeSource(WT)
        specs = keys.Specs(src)
        base = {"bins": {"rustic-bko": "2" * 64, "bko-holt": "3" * 64}, "release": {"name": "x.img", "sha256": "4" * 64},
                "pin": {"sha256": "5" * 64, "current": True, "bins_stale": False}, "done_exit": 0}
        facts = {"host": "chopin", "versions": {"qemu": "Q", "ovmf": "O"},
                 "plumbing": {"shared:cmp-run.sh": "a" * 64, "shared:testvm/compare/iolog.sh": "b" * 64}}
        r = keys.resolve("img:haiku", src, dict(facts, images={"haiku": base}), specs)
        self.assertEqual(sorted(r.inputs["bin"]), ["haiku/bko-holt", "haiku/release-image", "haiku/rustic-bko", "haiku/test-image"])
        self.assertEqual(r.unknown, [])
        im = dict(base, bins=dict(base["bins"], **{"restic-bko": "1" * 64}))
        r = keys.resolve("img:netbsd", src, dict(facts, images={"netbsd": im}), specs)
        self.assertEqual(r.inputs["bin"]["netbsd/restic-bko"], "sha256:" + "1" * 64)
        self.assertEqual(r.inputs["bin"]["netbsd/test-image"], "sha256:" + "5" * 64)
        self.assertEqual(r.inputs["soft"], {"ovmf": "ver:O", "qemu": "ver:Q"})

    def test_linux_keys_the_toram_modes_checks(self):
        """L5 (docs/design/rescue-ram.md): uefi-toram and uefi-toram-repo's check scripts, and
        swapdisk-checks.sh (uefi's and theirs), are img:linux's harness, beside the kind's."""
        from t2lib import keys
        src = keys.TreeSource(WT)
        specs = keys.Specs(src)
        base = {"bins": {"restic-bko": "1" * 64, "rustic-bko": "2" * 64, "bko-holt": "3" * 64},
                "release": {"name": "x.img", "sha256": "4" * 64},
                "pin": {"sha256": "5" * 64, "current": True, "bins_stale": False}, "done_exit": 0}
        facts = {"host": "chopin", "versions": {"qemu": "Q", "ovmf": "O"}, "images": {"linux": base, "netbsd": base},
                 "plumbing": {"shared:cmp-run.sh": "a" * 64, "shared:testvm/compare/iolog.sh": "b" * 64}}
        own = ["stick/linux/" + n for n in ("swapdisk-checks.sh", "toram-checks.sh", "toram-pulled-checks.sh",
                                            "ramcopy-checks.sh", "toram-repo-checks.sh", "replug-checks.sh")]
        r = keys.resolve("img:linux", src, facts, specs)
        for f in own + ["stick/linux/checks.sh", "stick/boot-test.py", "testvm/test2/img/boot.sh"]:
            self.assertTrue(os.path.exists(os.path.join(WT, f)), f)
            self.assertIn(f, r.inputs["harness"])
        self.assertEqual(r.unknown, [])
        r = keys.resolve("img:netbsd", src, facts, specs)
        self.assertFalse([f for f in r.inputs["harness"] if "toram" in f or "swapdisk" in f])

    def test_flakes_start_empty(self):
        with open(os.path.join(T2, "img", "flakes.json"), encoding="utf-8") as f:
            self.assertEqual(json.load(f), [])


if __name__ == "__main__":
    unittest.main()
