"""HoltTest1's HT_VARIANT=rescue tools (docs/design/rescue-tui.md, RT14):
testvm/holttest1d/rescue-drive.py's flows, full screen and plain, driven against the fake
bko-holt's recorded restore (testvm/rescue/scenarios/app-rec-restore, as app-test.py's
test_restore_to_done) where a bko-rescue is built (rescue/target, or BKO_RESCUE_BIN);
its serial-line reader (raw bytes until the first escape after begin(), then screen.py);
config-part.py's partition tables (GPT and MBR) and its system.json; img-boot.py's relay
(a client gets the console's bytes and its own go to the console).  No host, no VM."""

import importlib.util
import os
import shlex
import shutil
import socket
import struct
import sys
import tempfile
import threading
import time
import types
import unittest
import uuid
from unittest import mock

WT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
HT = os.path.join(WT, "testvm", "holttest1d")
RESCUE = os.path.join(WT, "testvm", "rescue")
sys.path.insert(0, RESCUE)


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


rd = load("rescue_drive", os.path.join(HT, "rescue-drive.py"))
cp = load("config_part", os.path.join(HT, "config-part.py"))


def stale(binary, rescue):
    """BINARY (RESCUE/target/KIND/bko-rescue) is older than what it is built from: the sources that
    cargo lists beside it (bko-rescue.d: holt's json.rs too, not the unit tests' files, for which
    cargo build makes no new one), Cargo.toml and Cargo.lock.  So is one with no such list, or with
    another checkout's, or with a source that is gone."""
    try:
        with open(binary + ".d", encoding="utf-8") as f:
            srcs = [os.path.realpath(p) for p in shlex.split(f.readline().partition(": ")[2])]
        if os.path.realpath(os.path.join(rescue, "src", "main.rs")) not in srcs:
            return True
        srcs += [os.path.join(rescue, n) for n in ("Cargo.toml", "Cargo.lock")]
        return os.path.getmtime(binary) < max(map(os.path.getmtime, srcs))
    except FileNotFoundError:
        return True


def rescue_bin(rescue=os.path.join(WT, "rescue")):
    """(the bko-rescue to drive, None), or (None, why there is none)."""
    b = os.environ.get("BKO_RESCUE_BIN")
    if b:
        return b, None
    built = [p for p in (os.path.join(rescue, "target", kind, "bko-rescue") for kind in ("debug", "release")) if os.path.exists(p)]
    for p in built:
        if not stale(p, rescue):
            return p, None
    if built:
        return None, f"{built[0]} is older than its sources: run `cargo build` in rescue/ (`cargo clean` first if that builds nothing)"
    return None, "no bko-rescue built (rescue/target)"


def drain(d, secs=5):
    """The pty's output read until it is quiet, unread by the interpreter: after Restart the
    driver reads nothing back, and a process can't exit while its pty holds unread output
    (macOS waits for the drain)."""
    import select
    end = time.time() + secs
    while time.time() < end:
        r, _, _ = select.select([d.t.master], [], [], 0.5)
        if not r:
            return
        try:
            if not os.read(d.t.master, 65536):
                return
        except OSError:
            return


class Binary(unittest.TestCase):
    """Which built bko-rescue the flows drive: never one older than its sources."""

    def setUp(self):
        self.rescue = os.path.join(tempfile.mkdtemp(prefix="rd bin-"), "rescue")
        self.addCleanup(shutil.rmtree, os.path.dirname(self.rescue), True)
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("BKO_RESCUE_BIN", None)
        for n in ("src/main.rs", "src/tests.rs", "Cargo.toml", "Cargo.lock"):
            self.file(n, 100)

    def file(self, name, mtime, text=""):
        p = os.path.join(self.rescue, name)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        os.utime(p, (mtime, mtime))
        return p

    def build(self, kind, mtime):
        p = self.file(f"target/{kind}/bko-rescue", mtime)
        self.file(f"target/{kind}/bko-rescue.d", mtime, "%s: %s\n" % tuple(
            x.replace(" ", "\\ ") for x in (p, os.path.join(self.rescue, "src/main.rs"))))
        return p

    def test_a_fresh_one_debug_first(self):
        self.assertEqual(rescue_bin(self.rescue), (None, "no bko-rescue built (rescue/target)"))
        release = self.build("release", 300)
        self.assertEqual(rescue_bin(self.rescue), (release, None))
        debug = self.build("debug", 200)
        self.assertEqual(rescue_bin(self.rescue), (debug, None))
        self.file("src/tests.rs", 400)      # cargo build makes no new one for it
        self.assertEqual(rescue_bin(self.rescue), (debug, None))
        self.file("src/main.rs", 250)
        self.assertEqual(rescue_bin(self.rescue), (release, None))

    def test_a_stale_one_is_named(self):
        debug = self.build("debug", 200)
        for n in ("src/main.rs", "Cargo.toml", "Cargo.lock"):
            with self.subTest(n):
                self.file(n, 300)
                b, why = rescue_bin(self.rescue)
                self.assertIsNone(b)
                self.assertIn(debug, why)
                self.assertIn("`cargo build` in rescue/", why)
                self.file(n, 100)
        self.assertEqual(rescue_bin(self.rescue), (debug, None))
        os.unlink(debug + ".d")
        self.assertIsNone(rescue_bin(self.rescue)[0])
        os.environ["BKO_RESCUE_BIN"] = debug        # taken as given
        self.assertEqual(rescue_bin(self.rescue), (debug, None))


class Flows(unittest.TestCase):
    """The flows against the fake bko-holt's recorded restore of debian13-stack's disks."""

    def setUp(self):
        self.bin, why = rescue_bin()
        if not self.bin:
            self.skipTest(why)
        self.app = load("app_test", os.path.join(RESCUE, "app-test.py"))
        self.app.BIN = os.path.abspath(self.bin)
        self.app.FAILS.clear()

    def run_flow(self, ui, term, holt="app-rec-restore", rustic="lovelace", **more):
        r = self.app.Run("rd-%s-%s-%d" % (ui, term, time.monotonic_ns()), holt=holt, rustic=rustic, fake_mount=True, state=True, term=term)
        a = types.SimpleNamespace(hostname="lovelace", password=self.app.PASSWORD, passphrase="for md1",
                                  map_pairs=[("vda", "vdb"), ("vdb", "vdc")], timeout=60, **more)
        seen = []
        flow = rd.Flow(r.d, a, seen.append)
        try:
            r.d.wait("Which machine is this?")
            flow.full() if ui == "full" else flow.plain()
            flow.secrets_kept()
        finally:
            drain(r.d)
            r.d.close()
        return flow, r

    def test_full_screen_to_done(self):
        flow, r = self.run_flow("full", "vt220")
        self.assertIn("review confirmed", flow.steps)
        self.assertEqual(flow.steps[-2:], ["end", "done screen"])
        runs = [c for c in r.calls() if c.get("argv", [])[:1] == ["load"] and "--commit" in c["argv"]]
        self.assertEqual(len(runs), 1, [c.get("argv") for c in r.calls()])

    def test_full_screen_utf8_colour(self):
        flow, _ = self.run_flow("full", "xterm")
        self.assertEqual(flow.steps[-2:], ["end", "done screen"])

    def test_done_without_all_the_snapshots_isnt_done(self):
        """bko-rescue's other title begins as Done's does."""
        for ui, term in (("full", "xterm"), ("plain", "vt220")):
            with self.assertRaises(rd.Stop) as e:
                self.run_flow(ui, term, holt="app-rec-snapshots")
            self.assertIn("without all its snapshots", str(e.exception))

    def test_plain_to_done(self):
        flow, r = self.run_flow("plain", "vt220")
        self.assertTrue(r.d.plain)
        self.assertIn("passphrase", flow.steps)
        self.assertEqual(flow.steps[-1], "end")

    def test_a_rest_servers_login_is_typed_first(self):
        # --login-file (bko-backup.md, BB12): lovelace's backups on a REST server that wants a
        # login: the same recorded restore, bko-holt given --repo-file for --repo and
        # rustic-bko no address, with the login's own screen before the backup password's.
        tmp = tempfile.mkdtemp(prefix="rd-login-")
        self.addCleanup(shutil.rmtree, tmp, True)
        holt, rustic = os.path.join(tmp, "holt"), os.path.join(tmp, "rustic")
        shutil.copytree(os.path.join(RESCUE, "scenarios", "app-rec-restore"), holt)
        shutil.copytree(os.path.join(RESCUE, "rustic", "lovelace"), rustic)

        def edit(path, old, new):
            with open(path, encoding="utf-8") as f:
                t = f.read()
            if old in t:
                with open(path, "w", encoding="utf-8") as f:
                    f.write(t.replace(old, new))
        edit(os.path.join(holt, "02-stick", "stdout"), "sftp://nas.local/backotter/lovelace", "rest:http://bko@nas.local:8000/lovelace")
        for c in os.listdir(holt):
            if os.path.isfile(os.path.join(holt, c, "argv")):
                edit(os.path.join(holt, c, "argv"), "--repo\n", "--repo-file\n")
        for c in os.listdir(rustic):
            edit(os.path.join(rustic, c, "argv"), "--repository\nopendal:sftp\n", "")
        for ui in ("full", "plain"):
            with self.subTest(ui=ui):
                flow, r = self.run_flow(ui, "vt220", holt=holt, rustic=rustic, login="n/a s@fe")
                self.assertEqual(flow.steps[:4], ["machine", "login", "password", "snapshot"])
                self.assertIn("end", flow.steps)
                self.assertFalse([c for c in r.calls() for x in c.get("argv", []) if "s@fe" in x or "s%40fe" in x])

    def test_restart_to_go_on_presses_restart(self):
        # RT14 (Haiku): bko-holt stops after partitioning for a restart (app-rec-restart:
        # restart_needed, exit 6): Restart to go on, its Restart pressed; Restarted, not a Stop.
        for ui in ("full", "plain"):
            with self.subTest(ui=ui):
                with self.assertRaises(rd.Restarted):
                    self.run_flow(ui, "vt220", holt="app-rec-restart")

    def test_a_resume_needs_the_resume_offer(self):
        # --resume: a Resume offer is required before Review (the fake has none here).
        with self.assertRaises(rd.Stop) as e:
            self.run_flow("full", "vt220", resume=True)
        self.assertIn("no Resume offer", str(e.exception))

    def test_after_the_restart_review_must_be_go_ons(self):
        # --resume: Review after the restart must be Go on's (nothing erased, not from Make
        # partitions); a resumed pass that would erase or partition again stops (the review
        # of 602cbef6).  Before Resume nothing is asked of it.
        logs = []
        f = types.SimpleNamespace(resumed=True, log=logs.append)
        ok = 'Nothing is erased: the restore goes on from "Make filesystems".  Type the last six'
        rd.Flow.go_on_review(f, "Review\n" + ok)
        self.assertEqual(logs, ["review: Go on's, from Make filesystems"])
        for bad in ("These disks will be ERASED, then filled from the backup.",
                    'Nothing is erased: the restore goes on from "Make partitions".',
                    ok + "\n  1. vdb   12.9 GB   ERASED"):
            with self.subTest(bad=bad), self.assertRaises(rd.Stop):
                rd.Flow.go_on_review(f, bad)
        rd.Flow.go_on_review(types.SimpleNamespace(resumed=False, log=logs.append), "will be ERASED")

    def test_the_backup_disk_must_be_said_refused(self):
        # app-rec-restore's Disks says nothing of a vdz: --backup-disk vdz stops at Disks.
        with self.assertRaises(rd.Stop) as e:
            self.run_flow("full", "vt220", backup_disk="vdz")
        self.assertIn("the backup's disk vdz was never said to hold the backup", str(e.exception))

    def test_a_secret_on_the_console_stops_it(self):
        d = types.SimpleNamespace(out=b"... hunter2 ...", plain=True)
        a = types.SimpleNamespace(hostname="h", password="hunter2", passphrase="", map_pairs=[], timeout=1)
        with self.assertRaises(rd.Stop):
            rd.Flow(d, a, lambda s: None).secrets_kept()


class ByRow(unittest.TestCase):
    """rescue-drive.py's by_row: each --map pair onto the old disk whose row names its SRC."""

    PAIRS = [("vda", "vdb"), ("vdb", "vdc")]

    def rows(self, *names):
        return "".join("  \u2502 Old disk %d: %s, 21.5 GB, the system   \u2502\n  \u2502   -> (none)\n" % (k, n)
                       for k, n in enumerate(names, 1))

    def test_in_the_maps_order(self):
        self.assertEqual(rd.by_row(self.rows("vda", "vdb"), self.PAIRS), [(1, "vda", "vdb"), (2, "vdb", "vdc")])

    def test_another_order_follows_the_names(self):
        self.assertEqual(rd.by_row(self.rows("vdb", "/dev/vda"), self.PAIRS), [(1, "vdb", "vdc"), (2, "vda", "vdb")])

    def test_models_go_by_position(self):
        self.assertEqual(rd.by_row(self.rows("QEMU HARDDISK", "QEMU NVMe Ctrl"), self.PAIRS),
                         [(1, "vda", "vdb"), (2, "vdb", "vdc")])
        self.assertEqual(rd.by_row(self.rows("QEMU HARDDISK", "vda"), self.PAIRS), [(1, "vdb", "vdc"), (2, "vda", "vdb")])

    def test_a_disk_the_map_leaves_out_stops_it(self):
        with self.assertRaises(rd.Stop):
            rd.by_row(self.rows("vda", "vdb", "vdc"), self.PAIRS)
        with self.assertRaises(rd.Stop):
            rd.by_row(self.rows("vda"), self.PAIRS)

    def test_two_rows_of_one_name_stop_it(self):
        with self.assertRaises(rd.Stop):
            rd.by_row(self.rows("vda", "vda"), self.PAIRS)

    def test_plain_text(self):
        text = "Old disk 1: vdb, 21.5 GB, /home\n  Goes to: vdc, 21.5 GB\nOld disk 2: vda, 21.5 GB, the system\n  Goes to: (none)\n"
        self.assertEqual(rd.by_row(text, self.PAIRS), [(1, "vdb", "vdc"), (2, "vda", "vdb")])


class Sizes(unittest.TestCase):
    """rescue-drive.py's gb, which must say a size as bko-rescue's gb (app/plan.rs) and
    demo.rs's size do: checked against those functions' own Rust test values, read from the
    Rust sources, so a change there that this copy doesn't follow fails here."""

    def rust_cases(self):
        import re
        got = []
        for rel, fn in (("rescue/src/app/plan.rs", "gb"), ("rescue/src/demo.rs", "size")):
            with open(os.path.join(WT, rel)) as f:
                text = f.read()
            got += [(int(n.replace("_", "")), s) for n, s in
                    re.findall(r"assert_eq!\(%s\(([\d_]+)\), \"([^\"]+)\"\)" % fn, text)]
        return got

    def test_as_the_rust_tests_say(self):
        cases = self.rust_cases()
        self.assertGreaterEqual(len(cases), 9, cases)
        for n, want in cases:
            self.assertEqual(rd.gb(n), want, n)

    def test_the_harness_sizes(self):
        # A 16 GiB target (the BSD guests'), the illumos decoy 2 GiB more, MB below 1 GB.
        self.assertEqual(rd.gb(16 << 30), "17.2 GB")
        self.assertEqual(rd.gb(18 << 30), "19.3 GB")
        self.assertEqual(rd.gb(5_500_000), "5.50 MB")
        self.assertEqual(rd.gb(55_000_000), "55.0 MB")


# rescue/src/app/disks.rs one_disk_rows: a full-screen row "NAME (24 wide) SIZE (7)  SERIAL"
# after its radio button, in a box; a plain one "N) NAME, SIZE, SERIAL[: VERDICT]".
def full_chooser(*rows):
    return "".join("  | %s %-24s%7s  no serial            |\n  |       (empty)          |\n" % (b, n, s)
                   for b, n, s in rows)


def plain_chooser(*rows):
    return ("Old disk 1 of 1: where does it go?\n" +
            "".join("  %d) %s, %s, no serial%s\n" % (i, n, s, v) for i, (n, s, v) in enumerate(rows, 1)) +
            "Choose [1-%d, b]: " % len(rows))


class Pick(unittest.TestCase):
    """The chooser's answer for a target: by its name; by its --target-size only where it has
    one (illumos) and no row names it; never by size without one (the BSDs' decoy is the
    target's size)."""

    SIZES = {"c2t0d0": 16 << 30}

    def test_by_size_one_row(self):
        rows = [("1", "Virtio Block Device", "17.2 GB"), ("2", "Virtio Block Device", "19.3 GB")]
        self.assertEqual(rd.by_size(rows, "c2t0d0", self.SIZES), rows[0])

    def test_by_size_stops(self):
        same = [("1", "Virtio Block Device", "17.2 GB"), ("2", "Virtio Block Device", "17.2 GB")]
        for rows, sizes in ((same, self.SIZES), (same[:1], {}), ([("1", "x", "19.3 GB")], self.SIZES)):
            with self.assertRaises(rd.Stop):
                rd.by_size(rows, "c2t0d0", sizes)

    def test_full_rows(self):
        text = full_chooser(("(*)", "Virtio Block Device", "17.2 GB"), ("( )", "vtbd2", "19.3 GB"))
        self.assertEqual([r[1:] for r in rd.full_rows(text)],
                         [("Virtio Block Device", "17.2 GB"), ("vtbd2", "19.3 GB")])

    def test_full_by_name(self):
        text = full_chooser(("(*)", "vtbd2", "17.2 GB"), ("( )", "vtbd1", "17.2 GB"))
        row, what, note = rd.full_pick(text, "vtbd1", {"vtbd1": 16 << 30})
        self.assertIsNone(note)
        self.assertTrue(row.match("( ) vtbd1                    17.2 GB  no serial"))
        self.assertFalse(row.match("(*) vtbd2                    17.2 GB  no serial"))

    def test_full_a_row_not_drawn_yet_without_a_size_is_waited_for_by_name(self):
        # Only the decoy's row drawn, the target's still to come (the redraw's first reads): with
        # no --target-size the driver goes on by the name (focus_to), never by size to the decoy.
        text = full_chooser(("(*)", "vtbd2", "17.2 GB"))
        row, what, note = rd.full_pick(text, "vtbd1", {})
        self.assertIsNone(note)
        self.assertFalse(row.match("(*) vtbd2                    17.2 GB  no serial"))
        self.assertTrue(row.match("( ) vtbd1                    17.2 GB  no serial"))

    def test_full_by_size_where_no_row_names_it(self):
        text = full_chooser(("(*)", "Virtio Block Device", "19.3 GB"), ("( )", "Virtio Block Device", "17.2 GB"))
        row, what, note = rd.full_pick(text, "c2t0d0", self.SIZES)
        self.assertIn("by its size", note)
        self.assertTrue(row.match("( ) Virtio Block Device      17.2 GB  no serial"))
        self.assertFalse(row.match("(*) Virtio Block Device      19.3 GB  no serial"))

    def test_full_by_size_of_two_alike_stops(self):
        text = full_chooser(("(*)", "Virtio Block Device", "17.2 GB"), ("( )", "Virtio Block Device", "17.2 GB"))
        with self.assertRaises(rd.Stop):
            rd.full_pick(text, "c2t0d0", self.SIZES)

    def test_plain_by_name(self):
        text = plain_chooser(("vtbd2", "17.2 GB", ""), ("vtbd1", "17.2 GB", ""))
        self.assertEqual(rd.plain_pick(text, "vtbd1", {}), ("2", None))

    def test_plain_by_name_the_last_list(self):
        # A chooser shown again (back, then the disk again): its last list counts.
        text = plain_chooser(("vtbd1", "17.2 GB", "")) + "b\n" + plain_chooser(("vtbd2", "17.2 GB", ""), ("vtbd1", "17.2 GB", ""))
        self.assertEqual(rd.plain_pick(text, "vtbd1", {})[0], "2")

    def test_plain_by_size(self):
        text = plain_chooser(("Virtio Block Device", "17.2 GB", ""), ("Virtio Block Device", "19.3 GB", ": bigger"))
        n, note = rd.plain_pick(text, "c2t0d0", self.SIZES)
        self.assertEqual(n, "1")
        self.assertIn("by its size", note)

    def test_plain_no_name_and_no_size_stops(self):
        text = plain_chooser(("vtbd2", "17.2 GB", ""))
        with self.assertRaises(rd.Stop):
            rd.plain_pick(text, "vtbd1", {})


class Prompts(unittest.TestCase):
    def test_plain_review(self):
        for s in ("Choose [r, c, b]: ", "Choose [r, c, a, b]: "):
            self.assertTrue(rd.PLAIN_REVIEW.search(s), s)
        for s in ("Choose [1-2, b]: ", "Choose [r, b]: ", "Choose [r, c, a]: "):
            self.assertFalse(rd.PLAIN_REVIEW.search(s), s)

    def test_which_backup_waits_for_the_list(self):
        self.assertFalse(rd.FULL_NEWEST.search("  Which backup?\n  Reading backups\n"))
        self.assertFalse(rd.FULL_NEWEST.search("  ( ) 19 Dec 2026 02:41 UTC   newest\n"))
        self.assertTrue(rd.FULL_NEWEST.search("  | (*) 20 Dec 2026 02:41 UTC   4.5 GB   newest |\n"))


class PtyTraits(unittest.TestCase):
    """drive.py's allowances for 4.4BSD's ptys (macOS, the BSDs), found by trying this
    kernel's ptys (drive.pty_traits), not by the platform's name."""

    def setUp(self):
        import drive
        self.drive = drive

    def test_revokes_as_a_session_leader_found(self):
        import subprocess
        import termios
        t = self.drive.pty_traits()
        self.assertIsInstance(t.revokes, bool)
        # A second leader on a pty of its own does as the probe said; tty_attrs reads
        # the settings either way (the master's where the slave fd is dead).
        m, s = os.openpty()
        try:
            before = termios.tcgetattr(s)
            subprocess.run([sys.executable, "-c", "pass"], stdin=s, start_new_session=True,
                           preexec_fn=self.drive.controlling_tty, check=True)
            try:
                termios.tcgetattr(s)
                dead = False
            except termios.error:
                dead = True
            self.assertEqual(dead, t.revokes)
            self.assertEqual(self.drive.tty_attrs(s, m)[:3], before[:3])
        finally:
            os.close(m)
            os.close(s)
        if sys.platform.startswith("linux"):
            self.assertEqual((t.revokes, t.eof_echo), (False, b""))
        if sys.platform == "darwin" or "bsd" in sys.platform or "dragonfly" in sys.platform:
            self.assertEqual((t.revokes, t.eof_echo), (True, b"^D\x08\x08"))

    def test_plain_check_leaves_out_only_the_kernels_eof_echo(self):
        import screen
        old = self.drive._TRAITS
        self.addCleanup(setattr, self.drive, "_TRAITS", old)
        self.drive._TRAITS = self.drive.Traits(True, b"^D\x08\x08")
        c = self.drive.PlainCheck(screen.Rules("utf8"))
        c.feed(b"Choose: ^D\x08\x08\nbye\n")
        with self.assertRaises(screen.Fault):
            c.feed(b"a\x08")
        self.drive._TRAITS = self.drive.Traits(False, b"")
        with self.assertRaises(screen.Fault):
            self.drive.PlainCheck(screen.Rules("utf8")).feed(b"Choose: ^D\x08\x08\n")

    def test_the_fakes_find_a_python3_on_the_runs_path(self):
        import subprocess
        path = ":".join(self.drive.sys_path())
        self.assertEqual(path.split(":")[:2], ["/usr/bin", "/bin"])
        p = subprocess.run(["/usr/bin/env", "python3", "-c", "print(6 * 7)"], env={"PATH": path},
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((p.returncode, p.stdout), (0, "42\n"), p.stderr)


class SerialReader(unittest.TestCase):
    def test_raw_until_the_first_escape_then_the_screen(self):
        a, b = socket.socketpair()
        try:
            line = types.SimpleNamespace(master=b.fileno(), read=lambda secs: rd.Line.read(types.SimpleNamespace(s=b), secs),
                                         close=b.close)
            d = rd.Serial(line)
            a.sendall(b"root@backotter:~# ")
            d.expect_raw(rd.PROMPT, secs=2)
            d.begin({"size": "80x24", "lines": "ascii", "colour": "off", "caps": "sgr=joined cursor=hide clear=2J", "esc": "100ms"})
            a.sendall(b"exit\r\n\x1b[2J\x1b[1;2HWhich machine is this?")
            d.wait("Which machine is this?", secs=2)
            self.assertIn(b"exit", d.raw)
            self.assertTrue(d.started)
            self.assertEqual(d.screen.find("Which machine"), (1, 2))
        finally:
            a.close()

    def test_a_sequence_the_profile_never_sends_is_a_fault(self):
        a, b = socket.socketpair()
        try:
            line = types.SimpleNamespace(master=b.fileno(), read=lambda secs: rd.Line.read(types.SimpleNamespace(s=b), secs), close=b.close)
            d = rd.Serial(line)
            d.begin({"size": "80x24", "lines": "ascii", "colour": "off", "caps": "none", "esc": "100ms"})
            a.sendall(b"\x1b[38;5;1mX")
            with self.assertRaises(rd.screen.Fault):
                d.pump(0.5)
        finally:
            a.close()

    def test_the_plain_head_split_across_reads(self):
        # (dragonfly6, rt14n: at 9600 baud "BackOtter rescue (plain mode)" came in pieces, and the
        # screen got its \r)
        d = rd.Serial(types.SimpleNamespace(master=-1))
        d.begin({"size": "80x24", "lines": "ascii", "colour": "off", "caps": "sgr=joined cursor=hide clear=2J", "esc": "100ms"})
        d.take(b"\x1b[2J\x1b[1;2HWhich machine is this?")
        d.to_plain()
        stream = b"\x1b[0m\x1b[?25h\x1b[2J\x1b[HBackOtter rescue (plain mode)\r\nWhich machine is this?\r\n"
        for i in range(0, len(stream), 5):
            d.take(stream[i:i + 5])
        self.assertTrue(d.plain)
        self.assertIn(b"Which machine is this?\r\n", d.text)


def gpt_image(path, parts):
    """A small GPT image: PARTS [(type GUID text, first LBA, last LBA)]."""
    def gbytes(t):
        u = uuid.UUID(t)
        return u.bytes_le
    with open(path, "wb") as f:
        f.truncate(4 << 20)
        mbr = bytearray(512)
        mbr[446:462] = struct.pack("<B3sB3sII", 0, b"\0\0\0", 0xEE, b"\0\0\0", 1, 8191)
        mbr[510:512] = b"\x55\xaa"
        f.seek(0)
        f.write(mbr)
        hdr = bytearray(92)
        hdr[:8] = b"EFI PART"
        hdr[72:88] = struct.pack("<QII", 2, 128, 128)
        f.seek(512)
        f.write(hdr)
        table = bytearray(128 * 128)
        for i, (t, first, last) in enumerate(parts):
            e = gbytes(t) + uuid.uuid4().bytes + struct.pack("<QQ", first, last)
            table[i * 128:i * 128 + len(e)] = e
        f.seek(1024)
        f.write(table)


class ConfigPart(unittest.TestCase):
    def test_gpt_partitions_of_a_fat_type(self):
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "x.img")
            gpt_image(p, [(cp.GPT_ESP, 34, 2081), ("0FC63DAF-8483-4772-8E79-3D69D8477DE4", 2082, 4000),
                          (cp.GPT_BASIC_DATA, 4096, 8000)])
            with open(p, "rb") as f:
                got = cp.partitions(f)
        self.assertEqual(got, [(1, 34 * 512, 2048 * 512), (3, 4096 * 512, 3905 * 512)])

    def test_mbr_partitions_of_a_fat_id(self):
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "x.img")
            mbr = bytearray(512)
            mbr[446:462] = struct.pack("<B3sB3sII", 0x80, b"\0\0\0", 0xA5, b"\0\0\0", 63, 1000)
            mbr[462:478] = struct.pack("<B3sB3sII", 0, b"\0\0\0", 0x0C, b"\0\0\0", 2048, 500)
            mbr[478:494] = struct.pack("<B3sB3sII", 0, b"\0\0\0", 0x06, b"\0\0\0", 4096, 600)
            mbr[510:512] = b"\x55\xaa"
            with open(p, "wb") as f:
                f.write(mbr)
            with open(p, "rb") as f:
                got = cp.partitions(f)
        self.assertEqual(got, [(2, 2048 * 512, 500 * 512), (3, 4096 * 512, 600 * 512)])

    def test_system_json(self):
        with tempfile.TemporaryDirectory() as d:
            lay = os.path.join(d, "layout.json")
            with open(lay, "w") as f:
                f.write('{"os": {"id": "debian", "version_id": "13"}, "storage": {}}')
            a = types.SimpleNamespace(layout=lay, repo_url="/mnt/share/repo", hostname="chopin", repo_id="abcdef0123")
            doc = cp.system_doc(a, "5e1f0c2a-7b3d-4c8e-9a6f-0d2e4b7c9a13")
        self.assertEqual(doc["format"], "backotter-system")
        self.assertEqual(doc["machine"]["install_id"], "5e1f0c2a-7b3d-4c8e-9a6f-0d2e4b7c9a13")
        self.assertEqual(doc["machine"]["hostname"], "chopin")
        self.assertEqual(doc["backup"]["repository"], {"kind": "local", "url": "/mnt/share/repo"})
        self.assertEqual(doc["os"], {"id": "debian", "version_id": "13"})
        self.assertEqual(doc["layout"]["storage"], {})


class NotOffered(unittest.TestCase):
    def test_lines_joined(self):
        text = ("Old disk 1 of 1: where does it go?\r\n\r\nNo disk of this computer can take it.\r\n\r\n"
                "Not offered:   vtbd0, 17.2 GB: this stick, never a target\r\n"
                "Not offered:   vtbd1, 17.2 GB: holds the backup being restored, never a\r\ntarget\r\n"
                "Press Enter to go on: ")
        self.assertEqual(rd.not_offered(text), "vtbd0, 17.2 GB: this stick, never a target; "
                                              "vtbd1, 17.2 GB: holds the backup being restored, never a target")
        self.assertEqual(rd.not_offered("nothing"), "(no Not offered lines)")


class BackupDisk(unittest.TestCase):
    """--backup-disk's reading: the Not offered line that says a disk holds the backup, and a
    chooser's rows that offer it (rt16a's haiku6: scsi_2_3_0 offered)."""

    PLAIN = ("Not offered: scsi_2_0_0, 17.2 GB: this stick, never a target.\n"
             "Not offered: scsi_2_3_0, 25.8 GB: holds the backup being restored, never a\ntarget.\n"
             "  1) scsi_2_1_0, 17.2 GB, no serial   2) scsi_2_2_0, 17.2 GB, no serial\n  b) back\n")

    def test_said_refused(self):
        self.assertTrue(rd.backup_refused(self.PLAIN, "scsi_2_3_0"))
        self.assertFalse(rd.backup_refused(self.PLAIN, "scsi_2_0_0"))
        self.assertFalse(rd.backup_refused(self.PLAIN, "scsi_2_3"))
        full = ("| Not offered:  ld3, 17.2 GB: holds the backup being restored, never a     |\n"
                "|   target                                                                 |\n")
        self.assertTrue(rd.backup_refused(full, "ld3"))

    def test_offered(self):
        self.assertFalse(rd.offers(self.PLAIN, "scsi_2_3_0", True))
        self.assertTrue(rd.offers(self.PLAIN, "scsi_2_2_0", True))
        old = "  3) scsi_2_3_0, 25.8 GB, no serial: bigger   b) back\n"
        self.assertTrue(rd.offers(old, "scsi_2_3_0", True))
        self.assertTrue(rd.offers("  (*) scsi_2_3_0    25.8 GB\n", "scsi_2_3_0", False))
        self.assertFalse(rd.offers("  (*) scsi_2_3_00    25.8 GB\n", "scsi_2_3_0", False))

    def test_a_chooser_offering_it_stops_the_flow(self):
        d = types.SimpleNamespace(plain=True, out=b"")
        a = types.SimpleNamespace(hostname="h", password="p", passphrase="", map_pairs=[], timeout=1, backup_disk="scsi_2_3_0")
        f = rd.Flow(d, a, lambda s: None)
        with self.assertRaises(rd.Stop):
            f.backup_check("  3) scsi_2_3_0, 25.8 GB, no serial: bigger   b) back\n", True)
        f.backup_check(self.PLAIN, True)
        self.assertTrue(f.backup_said)
        f.backup_checked()


class Relay(unittest.TestCase):
    def test_a_client_gets_the_console(self):
        ib = load("img_boot", os.path.join(HT, "img-boot.py"))
        r_out, w_out = os.pipe()   # the console's output, as QEMU's stdout
        r_in, w_in = os.pipe()     # what is typed, as QEMU's stdin
        con = types.SimpleNamespace(proc=types.SimpleNamespace(stdout=os.fdopen(r_out, "rb", 0), stdin=os.fdopen(w_in, "wb")),
                                    log=open(os.devnull, "wb"), buf=b"old")
        a, b = socket.socketpair()
        t = threading.Thread(target=ib.relay, args=(con, b), daemon=True)
        t.start()
        os.write(w_out, b"console bytes")
        a.settimeout(5)
        self.assertEqual(a.recv(100), b"console bytes")
        a.sendall(b"typed")
        self.assertEqual(os.read(r_in, 100), b"typed")
        self.assertEqual(con.buf, b"")
        a.close()
        t.join(5)
        self.assertFalse(t.is_alive())
        os.close(w_out)
        os.close(r_in)


if __name__ == "__main__":
    unittest.main()
