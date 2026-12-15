"""The rescue stick's low-RAM mode (docs/design/boot-menu.md, "Other Options and the
low-RAM entries", LR2 and LR4): bko-stick-lib's lowmem_cap (the archiver's thread cap
and the run's CPU pinning on a bko.lowmem boot), lowmem-zram (zram0 about all of RAM
then), the console's low-RAM line and its hint on a toram boot (MemTotal under 2.5 GiB), and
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
BASH = shutil.which("bash")
SH = shutil.which("sh")

GIB_KIB = 1024 * 1024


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
                         [function(t, n) for n in ("cmdline_has", "first_cpus", "lowmem_cap")])
        return (body.replace("/proc/cmdline", str(self.t / "cmdline"))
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
        self.assertIn("LOWMEM_ARG=bko.lowmem LOWMEM_THREADS=2 LOWMEM=no", LIB.read_text())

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

    def run_it(self, cmdline):
        self.cmdline(cmdline)
        d = self.t / "conf.d"
        r = subprocess.run([SH, str(LOWMEM_ZRAM), str(self.t / "cmdline"), str(d)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return d

    def test_lowmem_writes_the_drop_in(self):
        d = self.run_it("BOOT_IMAGE=/casper/vmlinuz bko.lowmem bko.restore")
        self.assertEqual(sorted(os.listdir(d)), ["90-backotter-lowmem.conf"])
        lines = [ln for ln in (d / "90-backotter-lowmem.conf").read_text().splitlines() if not ln.startswith("#")]
        # zram-size only: the algorithm and priority stay the main file's.
        self.assertEqual(lines, ["[zram0]", "zram-size = min(ram, 8192)"])

    def test_other_boots_write_nothing(self):
        for c in ("BOOT_IMAGE=/casper/vmlinuz toram bko.restore", "bko.lowmemx", "xbko.lowmem", "bko.lowmem=0", "*"):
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
    """The console's low-RAM line and its hint under 2.5 GiB of MemTotal (under 3 GiB installed)."""

    def meminfo(self, kib):
        (self.t / "meminfo").write_text(f"MemTotal:       {kib} kB\nMemFree:         1000 kB\nMemAvailable:    9999999 kB\n")

    def run_console(self, call, stdin="", cdrom_fs="iso9660"):
        exe(self.t / "bin" / "findmnt", f"#!/bin/sh\n[ -n '{cdrom_fs}' ] && echo '{cdrom_fs}'\n")
        exe(self.t / "bin" / "systemctl", f'#!/bin/sh\necho "$@" >>"{self.t}/systemctl"\n')
        c = CONSOLE.read_text()
        body = "\n".join([assignment(c, "LOWMEM_ARG"), assignment(c, "MIN_RAM_KIB"),
                          function(c, "ram_line"), function(c, "low_ram_hint")])
        body = body.replace("/proc/cmdline", str(self.t / "cmdline")).replace("/proc/meminfo", str(self.t / "meminfo"))
        return subprocess.run([BASH, "-c", f'export PATH="{self.t}/bin:$PATH"\n{body}\n{call}'],
                              input=stdin, capture_output=True, text=True, timeout=30)

    def test_the_low_ram_line(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz bko.lowmem bko.restore")
        self.assertEqual(self.run_console("ram_line restore").stdout,
                         "Low-RAM mode: running from this stick; leave it plugged in until the restore ends.\n")
        self.assertEqual(self.run_console("ram_line backup").stdout,
                         "Low-RAM mode: running from this stick; leave it plugged in until the backup ends.\n")
        self.assertEqual(self.run_console("ram_line").stdout,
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

    HINT = ("This PC has {n} GiB of RAM; BackOtter needs 3 GiB to run from RAM.\n"
            "Reboot and choose Other Options > {entry} (low RAM),\n"
            "or press Enter to try anyway.\n")

    def hint(self, what, stdin):
        r = self.run_console(f"low_ram_hint {what}; echo rc=$?", stdin=stdin)
        return r.stdout, (self.t / "systemctl").read_text() if (self.t / "systemctl").exists() else ""

    def test_the_hint_under_the_edge_enter_tries_anyway(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.restore")
        self.meminfo(2 * GIB_KIB - 200 * 1024)     # a 2 GiB PC: MemTotal a little under
        out, sc = self.hint("restore", "\n")
        self.assertTrue(out.startswith(self.HINT.format(n="1.8", entry="Restore this PC")), out)
        self.assertTrue(out.endswith("rc=0\n"), out)
        self.assertEqual(sc, "")

    def test_the_hint_for_a_backup_names_its_low_ram_entry(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.stick-backup")
        self.meminfo(1536 * 1024)
        out, _ = self.hint("backup", "\n")
        self.assertTrue(out.startswith(self.HINT.format(n="1.5", entry="Back up this PC")), out)

    def test_nothing_switches_by_itself(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.restore")
        self.meminfo(GIB_KIB)
        # Other keys ask again (read's prompt goes to a terminal only); m goes back to
        # the menu, r reboots.
        out, sc = self.hint("restore", "x\ny\nm\n")
        self.assertTrue(out.endswith("rc=1\n"), out)
        self.assertEqual(sc, "")
        out, sc = self.hint("restore", "r\n")
        self.assertTrue(out.endswith("rc=1\n"), out)
        self.assertEqual(sc, "reboot\n")

    def test_just_under_2_5_gib_never_reads_2_5(self):
        self.cmdline("toram bko.restore")
        self.meminfo(5 * GIB_KIB // 2 - 1)
        out, _ = self.hint("restore", "\n")
        self.assertIn("This PC has 2.4 GiB of RAM;", out)
        self.assertTrue(out.endswith("rc=0\n"), out)

    def test_no_hint_at_2_5_gib_or_without_toram(self):
        self.cmdline("BOOT_IMAGE=/casper/vmlinuz toram bko.restore")
        # 2.5 GiB of MemTotal is the edge; a 3 GiB PC reports 170-310 MiB less
        # than 3 GiB (rescue-ram.md) and gets no hint either.
        for kib in (5 * GIB_KIB // 2, 3 * GIB_KIB - 310 * 1024, 3 * GIB_KIB - 170 * 1024,
                    3 * GIB_KIB, 16 * GIB_KIB):
            with self.subTest(kib=kib):
                self.meminfo(kib)
                self.assertEqual(self.hint("restore", "")[0], "rc=0\n")
        self.meminfo(GIB_KIB)
        for c in ("BOOT_IMAGE=/casper/vmlinuz bko.lowmem bko.restore", "BOOT_IMAGE=/casper/vmlinuz bko.restore"):
            with self.subTest(cmdline=c):
                self.cmdline(c)
                self.assertEqual(self.hint("restore", "")[0], "rc=0\n")

    def test_an_unreadable_meminfo_says_nothing(self):
        self.cmdline("toram bko.restore")
        self.assertEqual(self.hint("restore", "")[0], "rc=0\n")

    def test_the_runs_ask_before_starting(self):
        c = CONSOLE.read_text()
        rb = function(c, "run_backup")
        self.assertLess(rb.index("low_ram_hint backup"), rb.index('"$BACKUP"'))
        self.assertIn("ram=$(ram_line backup)", rb)
        rr = function(c, "run_restore")
        self.assertLess(rr.index("low_ram_hint restore"), rr.index('"$RESTORE" "${args[@]}"'))
        self.assertIn("ram=$(ram_line restore)", rr)
        # The boot's run, given up at the hint, is ended for the other consoles.
        self.assertIn('[[ ${1:-} != boot ]] || : >"$BOOT_MARK/ended"\n        return\n', rb)
        self.assertIn('[[ ${2:-} != boot ]] || : >"$BOOT_MARK/ended"\n        return\n', rr)
        self.assertIn("MIN_RAM_KIB=$((5 * 1024 * 1024 / 2))\n", c)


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


if __name__ == "__main__":
    unittest.main()
