"""The rescue stick's low-RAM mode (docs/design/boot-menu.md, "Other Options and the
low-RAM entries", LR2, and "Automatic low-RAM mode"): make-img.sh's copy_live_to patch
(the top entries' bko.lowmem=auto: no RAM copy under 3.0 GiB of MemTotal, and the mark
/run/backotter-lowmem), bko-stick-lib's lowmem_mode and lowmem_cap (the archiver's thread
cap and the run's CPU pinning on a low-RAM boot: bko.lowmem or the mark), lowmem-zram
(zram0 about all of RAM then), the console's low-RAM lines (no hint, nothing waits), and
checks.sh's zram0 check.

Each function runs alone in bash with /proc and /sys swapped for files of the test's
own; taskset is a fake that logs its arguments.  Nothing here touches a CPU mask, a
zram device or a disk.  Runs anywhere with bash (3.2 too) and python3."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
LAYER = REPO / "stick" / "layer"
BIN = LAYER / "usr" / "local" / "bin"
LIB = BIN / "bko-stick-lib"
BACKUP = BIN / "bko-stick-backup"
RESTORE = BIN / "bko-stick-restore"
CONSOLE = LAYER / "usr" / "lib" / "backotter" / "console"
LOWMEM_ZRAM = LAYER / "usr" / "lib" / "backotter" / "lowmem-zram"
ZRAM_DROPIN = LAYER / "etc" / "systemd" / "system" / "systemd-zram-setup@zram0.service.d" / "60-backotter-lowmem.conf"
ZRAM_CONF = LAYER / "etc" / "systemd" / "zram-generator.conf"
CHECKS = REPO / "stick" / "linux" / "checks.sh"
BUILD = REPO / "stick" / "build-backotter-layer.sh"
MAKE_IMG = REPO / "stick" / "make-img.sh"
MARK = "/run/backotter-lowmem"
EDGE_KIB = 3145728
BASH = shutil.which("bash")
SH = shutil.which("sh")

GIB_KIB = 1024 * 1024
# The edge's two sides on real PCs (the user, 2026-12-15): a 3 GiB PC reports about 2.7-2.85 GiB
# of MemTotal (low-RAM mode); a 4 GiB PC, even with 512 MiB taken by integrated graphics, about
# 3.4 GiB (run from RAM).
THREE_GIB_PC_KIB = 2936013          # 2.8 GiB (rounded up: the console reads 2.8)
FOUR_GIB_PC_KIB = 3565158           # 3.4 GiB


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


def assignment(text, name):
    m = re.search(rf"^{name}=.*$", text, re.M)
    assert m, f"no {name}="
    return m.group(0)


class Tmp(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-lowmem-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()

    def cmdline(self, text):
        (self.t / "cmdline").write_text(text + "\n")


@unittest.skipUnless(BASH, "needs bash")
class LowmemCap(Tmp):
    """bko-stick-lib's cmdline_has, first_cpus and lowmem_cap."""

    def setUp(self):
        super().setUp()
        exe(self.t / "bin" / "taskset", f'#!/bin/sh\necho "$@" >>"{self.t}/taskset"\nexit ${{FAKE_TASKSET_RC:-0}}\n')
        self.status("0-7")
        (self.t / "disksize").write_text(str(2 * 1024 ** 3) + "\n")

    def status(self, cpus):
        (self.t / "status").write_text(f"Name:\tbash\nCpus_allowed:\tff\nCpus_allowed_list:\t{cpus}\nMems_allowed_list:\t0\n")

    def lib(self):
        t = LIB.read_text()
        body = "\n".join([assignment(t, "LOWMEM_ARG")] +
                         [function(t, n) for n in ("cmdline_has", "first_cpus", "lowmem_mode", "lowmem_cap")])
        return (body.replace("/proc/cmdline", str(self.t / "cmdline")).replace(MARK, str(self.t / "mark"))
                .replace("/proc/self/status", str(self.t / "status"))
                .replace("/sys/block/zram0/disksize", str(self.t / "disksize")))

    def run_bash(self, snippet, env=None):
        e = {k: v for k, v in os.environ.items()
             if k not in ("BKO_ARCHIVER_THREADS", "GOMAXPROCS", "RAYON_NUM_THREADS")}
        e.update(env or {})
        script = f'export PATH="{self.t}/bin:$PATH"\nsay() {{ echo "SAY $*"; }}\n{self.lib()}\n{snippet}\n'
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30, env=e)

    def taskset_calls(self):
        p = self.t / "taskset"
        return p.read_text().splitlines() if p.exists() else []

    def test_cmdline_has_whole_words_only(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz boot=casper bko.lowmem quiet")
        r = self.run_bash("cmdline_has bko.lowmem && echo yes; cmdline_has bko.low || echo no; cmdline_has quiet && echo q")
        self.assertEqual(r.stdout.split(), ["yes", "no", "q"])
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz bko.lowmemx xbko.lowmem bko.lowmem=1")
        r = self.run_bash("cmdline_has bko.lowmem || echo no")
        self.assertEqual(r.stdout.split(), ["no"])

    def test_first_cpus(self):
        cases = [("0-7", "0,1", 0), ("3,5-9", "3,5", 0), ("0-1", "", 2), ("0", "", 2), ("2,4", "", 2),
                 ("0-3", "0,1", 0), ("", "", 1), ("x", "", 1), ("3-1", "", 1)]
        for cpus, out, rc in cases:
            with self.subTest(cpus=cpus):
                self.status(cpus)
                r = self.run_bash("first_cpus 2; echo rc=$?")
                self.assertEqual(r.stdout.split(), ([out] if out else []) + [f"rc={rc}"])
        self.status("0-63")
        r = self.run_bash("first_cpus 1; first_cpus 4")
        self.assertEqual(r.stdout.split(), ["0", "0,1,2,3"])
        (self.t / "status").unlink()
        r = self.run_bash("first_cpus 2; echo rc=$?")
        self.assertEqual(r.stdout.split(), ["rc=1"])
        self.assertEqual(r.stderr, "")

    def show(self):
        return 'lowmem_cap; echo "LOWMEM=$LOWMEM T=${BKO_ARCHIVER_THREADS-unset} G=${GOMAXPROCS-unset} R=${RAYON_NUM_THREADS-unset} PID=$$"'

    def test_no_lowmem_no_cap(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.restore")
        r = self.run_bash("LOWMEM=no\n" + self.show())
        self.assertIn("LOWMEM=no T=unset G=unset R=unset", r.stdout)
        self.assertNotIn("SAY", r.stdout)
        self.assertEqual(self.taskset_calls(), [])

    def test_lowmem_caps_at_two_and_pins_the_run(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz bko.lowmem bko.restore")
        r = self.run_bash("LOWMEM_THREADS=2 LOWMEM=no\n" + self.show())
        self.assertEqual(r.returncode, 0, r.stderr)
        m = re.search(r"LOWMEM=yes T=2 G=2 R=2 PID=(\d+)", r.stdout)
        self.assertTrue(m, r.stdout)
        self.assertEqual(self.taskset_calls(), [f"-p -c 0,1 {m.group(1)}"])
        self.assertIn("SAY low-RAM mode (bko.lowmem): the archiver runs with 2 thread(s) "
                      "(BKO_ARCHIVER_THREADS, GOMAXPROCS, RAYON_NUM_THREADS), this run pinned to CPU(s) 0,1; zram0 2048 MiB",
                      r.stdout)

    def test_the_lib_chooses_two(self):
        self.assertIn(f"LOWMEM_ARG=bko.lowmem LOWMEM_MARK={MARK} LOWMEM_THREADS=2 LOWMEM=no", LIB.read_text())

    def test_lowmem_mode(self):
        for cmdline, mark, out, rc in (("toram bko.lowmem=auto bko.restore", False, "", 1),
                                       ("toram bko.lowmem=auto bko.restore", True, "automatic: under 3.0 GiB of RAM", 0),
                                       ("bko.lowmem bko.restore", False, "bko.lowmem", 0),
                                       ("bko.lowmem bko.restore", True, "bko.lowmem", 0),
                                       ("bko.restore", False, "", 1)):
            with self.subTest(cmdline=cmdline, mark=mark):
                self.cmdline(cmdline)
                if mark:
                    (self.t / "mark").write_text("2000000\n")
                elif (self.t / "mark").exists():
                    (self.t / "mark").unlink()
                r = self.run_bash("lowmem_mode; echo rc=$?")
                self.assertEqual(r.stdout, (out + "\n" if out else "") + f"rc={rc}\n")

    def test_the_automatic_mode_caps_too(self):
        # The top entries on a PC under 3.0 GiB: the initrd's mark, no bko.lowmem.
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore")
        (self.t / "mark").write_text("1980000\n")
        r = self.run_bash("LOWMEM_THREADS=2 LOWMEM=no\n" + self.show())
        self.assertEqual(r.returncode, 0, r.stderr)
        m = re.search(r"LOWMEM=yes T=2 G=2 R=2 PID=(\d+)", r.stdout)
        self.assertTrue(m, r.stdout)
        self.assertEqual(self.taskset_calls(), [f"-p -c 0,1 {m.group(1)}"])
        self.assertIn("SAY low-RAM mode (automatic: under 3.0 GiB of RAM): the archiver runs with 2 thread(s) ",
                      r.stdout)
        # bko.lowmem=auto without the mark (a PC with 3.0 GiB or more, run from RAM): no cap.
        (self.t / "mark").unlink()
        (self.t / "taskset").unlink()
        r = self.run_bash("LOWMEM=no\n" + self.show())
        self.assertIn("LOWMEM=no T=unset G=unset R=unset", r.stdout)
        self.assertEqual(self.taskset_calls(), [])

    def test_few_cpus_nothing_to_pin(self):
        self.cmdline("bko.lowmem")
        self.status("0-1")
        r = self.run_bash("LOWMEM_THREADS=2\n" + self.show())
        self.assertIn("LOWMEM=yes T=2 G=2 R=2", r.stdout)
        self.assertIn("this run it has no more than 2 CPU(s), so nothing to pin", r.stdout)
        self.assertEqual(self.taskset_calls(), [])

    def test_taskset_failing_keeps_the_variables(self):
        self.cmdline("bko.lowmem")
        r = self.run_bash("LOWMEM_THREADS=2\n" + self.show(), env={"FAKE_TASKSET_RC": "1"})
        self.assertIn("LOWMEM=yes T=2 G=2 R=2", r.stdout)
        self.assertIn("taskset failed, so not pinned: the variables only", r.stdout)

    def test_unreadable_cpus_keep_the_variables(self):
        self.cmdline("bko.lowmem")
        (self.t / "status").unlink()
        (self.t / "disksize").unlink()
        r = self.run_bash("LOWMEM_THREADS=2\n" + self.show())
        self.assertIn("LOWMEM=yes T=2 G=2 R=2", r.stdout)
        self.assertIn("its CPUs unreadable, so not pinned: the variables only\n", r.stdout)
        self.assertEqual(self.taskset_calls(), [])

    def test_the_environments_cap_wins(self):
        self.cmdline("bko.lowmem")
        r = self.run_bash("LOWMEM_THREADS=2\n" + self.show(), env={"BKO_ARCHIVER_THREADS": "4"})
        self.assertIn("T=4 G=4 R=4", r.stdout)
        self.assertEqual(self.taskset_calls()[0].split()[:3], ["-p", "-c", "0,1,2,3"])

    def test_the_environments_zero_means_no_cap(self):
        self.cmdline("bko.lowmem")
        r = self.run_bash("LOWMEM_THREADS=2\n" + self.show(), env={"BKO_ARCHIVER_THREADS": "0"})
        self.assertIn("LOWMEM=yes T=0 G=unset R=unset", r.stdout)
        self.assertIn("BKO_ARCHIVER_THREADS=0 in the environment, so no thread cap", r.stdout)
        self.assertEqual(self.taskset_calls(), [])

    def test_a_bad_environment_value_takes_the_default(self):
        self.cmdline("bko.lowmem")
        for bad in ("x", "-1", "1025", "02", "99999"):
            with self.subTest(bad=bad):
                r = self.run_bash("LOWMEM_THREADS=2\n" + self.show(), env={"BKO_ARCHIVER_THREADS": bad})
                self.assertIn("T=2 G=2 R=2", r.stdout)
                self.assertIn(f"BKO_ARCHIVER_THREADS={bad} in the environment isn't a number from 1 to 1024: 2 instead",
                              r.stdout)


class LowmemCapCalled(unittest.TestCase):
    """bko-stick-backup and bko-stick-restore cap themselves once their log is open,
    before any archiver runs."""

    def check(self, path, first_archiver):
        t = path.read_text()
        i = t.index("\nlowmem_cap\n")
        self.assertEqual(t.count("\nlowmem_cap\n"), 1)
        self.assertLess(t.index("\nLOG=$WORK/run.log\n"), i)
        self.assertLess(t.index("\ntrap finish EXIT\n"), i)
        self.assertLess(i, t.index('step "the tools"'))
        self.assertLess(i, t.index(first_archiver))

    def test_backup(self):
        self.check(BACKUP, '"$BIN/rustic-bko" backup --help')

    def test_restore(self):
        self.check(RESTORE, 'step "the password"')
        self.assertLess(RESTORE.read_text().index("\nlowmem_cap\n"), RESTORE.read_text().index('LOAD=("$BIN/bko-holt" load'))


@unittest.skipUnless(SH, "needs sh")
class LowmemZram(Tmp):
    """lowmem-zram, the drop-in that runs it, and zram-generator's main file."""

    def run_it(self, cmdline, mark=False):
        self.cmdline(cmdline)
        d = self.t / "conf.d"
        shutil.rmtree(d, ignore_errors=True)
        m = self.t / "mark"
        if mark:
            m.write_text("1980000\n")
        elif m.exists():
            m.unlink()
        r = subprocess.run([SH, str(LOWMEM_ZRAM), str(self.t / "cmdline"), str(d), str(m)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return d

    def test_the_automatic_mode_writes_the_drop_in(self):
        # The top entries on a PC under 3.0 GiB: the initrd's mark, no bko.lowmem.
        d = self.run_it("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore", mark=True)
        lines = [ln for ln in (d / "90-backotter-lowmem.conf").read_text().splitlines() if not ln.startswith("#")]
        self.assertEqual(lines, ["[zram0]", "zram-size = min(ram, 8192)"])
        # bko.lowmem=auto without the mark (copied to RAM): half, as ever.
        self.assertFalse(self.run_it("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore").exists())

    def test_lowmem_writes_the_drop_in(self):
        d = self.run_it("BOOT_IMAGE=/casper/vmlinuz bko.lowmem bko.restore")
        self.assertEqual(sorted(os.listdir(d)), ["90-backotter-lowmem.conf"])
        lines = [ln for ln in (d / "90-backotter-lowmem.conf").read_text().splitlines() if not ln.startswith("#")]
        # zram-size only: the algorithm and priority stay the main file's.
        self.assertEqual(lines, ["[zram0]", "zram-size = min(ram, 8192)"])

    def test_other_boots_write_nothing(self):
        for c in ("BOOT_IMAGE=/casper/vmlinuz toram bko.restore", "bko.lowmemx", "xbko.lowmem", "bko.lowmem=0",
                  "toram bko.lowmem=auto", "*"):
            with self.subTest(cmdline=c):
                d = self.run_it(c)
                self.assertFalse(d.exists())

    def test_the_default_paths(self):
        t = LOWMEM_ZRAM.read_text()
        self.assertTrue(t.startswith("#!/bin/sh\n"))
        self.assertIn("cmdline=${1:-/proc/cmdline}", t)
        # A drop-in in /run's conf.d: merged over /etc's main file key by key.  A main file
        # in /run would replace /etc's whole (zram-generator reads the first of /run, /etc).
        self.assertIn("dir=${2:-/run/systemd/zram-generator.conf.d}", t)
        self.assertIn(f"mark=${{3:-{MARK}}}", t)
        self.assertTrue(os.access(LOWMEM_ZRAM, os.X_OK), "lowmem-zram must be executable (the layer installs it 755)")

    def test_the_setup_unit_runs_it_first_and_ignores_a_failure(self):
        lines = ZRAM_DROPIN.read_text().splitlines()
        self.assertIn("[Service]", lines)
        self.assertIn("ExecStartPre=-/usr/lib/backotter/lowmem-zram", lines)
        self.assertIn("grep -qx 'ExecStartPre=-/usr/lib/backotter/lowmem-zram'", BUILD.read_text())
        self.assertIn("in_root sh -n /usr/lib/backotter/lowmem-zram", BUILD.read_text())

    def test_the_main_file_keeps_half(self):
        self.assertIn("zram-size = min(ram / 2, 8192)\n", ZRAM_CONF.read_text())


@unittest.skipUnless(BASH, "needs bash")
class Console(Tmp):
    """The console's low-RAM lines: the automatic mode's (the initrd's mark), bko.lowmem's, and
    no hint: nothing waits for a key."""

    def meminfo(self, kib):
        (self.t / "meminfo").write_text(f"MemTotal:       {kib} kB\nMemFree:         1000 kB\nMemAvailable:    9999999 kB\n")

    def run_console(self, call, stdin="", cdrom_fs="iso9660", mark=False):
        exe(self.t / "bin" / "findmnt", f"#!/bin/sh\n[ -n '{cdrom_fs}' ] && echo '{cdrom_fs}'\n")
        m = self.t / "mark"
        if mark:
            m.write_text("1980000\n")
        elif m.exists():
            m.unlink()
        c = CONSOLE.read_text()
        body = "\n".join([assignment(c, "LOWMEM_ARG"), assignment(c, "LOWMEM_MARK"), function(c, "ram_line")])
        body = (body.replace("/proc/cmdline", str(self.t / "cmdline")).replace("/proc/meminfo", str(self.t / "meminfo"))
                .replace(MARK, str(m)))
        return subprocess.run([BASH, "-c", f'export PATH="{self.t}/bin:$PATH"\n{body}\n{call}'],
                              input=stdin, capture_output=True, text=True, timeout=30)

    AUTO = "This PC has {n} of RAM: running from this stick in low-RAM mode; leave it plugged in{until}\n"

    def test_the_automatic_line(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore")
        self.meminfo(2 * GIB_KIB - 200 * 1024)     # a 2 GiB PC: MemTotal a little under
        self.assertEqual(self.run_console("ram_line restore", mark=True).stdout,
                         self.AUTO.format(n="1.8 GiB", until=" until the restore ends."))
        self.assertEqual(self.run_console("ram_line backup", mark=True).stdout,
                         self.AUTO.format(n="1.8 GiB", until=" until the backup ends."))
        self.assertEqual(self.run_console("ram_line", mark=True).stdout, self.AUTO.format(n="1.8 GiB", until="."))
        # Just under the edge never reads "3.0"; an unreadable MemTotal says "under 3.0 GiB".
        self.meminfo(EDGE_KIB - 1)
        self.assertIn("This PC has 2.9 GiB of RAM:", self.run_console("ram_line restore", mark=True).stdout)
        # A real 3 GiB PC: MemTotal about 2.8 GiB (the user, 2026-12-15).
        self.meminfo(THREE_GIB_PC_KIB)
        self.assertIn("This PC has 2.8 GiB of RAM:", self.run_console("ram_line restore", mark=True).stdout)
        (self.t / "meminfo").unlink()
        self.assertEqual(self.run_console("ram_line restore", mark=True).stdout,
                         self.AUTO.format(n="under 3.0 GiB", until=" until the restore ends."))

    def test_without_the_mark_the_toram_lines(self):
        # bko.lowmem=auto on a PC with 3.0 GiB or more: copied, or casper's own fall-back.
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore")
        self.meminfo(FOUR_GIB_PC_KIB)
        self.assertEqual(self.run_console("ram_line restore", cdrom_fs="tmpfs").stdout,
                         "Running from RAM: you may unplug the stick once it says so\n")
        self.assertEqual(self.run_console("ram_line restore").stdout,
                         "Not enough RAM to copy the stick: running from it; leave it plugged in\n")

    def test_the_forced_line(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz bko.lowmem bko.restore")
        self.assertEqual(self.run_console("ram_line restore").stdout,
                         "Low-RAM mode: running from this stick; leave it plugged in until the restore ends.\n")
        self.assertEqual(self.run_console("ram_line backup").stdout,
                         "Low-RAM mode: running from this stick; leave it plugged in until the backup ends.\n")
        self.assertEqual(self.run_console("ram_line").stdout,
                         "Low-RAM mode: running from this stick; leave it plugged in.\n")
        # bko.lowmem wins over the mark: the same line.
        self.assertEqual(self.run_console("ram_line", mark=True).stdout,
                         "Low-RAM mode: running from this stick; leave it plugged in.\n")
        # Copied to RAM after all: the RAM line is the true one.
        self.assertEqual(self.run_console("ram_line restore", cdrom_fs="tmpfs").stdout,
                         "Running from RAM: you may unplug the stick once it says so\n")

    def test_the_toram_lines_are_unchanged(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.restore")
        self.assertEqual(self.run_console("ram_line restore", cdrom_fs="tmpfs").stdout,
                         "Running from RAM: you may unplug the stick once it says so\n")
        self.assertEqual(self.run_console("ram_line restore").stdout,
                         "Not enough RAM to copy the stick: running from it; leave it plugged in\n")
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz bko.restore")
        self.assertEqual(self.run_console("ram_line restore").stdout, "")

    def test_no_hint_nothing_waits(self):
        # The hint (LR4: "Reboot and choose ...", Enter to try anyway) is gone: the runs start
        # straight after the line.
        c = CONSOLE.read_text()
        self.assertNotIn("low_ram_hint", c)
        self.assertNotIn("MIN_RAM_KIB", c)
        self.assertNotIn("(low RAM)", c)
        rb = function(c, "run_backup")
        self.assertIn('ram=$(ram_line backup)\n    [[ -z $ram ]] || echo "$ram"\n    echo\n    "$BACKUP"\n', rb)
        rr = function(c, "run_restore")
        self.assertIn('ram=$(ram_line restore)\n    [[ -z $ram ]] || echo "$ram"\n    echo\n    "$RESTORE" "${args[@]}"\n', rr)


@unittest.skipUnless(SH, "needs sh")
class InitrdAuto(Tmp):
    """make-img.sh's copy_live_to patch (ours_size, the RAM branch): with bko.lowmem=auto on a
    PC under 3.0 GiB of MemTotal no copy (return 1, casper's fall-back) and the mark; with
    bko.lowmem no copy and no mark; else the copy's size as before.  Run in sh with cat and awk of the test's own."""

    def ours_size(self):
        m = re.search(r"^    IFS= read -r -d '' ours_size <<'EOF' \|\| true\n(.*?)^EOF\n", MAKE_IMG.read_text(), re.S | re.M)
        self.assertTrue(m, "no ours_size in make-img.sh")
        return m.group(1)

    def run_it(self, cmdline, kib):
        mark = self.t / "mark"
        if mark.exists():
            mark.unlink()
        body = self.ours_size().replace(MARK, str(mark))
        stubs = (f'cat() {{ case "$1" in /proc/cmdline) echo "{cmdline}" ;; *) command cat "$@" ;; esac; }}\n'
                 f'awk() {{ case "$*" in *MemTotal*) echo "{kib}" ;; *) command awk "$@" ;; esac; }}\n'
                 'du() { echo "1000 x"; }\nfs_size() { echo 999; }\nlog_warning_msg() { echo "WARN $*"; }\n'
                 'LIVE_MEDIA_PATH=casper\n')
        script = stubs + "f() {\n    copytodev=ram\n    copyfrom=/x\n" + body + '    echo "size=$size"\n}\nf; echo "rc=$?"\n'
        r = subprocess.run([SH, "-c", script], capture_output=True, text=True, timeout=30)
        return r.stdout, mark.read_text() if mark.exists() else None

    def test_under_the_edge_no_copy_and_the_mark(self):
        out, mark = self.run_it("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore", EDGE_KIB - 1)
        self.assertIn(f"WARN BackOtter: {EDGE_KIB - 1}k of RAM, under 3.0 GiB: low-RAM mode, running from the stick "
                      "(no copy to RAM)", out)
        self.assertTrue(out.endswith("rc=1\n"), out)
        self.assertNotIn("size=", out)
        self.assertEqual(mark, f"{EDGE_KIB - 1}\n")

    def test_a_3_gib_pc_no_copy(self):
        out, mark = self.run_it("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore", THREE_GIB_PC_KIB)
        self.assertIn(f"WARN BackOtter: {THREE_GIB_PC_KIB}k of RAM, under 3.0 GiB: low-RAM mode", out)
        self.assertTrue(out.endswith("rc=1\n"), out)
        self.assertEqual(mark, f"{THREE_GIB_PC_KIB}\n")

    def test_at_the_edge_or_without_auto_the_copy(self):
        for cmdline, kib in (("toram bko.lowmem=auto bko.restore", EDGE_KIB),
                             ("toram bko.lowmem=auto bko.restore", FOUR_GIB_PC_KIB),   # 4 GiB, 512 MiB stolen
                             ("toram bko.lowmem=auto bko.restore", 16 * GIB_KIB),
                             ("toram bko.restore", GIB_KIB),                 # Other Options > run from RAM
                             ("toram bko.lowmem=autox", GIB_KIB),
                             ("toram bko.lowmem=auto", "x")):                 # MemTotal unreadable
            with self.subTest(cmdline=cmdline, kib=kib):
                out, mark = self.run_it(cmdline, kib)
                self.assertEqual(out, "size=1050\nrc=0\n")   # du's 1000 and 5%
                self.assertIsNone(mark)

    def test_bko_lowmem_never_copies_and_leaves_no_mark(self):
        # bko.lowmem itself (GRUB's e on a top entry, scripts) means from the stick (LR2), whatever
        # the RAM and beside toram or bko.lowmem=auto, in either order: no copy, no mark (the
        # system reads the argument).
        for cmdline, kib in (("toram bko.lowmem bko.restore", GIB_KIB),
                             ("toram bko.lowmem bko.restore", 16 * GIB_KIB),
                             ("toram bko.lowmem=auto bko.restore bko.lowmem", 16 * GIB_KIB),
                             ("bko.lowmem toram bko.lowmem=auto bko.restore", EDGE_KIB - 1)):
            with self.subTest(cmdline=cmdline, kib=kib):
                out, mark = self.run_it(cmdline, kib)
                self.assertEqual(out, "WARN BackOtter: bko.lowmem: low-RAM mode, running from the stick "
                                      "(no copy to RAM)\nrc=1\n")
                self.assertIsNone(mark)

    def test_the_build_checks_the_patch(self):
        t = MAKE_IMG.read_text()
        self.assertIn('''$(grep -cF '[ "${bko_kib}" -lt 3145728 ]' "$stage/scripts/casper") -eq 1''', t)
        self.assertIn('''$(grep -cF 'BackOtter: bko.lowmem: low-RAM mode' "$stage/scripts/casper") -eq 1''', t)
        self.assertEqual(EDGE_KIB, 3 * 1024 * 1024)


@unittest.skipUnless(SH, "needs sh")
class InitrdNoFit(unittest.TestCase):
    """make-img.sh's copy_live_to patch (ours_nofit): when the RAM copy doesn't fit, casper's
    warning (which quiet hides) and, on a splash boot, the same news on the splash in the
    console's words (docs/design/plymouth.md, "Failure visibility"; PL10's F3).  Run in sh
    with a plymouth of the test's own."""

    TEXT = "Not enough RAM to copy the stick: running from it; leave it plugged in"

    def ours_nofit(self):
        m = re.search(r"^    IFS= read -r -d '' ours_nofit <<'EOF' \|\| true\n(.*?)^EOF\n", MAKE_IMG.read_text(), re.S | re.M)
        self.assertTrue(m, "no ours_nofit in make-img.sh")
        return m.group(1)

    def run_it(self, quiet, dev, ping=0):
        stubs = (f'plymouth() {{ case "$1" in --ping) return {ping} ;; esac; echo "PLY $*"; }}\n'
                 'log_warning_msg() { echo "WARN $*"; }\n'
                 f'quiet={quiet}\ncopytodev={dev}\nfree_string=memory\nfreespace=600000\nsize=900000\n')
        script = (stubs + 'f() {\n    if [ "${freespace}" -lt "${size}" ] ; then\n' + self.ours_nofit()
                  + '        return 1\n    fi\n    echo copied\n}\nf; echo "rc=$?"\n')
        r = subprocess.run([SH, "-c", script], capture_output=True, text=True, timeout=30)
        return r.stdout

    def test_splash_boot_says_it_on_the_splash(self):
        self.assertEqual(self.run_it("y", "ram"), f"PLY display-message --text={self.TEXT}\nrc=1\n")

    def test_without_quiet_the_warning_too(self):
        out = self.run_it("n", "ram")
        self.assertEqual(out, "WARN Not enough free memory (600000k < 900000k) to copy live media in ram.\n"
                              f"PLY display-message --text={self.TEXT}\nrc=1\n")

    def test_no_daemon_or_not_ram_no_message(self):
        self.assertEqual(self.run_it("y", "ram", ping=1), "rc=1\n")
        self.assertEqual(self.run_it("y", "/dev/sdb1"), "rc=1\n")

    def test_the_console_says_the_same_and_the_build_checks_it(self):
        console = (REPO / "stick" / "layer" / "usr" / "lib" / "backotter" / "console").read_text()
        self.assertIn(f'echo "{self.TEXT}"', console)
        t = MAKE_IMG.read_text()
        self.assertIn('ours_copy=${ours_copy/$\'\\n\'"$stock_nofit"$\'\\n\'/$\'\\n\'"$ours_nofit"}', t)
        self.assertIn('''$(grep -cF 'display-message --text="Not enough RAM to copy the stick' "$stage/scripts/casper") -eq 1''', t)


@unittest.skipUnless(SH, "needs sh")
class ChecksZram(Tmp):
    """checks.sh's zram0 check: half of RAM, all of it with bko.lowmem, at most 8 GiB."""

    def run_check(self, cmdline, mem_mib, zram_mib):
        line = next(ln for ln in CHECKS.read_text().splitlines() if ln.startswith("check zram0 "))
        cmd = line[len("check zram0 '"):-1]
        self.cmdline(cmdline)
        (self.t / "meminfo").write_text(f"MemTotal: {mem_mib * 1024} kB\n")
        (self.t / "disksize").write_text(f"{zram_mib * 1048576}\n")
        (self.t / "comp").write_text("lzo lz4 [zstd]\n")
        cmd = (cmd.replace("/proc/cmdline", str(self.t / "cmdline")).replace("/proc/meminfo", str(self.t / "meminfo"))
               .replace(MARK, str(self.t / "mark"))
               .replace("/sys/block/zram0/disksize", str(self.t / "disksize"))
               .replace("/sys/block/zram0/comp_algorithm", str(self.t / "comp")))
        r = subprocess.run([SH, "-c", cmd], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout.strip()

    def test_sizes(self):
        self.assertEqual(self.run_check("toram", 4000, 2000), (0, "zram0 2000 MiB [zstd], RAM 4000 MiB, half"))
        self.assertEqual(self.run_check("toram", 4000, 4000)[0], 1)
        self.assertEqual(self.run_check("bko.lowmem bko.restore", 1800, 1800),
                         (0, "zram0 1800 MiB [zstd], RAM 1800 MiB, all (bko.lowmem)"))
        self.assertEqual(self.run_check("bko.lowmem", 1800, 900)[0], 1)
        self.assertEqual(self.run_check("bko.lowmem", 32000, 8192)[0], 0)
        self.assertEqual(self.run_check("", 32000, 8192)[0], 0)
        # The automatic mode: the initrd's mark, no bko.lowmem.
        (self.t / "mark").write_text("1900000\n")
        self.assertEqual(self.run_check("toram bko.lowmem=auto bko.restore", 1800, 1800),
                         (0, "zram0 1800 MiB [zstd], RAM 1800 MiB, all (automatic low-RAM mode)"))
        self.assertEqual(self.run_check("toram bko.lowmem=auto bko.restore", 1800, 900)[0], 1)


if __name__ == "__main__":
    unittest.main()
