#!/usr/bin/env python3
"""bko-stick-backup's screens (docs/design/stick-backup.md, "What the screen says"): one plain
line a step, the rest in the log; the confirm screen; the password questions; how a run ends.
The same words as the FreeBSD stick's, with Linux's own facts."""
import shlex
import unittest

import test_stick_backup_stacks as stacks
from test_stick_backup_stacks import BASH, SCRIPT, exe, function

GIB = 1 << 30
TEXT = SCRIPT.read_text()


def between(first, last):
    i = TEXT.index(first)
    return TEXT[i:TEXT.index(last, i)]


@unittest.skipUnless(BASH, "needs bash")
class Split(stacks.LibBase):
    """PLAIN=yes: commands, output and times in the log alone; steps' lines, problems and
    questions on the screen, and in the log."""

    def both(self, snippet, plain="yes"):
        (self.t / "work" / "run.log").write_text("")
        r = self.run_bash(f"PLAIN={plain} ENDS=$$\n{snippet}")
        return r.stdout.split("REASON=")[0], (self.t / "work" / "run.log").read_text(), r

    def test_commands_and_times_go_to_the_log_alone(self):
        out, log, _ = self.both("step 'the tools'; say 'a detail'; run echo 'its output'")
        self.assertEqual(out, "")
        for x in ("==== the tools", "a detail", "$ echo its output", "\nits output\n", "exit 0 after"):
            self.assertIn(x, log)

    def test_a_step_a_warning_and_a_problem_reach_the_screen(self):
        out, log, _ = self.both("step 'the tools' 'Looking at it'; warn 'WARNING: bad'; tell 'Hello'")
        self.assertEqual(out, "Looking at it\nWARNING: bad\nHello\n")
        for x in ("==== the tools", "Looking at it", "WARNING: bad", "Hello"):
            self.assertIn(x, log)

    def test_the_other_programs_screens_are_as_they_were(self):
        out, log, _ = self.both("step 'the tools' 'Looking at it'; warn 'WARNING: bad'; run echo 'its output'", plain="no")
        self.assertEqual(out, log)
        self.assertNotIn("Looking at it", out)
        for x in ("==== the tools", "WARNING: bad", "$ echo its output", "\nits output\n"):
            self.assertIn(x, out)

    def test_a_stop_is_said_once(self):
        # By the EXIT trap; by die itself where that trap isn't this shell's.
        out, log, r = self.both("die 'no luck'")
        self.assertEqual((out, r.stderr), ("", ""))
        self.assertIn("STOPPED: no luck", log)
        self.assertEqual(self.both("x=$(die 'no luck'); echo \"[$x]\"")[2].stderr, "STOPPED: no luck.\n")
        self.assertEqual(self.both("ENDS=; die 'no luck.'")[2].stderr, "STOPPED: no luck.\n")

    def test_the_passphrase_question_is_on_the_screen(self):
        r = self.run_bash(f"PLAIN=yes ENDS=$$; ask_passphrase /dev/vda3 {self.t}/k 1", stdin="x\n")
        self.assertIn("The encrypted volume /dev/vda3 (LUKS) is locked", r.stdout)
        self.assertIn("That passphrase doesn't open /dev/vda3", r.stdout)

    def test_every_warning_in_the_script_is_told(self):
        for i, line in enumerate(TEXT.splitlines(), 1):
            if 'say "WARNING: $why.  It is backed up as it is' in line:
                continue        # a degraded array's: on the confirm screen and the last one
            self.assertNotRegex(line, r'\bsay "(WARNING|SECTOR|THE INTERNAL)', f"line {i} is in the log alone")
        self.assertNotRegex(TEXT[TEXT.index("PLAIN=yes"):].replace('confirm_screen | tee -a "$LOG"', ""), r'tee -a "\$LOG"')


@unittest.skipUnless(BASH, "needs bash")
class Base(stacks.LibBase):
    FNS = ("left_text", "vol_size", "gaps_words", "partial_words", "partial_list", "partial_rest", "lacks", "result_partial",
           "restore_whys", "excl_text", "listed", "confirm_screen", "holt_kept", "why_in", "failed_words", "result_lines", "finish")
    STATE = f"""PLAIN=yes ENDS=$$ OWN_MNT=no S0_PENDING=no ON_STICK=no HDR_DIR= STICK= PW= PW_OURS=no POWEROFF=no EXCL=() DEGRADED=() LEFT_EMPTY=()
SNAP_ID= SNAP_CHECKED=no PARTIAL=0 LEFT_OUT=0 NO_IGNORE=0 PARTIAL_UNNAMED=no LEFT=() GAPS=() RAW_DIRTY=no RESTORE= STACKED=no NAME=BKOBACKUP
STAMP=s MDIR= WROTE=no STORING=no RESULT=FAIL NEW_PART=no NEW_REPO=no HALF= MIGRATE=no OLD_LEFT=no OLD_KEPT=no OLD_WHY= OLD_AT= OLD_WHAT=
OLD_BKO=no PARTNO=4 P4=/dev/sdb4 STICK_ID=x mid=m TAGQ=() INTERNAL=(vda nvme0n1) EXTERNALS=() RAWS=() RAW_ALL=0 HDR_FILES=() SRC_DOC=doc
host=love os="Ubuntu 26.04" used={10 * GIB} room={50 * GIB} GIB={GIB} STOREPY={stacks.BIN}/bko-store
declare -A CAND=([/home]={2 * GIB})
sync() {{ :; }}
blockdev() {{ echo {100 * GIB}; }}
disk_words() {{ echo "$1 (MODEL, 1G, serial S)"; }}
"""

    def setUp(self):
        super().setUp()
        (self.t / "work" / "warnings.txt").write_text("")
        (self.t / "src").mkdir()

    def go(self, snippet, stdin="", state=""):
        r = self.run_bash(f"{self.STATE}{state}\n{snippet}", stdin=stdin, extra="".join(function(TEXT, n) for n in self.FNS))
        self.assertNotRegex(r.stderr, "unbound|not found|syntax", r.stdout)
        return r


class Confirm(Base):
    def screen(self, state=""):
        return self.go("STICK=sdb; confirm_screen", state=state).stdout.split("REASON=")[0]

    def test_a_first_backup(self):
        self.assertEqual(self.screen(f"NEW_PART=yes NEW_REPO=yes STICK_ID="), """
==================== Back up this PC to the stick ====================
This PC: love, Ubuntu 26.04
Its disks, which are only read, never written:
  /dev/vda (MODEL, 1G, serial S)
  /dev/nvme0n1 (MODEL, 1G, serial S)
  The stick: /dev/sdb (MODEL, 1G, serial S).  The backup goes onto it.
  Partition 4 will be added to the stick for the backups (50.0 GiB).  Partitions 1 to 3 stay as they are.
  The stick gets a number of its own (stick_id), kept on its BACKOTTER partition.
  This is this PC's first backup on this stick.
  This PC's files take 10.0 GiB; the stick has room for 50.0 GiB.
Never saved, and that is no fault:
  what is in swap
======================================================================
""")

    def test_a_later_one_keeps_the_backups(self):
        out = self.screen()
        self.assertIn("  Partition 4 (100.0 GiB) is this stick's.  The backups on it are kept.\n"
                      "  This PC has backups on the stick.  This one is added to them.\n", out)
        self.assertNotIn("PARTIAL", out)

    def test_what_is_lost_or_made_says_so(self):
        for state, want in (
                ("NEW_PART=yes OLD_AT=5 OLD_BKO=yes", "WARNING (--wipe-old-backups): the stick holds OLD BACKUPS where partition 4 goes.  It will be LOST."),
                ("NEW_PART=yes OLD_AT=5 OLD_WHAT=ext4", "the stick holds something else (ext4) where partition 4 goes.  It will be LOST."),
                ("HALF=nofs", "was left unfinished by a run that was stopped.  It holds nothing; it will be formatted."),
                ("HALF=empty", "It holds nothing; it will be finished."),
                ("OLD_LEFT=yes", "The folder backups/machines/m, the old copy that a stopped move left, will be REMOVED."),
                ("OLD_KEPT=yes OLD_WHY=why", "The folder backups/machines/m is left as it is: why."),
                ("MIGRATE=yes", "This PC's backups move to the stick's new layout"),
                ("EXTERNALS=(sdc)", "Left alone (not this PC's own disks, so not saved):\n  /dev/sdc (MODEL, 1G, serial S): on USB")):
            self.assertIn(want, self.screen(state), state)

    def test_what_is_left_out_is_named_before_the_yes(self):
        out = self.screen("EXCL=(/home) LEFT=($'v/a\\t4294967296') GAPS=($'/data\\t/dev/sdb1, ext4') RESTORE=refused")
        self.assertIn("""NOT saved, so this backup will be PARTIAL:
  the volume v/a (4.0 GiB): you left it out, and a restore gives it back EMPTY
  what is in /home (2.0 GiB): you left it out
  what is in /data (/dev/sdb1, ext4): it isn't open here, and a restore gives it back EMPTY
Never saved""", out)

    def warned(self, lines):
        (self.t / "work" / "warnings.txt").write_text("".join("\t".join(x) + "\n" for x in lines))
        return self.screen()

    def test_warnings_about_the_restore(self):
        self.assertNotIn("keep it", self.warned([("kept", "keep it")]))
        out = self.warned([("refused", "no pools"), ("ask", "empty LV")] + [("warning", f"n{i}") for i in range(10)])
        self.assertIn("WARNING: a restore will REFUSE this backup as it is:\n  no pools\n"
                      "A restore will need a decision from you:\n  empty LV\n"
                      "Noted about the disks:\n  n0\n", out)
        self.assertIn("  n7\n  ... and 2 more, in the log\n====", out)
        # The log has them all, whatever the screen leaves out.
        self.assertIn('''do say "dump: $why"; done <"$WORK/warnings.txt"''', between("confirm_screen | tee", "if [[ $DRY == yes ]]"))

    def test_an_opened_source(self):
        (self.t / "doc").write_text("")
        out = self.screen("""STACKED=yes HDR_FILES=(a b) RAWS=($'volume\\tv/x\\t/i\\t/dev/v/x\\t1073741824\\t1\\t-\\tno\\tno file system')
source_doc() { case $2 in degraded) printf 'degraded:0\\tthe array is degraded\\n' ;; extra) printf '/run/e\\t/dev/vdb1\\tesp\\n' ;;
    unmounted) echo '/dev/vda9 (ext4): a snapshot' ;; opened) echo 'LUKS x' ;; notes) echo 'a note' ;; esac; }""")
        for want in ("WARNING: the array is degraded.  It is saved as it is.  Nothing of it is repaired.",
                     "though its system doesn't mount it:\n  /dev/vdb1 at /run/e\n",
                     "(a restore needs them):\n  v/x, 1.0 GiB: no file system\n  1 in all: 1.0 GiB to read",
                     "that is no fault:\n  /dev/vda9 (ext4): a snapshot\n  what is in swap\n",
                     "Notes:\n  Opened, for reading only: LUKS x.\n  The encrypted volumes' LUKS2 headers are saved too (2)", "  a note\n"):
            self.assertIn(want, out)


class Ends(Base):
    def end(self, state):
        r = self.go("trap - EXIT; finish", state=state)
        return r.returncode, r.stdout

    def test_a_refusal(self):
        rc, out = self.end("REASON='no number of the list was typed'")
        self.assertEqual(rc, 1)
        self.assertIn("\nSTOPPED: no number of the list was typed.\n"
                      "Nothing was written: the stick and this PC's disks are as they were.\nLogs: ", out)
        self.assertNotIn("FAIL", out)
        self.assertEqual(out.count("no number of the list"), 1)
        # A sentence that ends with its own full stop keeps one.
        self.assertIn("STOPPED: x.\n", self.end("REASON=x.")[1])

    def test_a_failure_after_writing(self):
        rc, out = self.end("WROTE=yes STORING=yes SNAP_ID=abc REASON='rustic-bko failed (exit 1)'")
        self.assertEqual(rc, 1)
        self.assertIn("\nRESULT: FAIL.  Don't rely on this backup: rustic-bko failed (exit 1).\n"
                      "What it stored so far stays on the stick.", out)
        self.assertIn("The older backups on the stick were not changed.  Nothing was written to this PC's disks.\n", out)
        self.assertNotIn("abc", out)
        self.assertIn("snapshot abc stays in the repository, tagged bko-unchecked", (self.t / "work" / "run.log").read_text())

    def test_no_word_of_older_backups_where_there_are_none_or_they_moved(self):
        for s in ("NEW_PART=yes", "HALF=nofs", "MIGRATE=yes"):
            out = self.end(f"WROTE=yes REASON=x {s}")[1]
            self.assertNotIn("older backups", out, s)
            self.assertIn("Nothing was written to this PC's disks.", out)
            self.assertNotIn("What it stored so far", out)

    def test_a_failure_after_the_check(self):
        rc, out = self.end("WROTE=yes STORING=yes SNAP_ID=abc SNAP_CHECKED=yes REASON='the README failed'")
        self.assertEqual(rc, 1)
        self.assertIn("RESULT: FAIL, but the backup itself is good: it was read back from the stick, and is marked as checked.  "
                      "What failed after it: the README failed.\nNothing was written to this PC's disks.\n", out)

    def test_a_dry_run(self):
        self.assertIn("DRY RUN: every check is made.  Nothing was written, to the stick or to this PC's disks.",
                      self.end("RESULT=DRY; (exit 0)")[1])

    def test_never_a_pass_while_the_stick_cant_be_unmounted(self):
        rc, out = self.end("""RESULT=PASS WROTE=yes OWN_MNT=yes SNAP_CHECKED=yes BK=/b CFG=/c ON_STICK=yes
unbind() { :; }; release_src() { :; }; release_mnt() { :; }; findmnt() { [[ $* == *" /b"* ]]; }; btrfs() { :; }; umount() { return 32; }; (exit 0)""")
        self.assertEqual(rc, 1, out)
        self.assertNotIn("RESULT: PASS", out)
        self.assertIn("RESULT: FAIL, but the backup itself is good", out)
        self.assertIn("the stick's partition 4 can't be unmounted", out)

    def test_why_a_command_failed(self):
        rustic = """[ERROR] error backing up d: `rustic_core` experienced an error related to `input/output operations`.

Message:
Failed to write the file `/x`. Please check the file and try again.


Some additional details ...

Caused by:
Input/output error (os error 5)


Backtrace:
disabled backtrace (set 'RUST_BACKTRACE="1"' environment variable to enable)
"""
        (self.t / "rustic").write_text(rustic)
        for cmd, want in ((f"rustic-bko {self.t}/rustic", "rustic-bko failed (exit 1): Failed to write the file `/x`. Please check the "
                           "file and try again (Input/output error (os error 5))."),
                          ("quiet x", "quiet failed (exit 3)."), ("sgd -a", "sgd failed (exit 4): disk busy.")):
            r = self.go(f"""WROTE=yes
rustic-bko() {{ cat "$1"; return 1; }}; quiet() {{ return 3; }}; sgd() {{ echo 'disk busy'; return 4; }}
trap finish EXIT; say before; must {cmd}""")
            self.assertIn(f"Don't rely on this backup: {want}\n", r.stdout)
            self.assertNotIn(cmd, r.stdout, "the command whole is for the log")
            self.assertIn(f"this failed: {cmd}", (self.t / "work" / "run.log").read_text())


class Passwords(Base):
    """The block from the password's step to the opened repository."""
    PART = between("typed=no\n", "    # The latest snapshot's size")

    def ask(self, new, typed, state=""):
        exe(self.t / "bin" / "rustic-bko", f"""#!/bin/bash
while [[ $1 != --password-file ]]; do shift; done
[[ $(cat "$2") == right ]] && {{ echo '[]'; exit 0; }}
printf 'Message:\\nThe password that has been entered, seems to be incorrect. No suitable key found.\\n' >&2; exit 1
""")
        r = self.go(f"DRY=no NEW_REPO={new} PROFILE=p REPO=r {state}\nrlog() {{ :; }}\ntrap finish EXIT\n{self.PART}"
                    + ("fi\n" if new == "no" else "fi\n").replace("fi\n", "\nfi\n") + 'echo "PW=$(cat "$PW")"; exec true',
                    stdin="".join(f"{x}\n" for x in typed))
        return r

    def test_a_new_one(self):
        r = self.ask("yes", ["right", "right"])
        self.assertIn("Choose a password for this PC's backups.  They are encrypted with it.\n"
                      "If you lose it, nobody can read them, and nobody can recover it.\n"
                      "Write it down, and keep it away from the stick.\n", r.stdout)
        self.assertIn("PW=right\n", r.stdout)

    def test_two_that_differ_are_asked_again(self):
        r = self.ask("yes", ["a", "b", "right", "right"])
        self.assertEqual(r.stdout.count("The two aren't the same.  Try again.\n"), 1)
        self.assertIn("PW=right\n", r.stdout)
        r = self.ask("yes", ["a", "b"] * 3)
        self.assertIn("STOPPED: the two passwords weren't the same, three times.\n", r.stdout)
        self.assertNotIn("PW=", r.stdout)

    def test_an_empty_one_stops(self):
        for new, typed in (("yes", [""]), ("no", [""])):
            self.assertIn("STOPPED: no password was typed.\n", self.ask(new, typed).stdout)

    def test_a_known_one_has_three_tries(self):
        r = self.ask("no", ["wrong", "right"])
        self.assertIn("That password doesn't open this PC's backups on the stick.  Try again.\n", r.stdout)
        self.assertIn("PW=right\n", r.stdout)
        r = self.ask("no", ["wrong"] * 3)
        self.assertIn("STOPPED: the password doesn't open this PC's backups on the stick.  Type it again in a new run; "
                      "a lost password can't be recovered.\nNothing was written", r.stdout)
        # A file's (a test bench's) is tried once.
        (self.t / "pw").write_text("wrong")
        self.assertNotIn("Try again", self.ask("no", [], f"PW={shlex.quote(str(self.t / 'pw'))}").stdout)


@unittest.skipUnless(BASH, "needs bash")
class TooSmall(Base):
    def test_under_4_gib_is_refused_first(self):
        part = between("    # The backup GPT and some slack", '    probe_old "$first"')
        for size, want in ((4 * GIB, True), (16 * GIB, False)):
            r = self.go(f"SECTOR=512 total={size // 512} first=2600000 cfg_no=3\n{part}\necho WENT ON", state="WROTE=no\ntrap finish EXIT\n")
            self.assertEqual("WENT ON" not in r.stdout, want, r.stdout)
            if want:
                self.assertIn("STOPPED: this stick is too small for backups: it is 4.0 GiB, the first 1.2 GiB are the rescue system's, "
                              "and partition 4 needs at least 4.0 GiB.  Use a 16 GB stick or larger.\nNothing was written", r.stdout)


del Base
if __name__ == "__main__":
    unittest.main()
