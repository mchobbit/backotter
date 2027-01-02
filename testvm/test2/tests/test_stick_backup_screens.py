#!/usr/bin/env python3
"""bko-stick-backup's screens (docs/design/stick-backup.md, "What the screen says"): one plain
line a step, the rest in the log; the confirm screen; the password questions; how a run ends.
The same words as the FreeBSD stick's, with Linux's own facts."""
import fcntl
import importlib.machinery
import importlib.util
import io
import json
import os
import pty
import re
import select
import shlex
import struct
import subprocess
import termios
import time
import unittest

import test_stick_backup_stacks as stacks
from test_stick_backup_stacks import BASH, SCRIPT, exe, function

GIB = 1 << 30
_loader = importlib.machinery.SourceFileLoader("bko_store_screens", str(stacks.BIN / "bko-store"))
_loader.exec_module(store := importlib.util.module_from_spec(importlib.util.spec_from_loader(_loader.name, _loader)))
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
        # Those of the log alone, and where the screen has the same.
        elsewhere = {'say "WARNING: $why.  It is backed up as it is': "the confirm screen's WARNING, and the last one",
                     'say "not backed up: $line"': "NEVER, AWAY, GAPS, ZVOLS, BES and UNLISTED: the confirm screen",
                     'say "LEAVING OUT': "the confirm screen: LEFT, EXCL",
                     'say "NOT BACKED UP: the contents of $p': "the confirm screen: EXCL",
                     'say "$p: NOT BACKED UP, as asked': "the confirm screen: LEFT_EMPTY",
                     'say "WARNING: the system is restored': "a restore's: its screen has what say says",
                     'say "the last backup left out: ${PREV[*]}"': "ask_prev",
                     "say \"/.bko-holt is the installed system's own (one an older backup left?)": "the confirm screen: holt_kept"}
        found = set()
        for name, text in (("bko-stick-backup", TEXT), ("bko-stick-lib", stacks.LIB.read_text())):
            for i, line in enumerate(text.splitlines(), 1):
                if re.search(r'\bsay "([^"]*(WARNING|NOT |LEAVING|not backed|left out|stays read-only)|SECTOR|THE INTERNAL)', line):
                    known = [k for k in elsewhere if k in line]
                    self.assertTrue(known, f"{name} line {i} is in the log alone: {line.strip()}")
                    found.update(known)
        self.assertEqual(found, set(elsewhere))
        self.assertNotRegex(TEXT[TEXT.index("PLAIN=yes"):], r'tee -a "\$LOG"')


@unittest.skipUnless(BASH, "needs bash")
class Base(stacks.LibBase):
    FNS = ("left_text", "vol_size", "gaps_words", "zvols_text", "bes_text", "tag_name", "partial_words", "partial_list", "partial_rest", "lacks", "result_partial",
           "restore_whys", "excl_text", "listed", "rows_of", "show_confirm", "confirm_again", "confirm_main", "confirm_screen", "holt_kept", "choose", "why_in", "failed_words", "far_run", "time_words",
           "how_long", "reopen", "release_store_mounts", "mount_p4", "part_held", "unconfirmed", "mark_lost", "flush_stick", "ask_flush", "stick_advice", "last_again", "kept", "late_files", "read_late", "p4_free", "waits_for_stick", "confirm_stick", "excl_bytes", "stopped", "stop_traps",
           "stick_gone", "stick_full", "no_metadata_room", "log_end", "log_to_ram", "why_fail", "result_lines", "finish")
    STATE = f"""PLAIN=yes ENDS=$$ OWN_MNT=no S0_PENDING=no ON_STICK=no HDR_DIR= STICK= PW= PW_OURS=no POWEROFF=no EXCL=() DEGRADED=() LEFT_EMPTY=()
SNAP_ID= SNAP_CHECKED=no PARTIAL=0 LEFT_OUT=0 NO_IGNORE=0 PARTIAL_UNNAMED=no LEFT=() GAPS=() ZVOLS=() BES=() UNLISTED=() RAW_DIRTY=no RESTORE= STACKED=no NAME=BKOBACKUP
STAMP=s MDIR= WROTE=no STORING=no RESULT=FAIL NEW_PART=no NEW_REPO=no HALF= MIGRATE=no OLD_LEFT=no OLD_KEPT=no OLD_WHY= OLD_AT= OLD_WHAT=
OLD_BKO=no PARTNO=4 P4=/dev/sdb4 STICK_ID=x mid=m TAGQ=() INTERNAL=(vda nvme0n1) EXTERNALS=() RAWS=() RAW_ALL=0 HDR_FILES=() SRC_DOC=doc
FLUSHES=yes FLUSH_WHY= FLUSH_DONE=no FLUSH_CLEAN=yes LATE= LATE_WHY= UNCLEAR= ACCEPT=no MARK_LOST=no SYSFS=/sys LOG_REST= BK=/b STICK_SEQ= AWAY=() NEVER=()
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
  How long it takes depends on the stick: that is measured first, and said.

Never saved, and that is no fault:
  what is in swap
======================================================================
""")

    def test_a_later_one_keeps_the_backups(self):
        out = self.screen()
        self.assertIn("  Partition 4 (100.0 GiB) is this stick's.  The backups on it are kept.\n\n"
                      "  This PC has backups on the stick.  This one is added to them.\n", out)
        self.assertNotIn("PARTIAL", out)

    def test_a_small_folder_isnt_0_mib(self):
        self.assertIn("  what is in /home (less than 1 MiB): you left it out\n", self.screen("EXCL=(/home) CAND=([/home]=4096)"))
        # (The other programs' screens stay as they are.)
        self.assertEqual(self.go("for PLAIN in yes no; do hsize 4096; echo; hsize 0; echo; hsize 1048576; echo; done").stdout.split("REASON")[0].splitlines(),
                         ["less than 1 MiB", "0 MiB", "1 MiB", "0 MiB", "0 MiB", "1 MiB"])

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
        # One that LVM doesn't start by itself is a row of the opener's too: it isn't "no fault" once it was left out.
        out = self.screen("LEFT=($'v/a\\t4096') NEVER=('v/a (lv): skipped' 'v/ab (lv): skipped' 'v/a (swap): swap')")
        self.assertIn("\nNever saved, and that is no fault:\n  v/ab (lv): skipped\n  v/a (swap): swap\n", out)

    def warned(self, lines):
        (self.t / "work" / "warnings.txt").write_text("".join("\t".join(x) + "\n" for x in lines))
        return self.screen()

    def test_warnings_about_the_restore(self):
        self.assertNotIn("keep it", self.warned([("kept", "keep it")]))
        out = self.warned([("refused", "no pools"), ("ask", "empty LV")] + [("warning", f"n{i}") for i in range(10)])
        self.assertIn("WARNING: a restore will REFUSE this backup as it is:\n  no pools\n\n"
                      "A restore will need a decision from you:\n  empty LV\n\n"
                      "Noted about the disks:\n  n0\n", out)
        self.assertIn("  n7\n  ... and 2 more, in the log\n====", out)
        # The log has them all, whatever the screen leaves out.
        self.assertIn('''do say "dump: $why"; done <"$WORK/warnings.txt"''', between("\nshow_confirm\n", "if [[ $DRY == yes ]]"))

    def test_an_opened_source(self):
        (self.t / "doc").write_text("")
        out = self.screen("""STACKED=yes NEVER=('/dev/vda9 (ext4): a snapshot') HDR_FILES=(a b) RAWS=($'volume\\tv/x\\t/i\\t/dev/v/x\\t1073741824\\t1\\t-\\tno\\tno file system')
source_doc() { case $2 in degraded) printf 'degraded:0\\tthe array is degraded\\n' ;; extra) printf '/run/e\\t/dev/vdb1\\tesp\\n' ;;
    opened) echo 'LUKS x' ;; notes) echo 'a note' ;; esac; }""")
        for want in ("WARNING: the array is degraded.  It is saved as it is.  Nothing of it is repaired.",
                     "though its system doesn't mount it:\n  /dev/vdb1 at /run/e\n",
                     "(a restore needs them):\n  v/x, 1.0 GiB: no file system\n  1 in all: 1.0 GiB to read",
                     "that is no fault:\n  /dev/vda9 (ext4): a snapshot\n  what is in swap\n",
                     "Notes:\n  Opened, for reading only: LUKS x.\n  The encrypted volumes' LUKS2 headers are saved too (2)", "  a note\n"):
            self.assertIn(want, out)


    def test_what_fstab_mounts_and_isnt_here(self):
        # As the FreeBSD stick: a disk that may be absent is noted, another computer's share is no fault.
        # What a degraded machine has lost is missing: the backup is PARTIAL.
        (self.t / "doc").write_text(json.dumps(stacks.doc(unmounted=[
            {"kind": "missing", "name": "/data", "why": "UUID=D1 isn't here; nofail, so not mounted"},
            {"kind": "missing", "name": "/boot/efi", "why": "UUID=E1 isn't here (a degraded machine's missing disk?)"},
            {"kind": "swap", "name": "/dev/vda3", "why": "swap: nothing to back up"}])))
        (self.t / "src" / "etc").mkdir()
        (self.t / "src" / "etc" / "fstab").write_text("x")
        sp = "\x1f"
        fstab = f"printf '%s\\n' '/net{sp}{sp}nas:/x{sp}nfs4{sp}' '/home{sp}/dev/vda4{sp}UUID=H{sp}ext4{sp}'"
        block = between("    # (Of this open alone", '    while IFS= read -r line; do say "note') + between(
            'while IFS= read -r line; do\n    say "not backed up', "# What names the system")
        out = self.go(f"""STICK=sdb STACKED=yes SRC_DOC=$WORK/../doc SRC_VIEW=; fstab_lines() {{ {fstab}; }}
wire() {{ local tgt dev; {block}
}}; wire; confirm_screen; printf 'TAG %s\\n' "${{GAPS[@]}}" """).stdout
        self.assertIn("NOT saved, so this backup will be PARTIAL:\n  what is in /boot/efi (UUID=E1, on a disk that this PC has lost): it isn't open here, "
                      "and a restore puts only a boot loader in it\n\nNever saved, and that is no fault:\n  /dev/vda3 (swap): swap: nothing to back up\n"
                      "  on another computer (mounted at /net) (nas:/x)\n  what is in swap\n", out)
        self.assertIn("  this PC's fstab mounts UUID=D1 at /data when it is there, and it isn't\n====", out)
        # A drive without a disc is no news.
        self.assertNotIn("sr0", self.screen("AWAY=($'/media/cdrom0\\t/dev/sr0')"))

    def volumes(self, *rows):
        """What the run does with a bko-holt source document of ROWS: the confirm screen, how the run ends, its
        RESULT file, and the tags."""
        (self.t / "doc").write_text(json.dumps(stacks.doc(unmounted=[*rows, {
            "kind": "dataset", "name": "rpool", "partial": False, "holds_files": False,
            "why": "this PC doesn't mount it at its start (canmount=off, mountpoint=/): it holds no files"}])))
        r = self.go(f"""wire() {{ local tgt dev; {between("    # (Of this open alone", "    while IFS= read -r line; do say ")}
}}; wire; (confirm_screen)
opts=() SNAPOPTS=()
{between('for e in "${LEFT[@]/#/chosen:}"', "# /.bko-holt is the backup tool's own name")}
echo "TAGS ${{opts[*]}}"; [[ ${{opts[*]}} == "${{SNAPOPTS[*]}}" ]] || echo DIFFER
LOGDIR=$WORK/logs ON_STICK=yes SNAP_ID=abc SNAP_CHECKED=yes WROTE=yes
{between('[[ -z $(lacks) ]] || RESULT=PARTIAL', chr(10))}
trap - EXIT; (exit 0); finish""", state="""STICK=sdb STACKED=yes SRC_DOC=$WORK/../doc SRC_VIEW= STEP=x REPO=
mkdir -p "$WORK/logs"; RESULT=PASS
unbind() { :; }; release_src() { :; }; release_mnt() { :; }; findmnt() { return 1; }; kept() { :; }; flush_stick() { :; }""")
        return r.returncode, r.stdout, (self.t / "work" / "logs" / "RESULT").read_text()

    OTHER = "  rpool (dataset): this PC doesn't mount it at its start (canmount=off, mountpoint=/): it holds no files\n"
    VM = {"kind": "volume", "name": "rpool/vm 1", "size_bytes": 32 * GIB, "partial": True,
          "why": "a ZFS volume (a virtual machine's disk, say): its content isn't saved"}
    SWAP = {"kind": "volume", "name": "rpool/swap", "size_bytes": 2 * GIB, "partial": False,
            "why": "a ZFS volume for swap: nothing to back up"}

    def test_a_zfs_volume_isnt_saved(self):
        # The user, 2027-01-02.  A volume that fstab mounts (nofail) says what is on it, and only once.
        vm = ("the content of the ZFS volume rpool/vm 1 (32.0 GiB): a ZFS volume (a virtual machine's disk, say): "
              "its content isn't saved, and a restore makes it again, empty\n")
        data = {"kind": "volume", "name": "rpool/data", "size_bytes": None, "partial": True, "why": self.VM["why"]}
        on = {"kind": "filesystem", "name": "/dev/zvol/rpool/data", "fstype": "ext4", "volume": "rpool/data", "file": "/srv",
              "why": "fstab: /srv is on the ZFS volume rpool/data, and volumes aren't opened: not backed up"}
        rc, out, result = self.volumes(self.VM, self.SWAP, data, on)
        self.assertIn("NOT saved, so this backup will be PARTIAL:\n  " + vm +
                      "  the content of the ZFS volume rpool/data: a ZFS volume (a virtual machine's disk, say): its content isn't saved; "
                      "/srv is on it, and a restore makes it again, empty\n\n"
                      "Never saved, and that is no fault:\n  rpool/swap (volume): a ZFS volume for swap: nothing to back up\n" +
                      self.OTHER + "  what is in swap\n", out)
        self.assertIn("RESULT: PARTIAL.  What is in the backup was read back from the stick, but it lacks:\n  " + vm, out)
        self.assertEqual(out.count("/srv"), 2, out)
        self.assertEqual(rc, 3, out)
        # Neither left out by choice, nor unreadable, nor not open.
        self.assertIn("\nTAGS --tag excluded:rpool/vm\\0401 --tag excluded:rpool/data\n", out)
        self.assertNotIn("DIFFER", out)
        self.assertNotIn("you left it out", out)
        self.assertEqual(result.splitlines()[0], "PARTIAL")
        self.assertIn("\nZFS volumes not backed up: rpool/vm 1 (32.0 GiB) and rpool/data\n", result)

    def test_no_zfs_volume_or_only_swap_is_no_lack(self):
        for rows, said in ((), ""), ((self.SWAP,), "  rpool/swap (volume): a ZFS volume for swap: nothing to back up\n"):
            rc, out, result = self.volumes(*rows)
            self.assertIn("Never saved, and that is no fault:\n" + said + self.OTHER + "  what is in swap\n", out)
            self.assertNotIn("PARTIAL", out + result)
            self.assertIn("RESULT: PASS", out)
            self.assertIn("\nTAGS \n", out)
            self.assertNotIn("ZFS volumes", result)
            self.assertEqual(rc, 0, out)

    def test_a_boot_environment_isnt_saved(self):
        # The user, 2027-01-02: one whose files aren't in the backup, and a dataset of one that is.
        rows = [{"kind": "boot_environment", "name": "rpool/ROOT/old", "size_bytes": 2 * GIB, "partial": True,
                 "datasets": ["rpool/ROOT/old", "rpool/ROOT/old/var"],
                 "why": "its files aren't saved (org.zfsbootmenu:active=off hides it from the boot menu)"},
                {"kind": "dataset", "name": "rpool/ROOT/new/my var", "boot_environment": "rpool/ROOT/new", "partial": True,
                 "why": "its files aren't saved (canmount=noauto, mountpoint=none)"}]
        said = ("  the boot environment rpool/ROOT/old (2.0 GiB): its files aren't saved (org.zfsbootmenu:active=off "
                "hides it from the boot menu), and a restore makes it again, empty\n"
                "  the ZFS dataset rpool/ROOT/new/my var: its files aren't saved (canmount=noauto, mountpoint=none), "
                "and a restore makes it again, empty\n")
        rc, out, result = self.volumes(*rows)
        self.assertIn("NOT saved, so this backup will be PARTIAL:\n" + said + "\nNever saved, and that is no fault:\n" + self.OTHER, out)
        self.assertIn("RESULT: PARTIAL.  What is in the backup was read back from the stick, but it lacks:\n" + said, out)
        self.assertIn("\nTAGS --tag excluded:rpool/ROOT/old --tag excluded:rpool/ROOT/new/my\\040var\n", out)
        self.assertNotIn("DIFFER", out)
        self.assertEqual((rc, result.splitlines()[0]), (3, "PARTIAL"), out)
        self.assertIn("\nboot environments not backed up: rpool/ROOT/old (2.0 GiB)\nZFS datasets not backed up: rpool/ROOT/new/my var\n", result)

    def test_a_dataset_or_a_pools_disk_isnt_saved(self):
        # As the FreeBSD stick has it: what nothing mounts is a lack, unless it is known to hold no files.
        rows = [{"kind": "dataset", "name": "rpool/docker", "size_bytes": GIB, "partial": True, "holds_files": True,
                 "why": "this PC doesn't mount it at its start (mountpoint=none): its files aren't saved"},
                {"kind": "dataset", "name": "rpool/secret", "partial": True, "holds_files": None,
                 "why": "this PC doesn't mount it at its start (canmount=off, mountpoint=none): it can't be looked into, and isn't saved"},
                {"kind": "filesystem", "name": "/dev/vdb1", "fstype": "zfs_member", "partial": True,
                 "why": "its ZFS label can't be read"}]
        said = ("  the ZFS dataset rpool/docker (1.0 GiB): this PC doesn't mount it at its start (mountpoint=none): its files "
                "aren't saved, and a restore makes it again, empty\n"
                "  the ZFS dataset rpool/secret: this PC doesn't mount it at its start (canmount=off, mountpoint=none): it "
                "can't be looked into, and isn't saved, and a restore makes it again, empty\n"
                "  the disk or partition /dev/vdb1: its ZFS label can't be read, and a restore doesn't make its pool again\n")
        rc, out, result = self.volumes(*rows)
        self.assertIn("NOT saved, so this backup will be PARTIAL:\n" + said + "\nNever saved, and that is no fault:\n" + self.OTHER, out)
        self.assertIn("but it lacks:\n" + said, out)
        self.assertIn("\nTAGS --tag excluded:rpool/docker --tag excluded:rpool/secret --tag excluded:/dev/vdb1\n", out)
        self.assertNotIn("DIFFER", out)
        self.assertEqual((rc, result.splitlines()[0]), (3, "PARTIAL"), out)
        self.assertIn("\nZFS datasets not backed up: rpool/docker (1.0 GiB) and rpool/secret\nZFS disks or partitions not backed up: /dev/vdb1\n", result)

    def test_a_btrfs_subvolume_isnt_saved(self):
        # The user, 2027-01-02: one that nothing mounts is a lack; not a snapshot, nor one that holds no files.
        rows = [{"kind": "subvolume", "name": "@old data", "fs": "u", "id": 300, "snapshot": False, "holds_files": True, "partial": True,
                 "why": "this PC doesn't mount it: its files aren't saved"},
                {"kind": "subvolume", "name": "@", "fs": "u", "id": 301, "snapshot": False, "holds_files": False, "partial": False,
                 "why": "this PC doesn't mount it: it holds no files"},
                {"kind": "subvolume", "name": "@snap", "fs": "u", "id": 302, "snapshot": True, "partial": False,
                 "why": "a snapshot that this PC doesn't mount: not backed up"}]
        said = ("  the btrfs subvolume @old data: this PC doesn't mount it: its files aren't saved, and a restore makes it "
                "again, empty\n")
        no_fault = ("\nNever saved, and that is no fault:\n  @ (subvolume): this PC doesn't mount it: it holds no files\n"
                    "  @snap (subvolume): a snapshot that this PC doesn't mount: not backed up\n" + self.OTHER)
        rc, out, result = self.volumes(*rows)
        self.assertIn("NOT saved, so this backup will be PARTIAL:\n" + said + no_fault, out)
        self.assertIn("but it lacks:\n" + said, out)
        self.assertIn("\nTAGS --tag excluded:@old\\040data\n", out)
        self.assertEqual((rc, result.splitlines()[0]), (3, "PARTIAL"), out)
        self.assertIn("\nbtrfs subvolumes not backed up: @old data\n", result)
        rc, out, result = self.volumes(*rows[1:])
        self.assertIn(no_fault, out)
        self.assertEqual((rc, result.splitlines()[0]), (0, "PASS"), out)
        self.assertNotIn("PARTIAL", out + result)

    def test_what_couldnt_be_listed_may_be_missing(self):
        # The user, 2027-01-02: PASS means complete.
        for kind, tag, what in (("volume", "volumes", "the content of any ZFS volumes in rpool, tank (virtual machines' disks, say)"),
                                ("boot_environment", "boot-environments", "the files of any other boot environments in rpool, tank")):
            rc, out, result = self.volumes({"kind": kind, "name": "rpool, tank", "unlisted": True, "partial": True,
                                            "why": "they can't be listed (exit 1: I/O error)"})
            said = f"  {what}: they can't be listed (exit 1: I/O error)\n"
            self.assertIn("NOT saved, so this backup will be PARTIAL:\n" + said + "\nNever saved", out)
            self.assertIn("but it lacks:\n" + said, out)
            self.assertIn(f"\nTAGS --tag unlisted:{tag}\n", out)
            self.assertNotIn("DIFFER", out)
            self.assertEqual((rc, result.splitlines()[0]), (3, "PARTIAL"), out)
            self.assertIn(f"\nnot listed, so not backed up: any {tag.replace('-', ' ')} in rpool, tank\n", result)

    def test_what_the_systems_own_bko_holt_loses(self):
        (self.t / "src" / ".bko-holt").mkdir()
        raw = "STOREPY=raw_of; raw_of() { echo raw_volumes=yes; }"
        self.assertIn("  what an older backup or restore left in the folder /.bko-holt: system.json", self.screen(raw))
        self.assertIn("  the folder /.bko-holt, which an older backup or restore left", self.screen("STOREPY=raw_of; raw_of() { echo no; }"))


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

    def test_a_disk_that_stays_mounted_is_said(self):
        out = self.end("""WROTE=no OWN_MNT=yes CFG=/c REASON=x
unbind() { :; }; release_src() { :; }; release_mnt() { :; }; findmnt() { [[ $* == *"$SRC"* ]]; }; umount() { echo busy; return 32; }""")[1]
        self.assertIn("THE INTERNAL DISKS AREN'T ALL CLOSED (they can't be unmounted, see the log): reboot the stick before using them\n", out)
        r = self.go("echo /dev/vda2 >$RUN/ro-parts; findmnt() { return 1; }; blockdev() { return 1; }; ro_release")
        self.assertIn("/dev/vda2 stays read-only until this PC is started again", r.stdout)

    def test_no_pass_for_a_stick_that_isnt_there_at_the_end(self):
        # Pulled out once the result is known: words, exit status and no power off agree.
        gone = """LOG_REST=$WORK/rest WROTE=yes STORING=yes SNAP_CHECKED=yes SNAP_ID=abc OWN_MNT=yes ON_STICK=yes MDIR=/b/m CFG=/c STICK=sdb
unbind() { :; }; release_src() { :; }; release_mnt() { :; }; btrfs() { :; }; umount() { :; }; systemctl() { echo POWEROFF; }
mkdir -p $SYSFS/class/block/sdb; echo 7 >$SYSFS/class/block/sdb/diskseq; STICK_SEQ=7 POWEROFF=yes FLUSHES=yes
STOREPY=store; store() { echo "$*" >>$WORK/store; [[ ! -e $WORK/eio ]] || { echo "Input/output error"; return 5; }; }; sleep() { echo "$*" >>$WORK/slept; }
"""
        rm = "sync() { rm -r $SYSFS/class/block/sdb; }"
        for how, want in ((rm, "the stick was taken out before it said that it has all"), ("sync() { echo 8 >$SYSFS/class/block/sdb/diskseq; }", "the stick was taken out before"),
                          ("touch $WORK/eio", "the stick didn't say that it has all that was written to it (Input/output error)"),
                          ("touch $WORK/eio; FLUSHES=no", "the stick didn't say that it has all that was written to it (Input/output error)"),
                          ("btrfs() { echo \"ERROR: Could not sync filesystem at '/b': Input/output error\" >&2; return 1; }; findmnt() { [[ $* == *' /b'* ]]; }",
                           "the stick didn't take all that was written to it (Input/output error)")):
            (self.t / "work" / "eio").unlink(missing_ok=True)
            # And where something else failed since the backup was marked as checked: the stick
            # may not have the mark, so nothing says that the backup is good.
            for result in ("PASS", "PARTIAL", "FAIL"):
                end = "REASON='the README failed.'; (exit 1)" if result == "FAIL" else "(exit 0)"
                rc, out = self.end(f"SYSFS={self.t}/sys; {gone}{how}; RESULT={result}; {end}")
                self.assertEqual(rc, 1, (how, out))
                self.assertIn("RESULT: FAIL.  Don't rely on this backup: " + ("the README failed.  And then " if result == "FAIL" else "") + want, out)
                self.assertNotIn("marked as checked", out)
                # To be put back in only where it is gone.
                self.assertIn("Put it back in, start the PC from it, and back up again.\n" if "taken out" in want else
                              "Try again, and use another stick if it happens again.\n", out)
                self.assertEqual("Put it back in" in out, "taken out" in want, out)
                for no in ("PASS", "PARTIAL", "turn this PC off", "POWEROFF", "is good"):
                    self.assertNotIn(no, out, how)
                self.assertIn("RESULT: FAIL.", (self.t / "work" / "run.log").read_text())
        (self.t / "work" / "eio").unlink(missing_ok=True)
        # A failure after the mark, and a stick that says it has all: the backup is good.
        rc, out = self.end(f"SYSFS={self.t}/sys; {gone}REASON='the README failed'; (exit 1)")
        self.assertIn("RESULT: FAIL, but the backup itself is good", out)
        # Gone when that failure came: the stick never confirmed the mark.
        rc, out = self.end(f"SYSFS={self.t}/sys; {gone}rm -r $SYSFS/class/block/sdb; REASON='the README failed'; (exit 1)")
        self.assertIn("RESULT: FAIL.  Don't rely on this backup: the stick isn't there any more.", out)
        self.assertNotIn("good", out)
        rc, out = self.end(f"SYSFS={self.t}/sys; {gone}RESULT=PASS; (exit 0)")
        self.assertEqual((rc, "POWEROFF" in out, "RESULT: PASS" in out), (0, True, True), out)
        # A dry run wrote nothing: nothing of it is to be confirmed.
        self.assertIn("DRY RUN", self.end(f"SYSFS={self.t}/sys; {gone}{rm}; RESULT=DRY; (exit 0)")[1])

    def test_a_stick_that_cant_say_that_it_has_all(self):
        # RCS: what each flush gives: after YES, and at the end.
        state = f"""SYSFS={self.t}/sys; mkdir -p $SYSFS/class/block/sdb; : >$WORK/slept; : >$WORK/store; WROTE=no STICK=sdb MDIR=/b/m; trap finish EXIT
STOREPY=store; store() {{ echo "$*" >>$WORK/store; echo "its words"; return $(sed -n "$(wc -l <$WORK/store)p" <<<"${{RCS// /$'\n'}}"); }}; sleep() {{ echo "$*" >>$WORK/slept; }}
"""
        wrote = "ask_flush; WROTE=yes STORING=yes SNAP_CHECKED=yes SNAP_ID=abc ON_STICK=yes"
        says, waits = "This stick can't confirm that it has everything. This run waited 10 seconds for it at the end.", "waiting 10 seconds for it."
        for rcs, result, end, wait in (("3 3", "PASS", 0, True), ("3 3", "PARTIAL", 3, True), ("0 0", "PASS", 0, False), ("4 4", "PASS", 0, False),
                                       # Good at a later try, and what was written last reads back.
                                       ("7 7", "PASS", 0, False), ("7 0", "PASS", 0, False),
                                       # An error at the end is never a PASS, whatever it said after YES.
                                       ("0 5", "PASS", 1, False), ("3 5", "PASS", 1, False), ("7 5", "PARTIAL", 1, False), ("0 6", "PASS", 1, False), ("3 6", "PASS", 1, False), ("0 8", "PASS", 1, False), ("3 8", "PASS", 1, False),
                                       ("4 3", "PASS", 0, True)):
            got, out = self.end(f"RCS='{rcs}'; {state}{wrote}; RESULT={result}; read_late() {{ echo READ >>$WORK/slept; }}; exit 0")
            out = " ".join(out.split())
            self.assertEqual(got, end, (rcs, out))
            self.assertEqual((says in out, waits in out, (self.t / "work" / "slept").read_text()),
                             (wait, wait, ("10\n" if wait else "") + ("READ\n" if rcs[-1] in "37" else "")), (rcs, out))
            self.assertEqual("Don't rely on this backup: the stick didn't say that it has all that was written to it (its words). Try again" in out, end == 1, (rcs, out))
            self.assertEqual((self.t / "work" / "store").read_text(), "flush /dev/sdb ask\nflush /dev/sdb all\n")
        # The stick's own error after YES: nothing is written to such a stick.
        got, out = self.end(f"RCS='5 0'; {state}{wrote}; RESULT=PASS; exit 0")
        self.assertEqual(got, 1)
        self.assertIn("STOPPED: the stick reports an error of its own: its words.  Try again, and use another stick if it happens again.\nNothing was written", out)
        self.assertIn("STOPPED: the stick doesn't answer as it should: its words.  Try again", self.end(f"RCS='6 0'; {state}{wrote}; RESULT=PASS; exit 0")[1])
        # What was written last isn't on the stick after a reset, or not as it was.
        for end, want in (("exit 0", "Don't rely on this backup: what was written last doesn't read back from the stick as it was. Try again"),
                          ("REASON=x; exit 1", "Don't rely on this backup: x. And then what was written last doesn't read back")):
            got, out = self.end(f"RCS='0 7'; {state}{wrote}; RESULT=PASS; read_late() {{ LATE_WHY=\"what was written last doesn't read back from the stick as it was\"; return 1; }}; {end}")
            self.assertEqual(got, 1)
            self.assertIn(want, " ".join(out.split()))
        # "Done", and then "no such command": one of the two isn't so.
        for first in 0, 7:
            got, out = self.end(f"RCS='{first} 3'; {state}{wrote}; RESULT=PASS; read_late() {{ :; }}; exit 0")
            self.assertEqual(got, 1, out)
            self.assertIn("Don't rely on this backup: the stick said before that it has all that was written to it, and now that it has no such command. Try again", " ".join(out.split()))
        # The same unclear answer each time: without a terminal it stops before the first write,
        # unless it is told not to; that very answer then counts as no such command, no other.
        out = " ".join(self.end(f"RCS='8 0'; {state}{wrote}; RESULT=PASS; exit 0")[1].split())
        self.assertIn("STOPPED: this stick can't confirm that it has saved everything: its words. Use another stick, or add --accept-unconfirmed: "
                      "the backup is then still read back and checked. Nothing was written", out)
        for rcs, unclear, end in ("8 8", None, 0), ("8 8", "its other words", 1), ("8 5", None, 1), ("8 6", None, 1), ("8 0", None, 0):
            got, out = self.end(f"RCS='{rcs}'; ACCEPT=yes; {state}{wrote}; {f'UNCLEAR={chr(34)}{unclear}{chr(34)};' if unclear else ''} RESULT=PASS; read_late() {{ :; }}; exit 0")
            out = " ".join(out.split())
            self.assertIn("This stick can't confirm that it has saved everything: its words. The backup will still be read back and checked.", out)
            self.assertEqual((got, says in out, "RESULT: PASS" in out), (end, (rcs, end) == ("8 8", 0), end == 0), (rcs, out))
        # A dry run writes nothing, and asks nothing.
        self.assertNotIn("waiting", self.end(f"RCS=3; {state}RESULT=DRY; exit 0")[1])
        # A failure after the mark: with such a stick nothing says that the backup is good.
        out = " ".join(self.end(f"RCS='3 3'; {state}{wrote}; read_late() {{ :; }}; REASON=x; exit 1")[1].split())
        self.assertIn("RESULT: FAIL, after the backup was read back and marked as checked. What failed: x. Nothing was written to this PC's disks. " + says, out)
        self.assertNotIn("good", out)
        out = self.end(f"RCS='3 3'; {state}{wrote} SNAP_CHECKED=no REASON=x; exit 1")[1]
        self.assertNotIn("can't confirm", out)
        self.assertLess(TEXT.index("|| die \"YES wasn't typed\""), TEXT.index("\nask_flush\n"))
        self.assertLess(TEXT.index("\nask_flush\n"), TEXT.index("# ---- 5. The stick, first run only"))

    def test_what_was_written_last_is_read_again(self):
        b = self.t / "bk"
        (b / "m" / "repo" / "snapshots").mkdir(parents=True)
        for f in "m/repo/snapshots/old", "m/repo/packs":
            (b / f).write_text("x")
        make = f"BK={b} MDIR={b}/m P4=/dev/sdb4 STICK=sdb; : >$WORK/checked; sleep 0.1; echo a >$BK/restorable.json; echo b >$MDIR/run.log; echo c >$MDIR/repo/snapshots/new; LATE=$(late_files)"
        again = "blockdev() { echo \"blockdev $*\" >>$WORK/seen; }; mount() { echo \"mount $*\" >>$WORK/seen; %s; }; umount() { echo umount >>$WORK/seen; }; part_held() { return %d; }; release_store_mounts() { :; }; release_mnt() { :; }; sleep() { :; }; : >$WORK/seen; read_late; echo RC=$?; echo \"$LATE_WHY\""
        late = self.go(f"{make}; " + again % (":", 1) + "; echo \"$LATE\"").stdout
        self.assertIn("RC=0", late)
        self.assertEqual([x in late for x in ("restorable.json", "run.log", "snapshots/new", "snapshots/old", "packs")], [True] * 4 + [False])
        self.assertEqual((self.t / "work" / "seen").read_text(), f"blockdev --flushbufs /dev/sdb\nmount -t btrfs -o ro,noatime /dev/sdb4 {b}\numount\n")
        for lost in "echo z >$BK/restorable.json", "rm $MDIR/repo/snapshots/new", ": >$MDIR/run.log":
            self.assertIn("RC=1\nwhat was written last doesn't read back from the stick as it was\n", self.go(f"{make}; " + again % (lost, 1)).stdout, lost)
        # Where it can't be done, it says why, and not that it is different.  (A program that
        # holds the partition: that would read this PC's memory.)
        for more, mount, held, why in (("", ":", 0, "a program or a shell holds its partition 4"), ("", "return 32", 1, "its partition 4 can't be mounted"),
                                       ("LATE=; ", ":", 1, "what it was isn't known (see the log)")):
            self.assertIn(f"RC=1\nwhat was written last can't be read back from the stick: {why}\n", self.go(f"{make}; {more}" + again % (mount, held)).stdout)
        self.assertIn('read_late || stick_gone || unconfirmed "$LATE_WHY"', function(TEXT, "confirm_stick"))
        self.assertRegex(TEXT, r"(?s)\nfar_run check .*?\n: >\"\$WORK/checked\".*?FIRST_ID=.*?tag --add .*?tag --remove bko-unchecked")
        self.assertRegex(function(TEXT, "finish"), r"(?s)LOG=/dev/null\n.*! kept \|\| LATE=\$\(late_files .*?\n *why=\$\(btrfs filesystem sync")

    def test_the_first_write_counts_as_one(self):
        # BACKOTTER mounted to write to it: no "Nothing was written" from there on.
        part = between('    must umount "$CFG"\n', "    if [[ -z $STICK_ID ]]; then")
        r = self.go(f"CFG=/c CONFIG_DEV=/dev/sdb3; trap finish EXIT; umount() {{ :; }}; mount() {{ return 32; }}\n{part}")
        self.assertIn("RESULT: FAIL.", r.stdout)
        self.assertNotIn("Nothing was written: the stick", r.stdout)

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


class Stops(Base):
    """Ctrl-C, a full stick, a stick that is pulled out."""

    def test_ctrl_c(self):
        for sig, who in (("INT", "you (Ctrl-C)"), ("TERM", "a signal (TERM)"), ("HUP", "a signal (HUP)")):
            r = self.go(f"trap finish EXIT; stop_traps; STEP='the step'; kill -{sig} $$; sleep 1; echo WENT ON")
            self.assertEqual(r.returncode, 1)
            self.assertIn(f"\nStopping...\n\nSTOPPED: stopped by {who}.\nNothing was written", r.stdout)
            self.assertNotIn("WENT ON", r.stdout)
            self.assertIn("interrupted during: the step", (self.t / "work" / "run.log").read_text())
        self.assertNotIn('die "interrupted during', TEXT)

    def test_stopped_while_it_saves(self):
        r = self.go("WROTE=yes STORING=yes; trap finish EXIT; stop_traps; df() { echo 0; }; kill -INT $$; sleep 1")
        self.assertIn("RESULT: FAIL.  Don't rely on this backup: stopped by you (Ctrl-C).\nWhat it stored so far stays", r.stdout)

    DISK = "mkdir -p $SYSFS/class/block/sdb; STICK=sdb WROTE=yes STORING=yes BK=/b OWN_MNT=no REASON='rustic-bko failed (exit 1)'\n"

    def test_a_full_stick(self):
        full = ("RESULT: FAIL.  Don't rely on this backup: the stick is full.  Use a larger stick, or leave a folder out: "
                "type this in the stick's Shell (menu item 1): bko-stick-backup --exclude FOLDER.\n")
        for how in ("df() { printf 'Avail\\n4096\\n'; }", "df() { printf 'Avail\\n9999999999\\n'; }; echo 'Error: No space left on device (os error 28)' >>$LOG"):
            r = self.go(f"SYSFS={self.t}/sys; {self.DISK}{how}; trap - EXIT; finish")
            self.assertIn(full, r.stdout)
            self.assertIn("what stopped this: rustic-bko failed (exit 1)", (self.t / "work" / "run.log").read_text())
            (self.t / "work" / "run.log").unlink()
        r = self.go(f"SYSFS={self.t}/sys; {self.DISK}df() {{ printf 'Avail\\n9999999999\\n'; }}; trap - EXIT; finish")
        self.assertIn("this backup: rustic-bko failed (exit 1).\n", r.stdout)

    def test_a_stick_pulled_out(self):
        gone = "LOG_REST=$WORK/rest ON_STICK=yes MDIR=/b/m; echo old >>$LOG; rmdir $SYSFS/class/block/sdb; trap - EXIT; finish"
        r = self.go(f"SYSFS={self.t}/sys; {self.DISK}{gone}")
        self.assertIn("RESULT: FAIL.  Don't rely on this backup: the stick isn't there any more.  Leave it in until the result; "
                      "the next run repairs what this one left on it.\n", r.stdout)
        self.assertIn(f"Logs: {self.t}/work (in RAM", r.stdout)
        self.assertRegex((self.t / "work" / "run.log").read_text(), r"(?s)^.*old\n.*what stopped this: rustic-bko failed")
        r = self.go(f"SYSFS={self.t}/sys; {self.DISK}WROTE=no; {gone}")
        self.assertIn("STOPPED: the stick isn't there any more.  Leave it in until the result.\nNothing was written", r.stdout)

    def test_a_log_that_the_stick_no_longer_takes_goes_on_in_ram(self):
        r = self.run_bash(f"PLAIN=yes LOG=/dev/full LOG_REST={self.t}/rest; say one; tell two; run echo three; LOG=/nowhere/x; say four")
        self.assertEqual((r.stdout.split("REASON=")[0], r.stderr), ("two\n", ""))
        rest = (self.t / "rest").read_text()
        self.assertRegex(rest, r"^\S+ one\n\S+ two\n\S+ \$ echo three\nthree\n\S+   exit 0 after \d+ s\n\S+ four\n$", "nothing is lost, or there twice")

    FULL = "LOG=$WORK/full; : >$LOG; chmod 444 $LOG\n"      # a log that takes no more

    def test_the_line_that_says_why_isnt_lost_with_the_log(self):
        # The first line that the log doesn't take is the one that matters.
        enospc = "fails() { echo 'Error: No space left on device (os error 28)'; return 1; }"
        r = self.go(f"""{self.FULL}LOG_REST=$WORK/rest WROTE=yes STORING=yes; df() {{ printf 'Avail\n9999999999\n'; }}
{enospc}; fails | to_log; trap - EXIT; REASON=x; (exit 1); finish""")
        self.assertIn("No space left on device", (self.t / "work" / "rest").read_text())
        self.assertIn("this backup: the stick is full.", r.stdout)

    def test_why_is_read_where_the_log_goes_on(self):
        # btrfs went read-only: the stick's log ends with the command before.
        r = self.go("""LOG_REST=$WORK/rest WROTE=yes; trap finish EXIT
run echo 'repository successfully created'; chmod 444 $LOG
ro() { echo 'Read-only file system'; return 1; }; must ro""")
        self.assertIn("this backup: ro failed (exit 1): Read-only file system.\n", r.stdout)
        r = self.go("""LOG_REST=$WORK/rest WROTE=yes STORING=yes; df() { printf 'Avail\n9999999999\n'; }; trap finish EXIT
echo 'write: No space left on device' >$LOG_REST; (exit 1); exit 1""")
        self.assertIn("this backup: the stick is full.", r.stdout)

    def test_a_command_goes_on_when_no_log_takes_its_words(self):
        r = self.run_bash("PLAIN=yes LOG=/dev/full LOG_REST=/dev/full; run seq 200000; echo \"RC=$RUN_RC\"")
        self.assertIn("RC=0\n", r.stdout)

    def test_a_full_run_hides_no_reason(self):
        # (The disk in RAM is full: nothing there can be written.)
        r = self.go("WROTE=yes REASON='the disk failed' WORK=/nowhere LOG=/nowhere/log LOG_REST=/nowhere/rest; trap - EXIT; (exit 1); finish")
        self.assertIn("RESULT: FAIL.  Don't rely on this backup: the disk failed.\n", r.stdout)

    def test_btrfs_without_room_for_its_records_is_full(self):
        usage = """btrfs() {{ printf 'Overall:\n    Device unallocated:\t\t%s\n    Global reserve:\t\t 5832704\t(used: 0)\n' {free}
printf '\nData,single: Size:9000000000, Used:8000000000 (88%%)\n\nMetadata,DUP: Size:268435456, Used:{used} (97.00%%)\n'; }}"""
        for free, used, want in ((1048576, 260000000, True), (1 << 30, 260000000, False), (1048576, 100000000, False)):
            r = self.go(f"df() {{ printf 'Avail\n900000000\n'; }}; {usage.format(free=free, used=used)}; stick_full && echo FULL")
            self.assertEqual("FULL" in r.stdout, want, (free, used))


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


class OnTerminal(Base):
    """The same on a terminal: folded lines, pages, and keys typed ahead."""

    def tty(self, snippet, rows=25, cols=80, keys=(), state="", typed="", ctty=False):
        """What the screen gets, its lines ended by \\n.  KEYS: (what it shows, what is typed
        then).  TYPED is typed before anything runs.  A page is gone on from with Enter."""
        exe(self.t / "s.sh", f"""set -uo pipefail
export LC_ALL=C.UTF-8 PATH={self.t}/bin:$PATH
. {stacks.LIB}
RUN={self.t}/run WORK={self.t}/work LOG={self.t}/work/run.log LOGDIR={self.t}/work BIN={self.t}/bin SRC={self.t}/src THIS=bko-stick-backup
STEP=test REASON=
{"".join(function(TEXT, n) for n in self.FNS)}
{self.STATE}{state}
{snippet}
""")
        main, side = pty.openpty()
        if rows:
            fcntl.ioctl(side, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        os.write(main, typed.encode())
        p = subprocess.Popen([BASH, str(self.t / "s.sh")], stdin=side, stdout=side, stderr=side, start_new_session=True,
                             preexec_fn=(lambda: fcntl.ioctl(0, termios.TIOCSCTTY, 0)) if ctty else None)
        os.close(side)
        out, keys, at, pages, end = b"", list(keys), 0, 0, time.monotonic() + 40
        while time.monotonic() < end:
            if select.select([main], [], [], 0.2)[0]:
                try:
                    data = os.read(main, 65536)
                except OSError:     # the other side is closed
                    break
                out += data
            elif p.poll() is not None:
                break
            if out.count(b"-- Enter: go on --") > pages:
                pages += 1
                time.sleep(0.4)
                os.write(main, b"\n")
            if keys and keys[0][0].encode() in out[at:]:
                at = out.index(keys[0][0].encode(), at) + len(keys[0][0])
                time.sleep(0.4)
                os.write(main, keys.pop(0)[1].encode())
        p.kill()
        p.wait()
        os.close(main)
        out = out.decode().replace("\r\n", "\n")
        self.assertNotRegex(out, "unbound|not found|syntax error")
        return out

    def test_lines_are_folded_at_words(self):
        full = ("RESULT: FAIL.  Don't rely on this backup: the stick is full.  Use a larger stick, or leave a folder out: "
                "type this in the stick's Shell (menu item 1): bko-stick-backup --exclude FOLDER.")
        self.assertEqual(self.tty(f'tell "{full}"'), """\
RESULT: FAIL.  Don't rely on this backup: the stick is full.  Use a larger
stick, or leave a folder out: type this in the stick's Shell (menu item 1):
bko-stick-backup --exclude FOLDER.
""")
        # A terminal that doesn't say how wide it is, and a wide one.
        self.assertEqual(self.tty(f'tell "{full}"', rows=0), self.tty(f'tell "{full}"'))
        self.assertEqual(self.tty(f'tell "{full}"', cols=250), full + "\n")
        # The log has it whole, and so has a file.
        self.assertIn(full + "\n", (self.t / "work" / "run.log").read_text())
        self.assertIn(full + "\n", self.go(f'tell "{full}"').stdout)

    def test_a_list_and_what_isnt_broken(self):
        out = self.tty("""tell "  Partition 4 will be added to the stick for the backups (50.0 GiB).  Partitions 1 to 3 stay as they are."
tell "      /srv/a folder with a very long name/and a file in it that is long.txt: I/O error (os error 5), and more words"
whole "/home/My own data"; tell "1234567890 1234567890 1234567890 1234567890 1234567890 12345 in /home/My own data, and so on"
tell "what helps, say on the PC itself, where it was made, by its name alone: lvchange --setactivationskip n pve/vm-1"
tell "  /dev/nvme0n1 (Samsung SSD 990 PRO with Heatsink 2TB, 1.8T, serial S7KHNJ0W123456X): on USB, or an SD card" """)
        self.assertEqual(out, """\
  Partition 4 will be added to the stick for the backups (50.0 GiB).  Partitions
    1 to 3 stay as they are.
      /srv/a folder with a very long name/and a file in it that is long.txt: I/O
        error (os error 5), and more words
1234567890 1234567890 1234567890 1234567890 1234567890 12345 in
/home/My own data, and so on
what helps, say on the PC itself, where it was made, by its name alone:
lvchange --setactivationskip n pve/vm-1
  /dev/nvme0n1 (Samsung SSD 990 PRO with Heatsink 2TB, 1.8T, serial
    S7KHNJ0W123456X): on USB, or an SD card
""")
        self.assertIn("  /mnt/My big old disk", self.tty("""EXCL=("/mnt/My big old disk, the one that has all of the pictures and films") STICK=sdb
whole "${EXCL[@]}"; confirm_screen | to_screen""").replace("what is in ", ""))

    SIX = "STICK=sdg DRY=no INTERNAL=(nvme0n1 nvme1n1 sda sdb sdc sdd) NEW_PART=yes NEW_REPO=yes STICK_ID= EXCL=(/home) NEVER=(a b c d e f g h)\n"

    def yes_screen(self, out, rows):
        """What is on a screen of ROWS lines when YES is asked."""
        return "\n".join(out[:out.index("Type YES")].split("\n")[-rows:])

    # (The stick there is none: its flush is asked for elsewhere.)
    ASK = "ask_flush() { :; }\n" + between("\nshow_confirm\n", '[[ ${#EXCL[@]} -eq 0 ]] || say "LEAVING')

    def test_a_long_confirm_screen(self):
        out = self.tty("trap finish EXIT\n" + self.ASK + "\necho WENT ON", state=self.SIX, keys=[("Type YES to start: ", "YES\n")])
        self.assertIn("WENT ON", out)
        self.assertEqual(out.count("-- Enter: go on --"), 2)
        # No page is higher than the terminal.
        for page in out.split("-- Enter: go on --")[:2]:
            self.assertLessEqual(page.count("\n"), 25)
        seen = self.yes_screen(out, 25)
        for want in ("Its disks, which are only read", "/dev/nvme0n1 (", "/dev/sdd (", "The stick: /dev/sdg", "Partition 4 will be added",
                     "This backup will be PARTIAL."):
            self.assertIn(want, seen)
        # The log has it once, and no pages.
        log = (self.t / "work" / "run.log").read_text()
        self.assertEqual((log.count("Its disks,"), log.count("go on"), log.count("Once more")), (1, 0, 0))
        # So many disks that even that is too long: by name.
        many = "INTERNAL=(" + " ".join(f"sda{c}" for c in "abcdefghijklmnopqrstuvwxyz") + ")"
        seen = self.yes_screen(self.tty(self.ASK, state=self.SIX + many, keys=[("Type YES to start: ", "no\n")]), 25)
        for want in ("/dev/sdaa, /dev/sdab", "/dev/sdaz", "The stick: /dev/sdg"):
            self.assertIn(want, seen)

    def test_one_that_fits_is_shown_as_it_is(self):
        for rows in (40, 0):
            out = self.tty(self.ASK, rows=rows, state="STICK=sdb DRY=no", keys=[("Type YES to start: ", "no\n")])
            self.assertNotIn("go on", out)
            self.assertEqual(out.count("Its disks,"), 1)
        self.assertEqual(self.go(self.ASK, state=self.SIX, stdin="YES\n").stdout.count("Its disks,"), 1, "piped: no pages")
        # A dry run asks nothing at its end.
        out = self.tty(self.ASK, state=self.SIX + "DRY=yes")
        self.assertEqual((out.count("go on"), out.count("Its disks,")), (1, 1), out)

    def test_a_password_typed_ahead_is_none(self):
        # Before the question, between two tries, and a passphrase.
        for ask in ('read_password "A: " a; sleep 0.3; read_password "B: " b', 'ask_passphrase A $RUN/a 0; sleep 0.3; ask_passphrase B $RUN/b 1; a=$(<$RUN/a) b=$(<$RUN/b)'):
            out = self.tty(f'sleep 0.5; {ask}; echo "GOT [$a] [$b]"; stty -a', typed="\nearly\n hal",
                           keys=[("A: ", " on e\nbetween\n\nhalf"), ("B: ", "two\n")])
            self.assertIn("GOT [ on e] [two]\n", out)
            self.assertNotIn("between", out)
            self.assertRegex(out, r"(?<!-)\becho\b")
        # bko-stick-restore's passphrases: a kept header's, and a volume's made anew, twice.
        text = (SCRIPT.parent / "bko-stick-restore").read_text()
        own = "".join(function(text, n) for n in ("key_old", "key_new", "key_note", "key_bytes", "new_keyfile"))
        for ask, keys in (("key_old root root $WORK/h", [("had: ", " on e\n")]),
                          ("key_new root root luks 1 99", [("for root: ", " on e\nbetween\n"), ("same again: ", " on e\n")])):
            out = self.tty(f'{own}TYPED=() PPF=() NK=0 NOTED=no; echo h >$WORK/h; say() {{ :; }}; cryptsetup() {{ :; }}; key_test() {{ [[ $(<"$1") == " on e" ]]; }}\n'
                           f'sleep 0.5; {ask}; echo "GOT [$(<"$KEYFILE")]"; stty -a', typed="\nearly\n hal", keys=keys)
            self.assertIn("GOT [ on e]\n", out)
            self.assertNotIn("between", out)
            self.assertEqual(out.count(" on e"), 1, out)
            self.assertRegex(out, r"(?<!-)\becho\b")
        self.assertNotRegex(text, r"\bread( -r)? -s")
        # Piped: as it comes.
        self.assertIn("GOT [x ] [y]", self.go('read_password "A: " a; read_password "B: " b; echo "GOT [$a] [$b]"', stdin="x \ny\n").stdout)

    def test_the_echo_is_off_before_the_question_and_comes_back(self):
        echo = "stty -a | grep -o -- '-*echo ' | sed 's/^/ECHO: /'"
        out = self.tty(f'drop_typed() {{ {echo}; }}\nread_password "A: " a; {echo}', keys=[("A: ", "x\n")])
        self.assertEqual(re.findall(r"ECHO: (\S+)", out), ["-echo", "echo"])
        self.assertLess(out.index("-echo"), out.index("A: "))
        # No answer (Ctrl-D), and Ctrl-C, here and in bko-stick-restore.
        for key, drop in ("\x04", ""), ("\x03", ""), ("\x1c", ""), ("\x03", "drop_typed() { echo WAITS; read -rs -t 3 -N 99 typed; }\n"):
            out = self.tty(f"e() {{ {echo}; }}; trap e EXIT; die() {{ exit 1; }}; trap 'echo_on; exit 1' INT QUIT\n{drop}read_password 'A: ' a",
                           keys=[("WAITS" if drop else "A: ", key)])
            self.assertIn("ECHO: echo", out)
        self.assertIn("echo_on\n", function(TEXT, "stopped"))
        self.assertIn("""trap 'echo_on; die "interrupted during: $STEP"' INT TERM HUP QUIT\ntrap '' TSTP""", (SCRIPT.parent / "bko-stick-restore").read_text())

    def test_a_stick_that_gives_no_clear_answer(self):
        # Asked before the first write; keys typed ahead aren't the answer.
        ask = "STOREPY=store; store() { echo words >&3; echo WORDS; return 8; }; STICK=sdb WROTE=no; trap finish EXIT; ask_flush; RESULT=DRY; echo WENT ON $UNCLEAR"
        for ahead, key, on in ("y\n", "\n", False), ("n\n", "y\n", True), ("", "no\n", False):
            out = self.tty(ask, typed=ahead, keys=[("Enter: stop: ", key)])
            self.assertIn("words\n", out, "what it waits for is on the screen")
            self.assertIn("This stick can't confirm that it has saved everything: WORDS.  The backup will\nstill be read back and checked.\nGo on?  y: go on   Enter: stop: ", out)
            self.assertEqual(("WENT ON WORDS" in out, "STOPPED: you chose to stop" in out), (on, not on), out)

    def test_keys_typed_ahead_answer_no_question(self):
        # The restore's ERASE, its menus and its y/Enter questions too.
        for ask, ahead, key, got in (("confirm_word 'Type ERASE: ' ERASE; echo WENT ON", "ERASE\n", "no\n", "not confirmed"),
                                     ("confirm_word 'Type ERASE: ' ERASE; echo WENT ON", "no\n", "ERASE\n", "WENT ON"),
                                     ("menu '' a b; echo PICK=$PICK", "2\n", "1\n", "PICK=0")):
            out = self.tty("trap 'echo \"$REASON\"' EXIT\n" + ask, typed=ahead, keys=[(": ", key)])
            self.assertIn(got, out)
            self.assertEqual("WENT ON" in out, got == "WENT ON")
        # Piped answers stay.
        r = self.go("printf '2\\nERASE\\n' | { menu '' a b; confirm_word 'Type ERASE: ' ERASE; echo PICK=$PICK; }")
        self.assertIn("PICK=1", r.stdout)
        lines = (SCRIPT.parent / "bko-stick-restore").read_text().split("\n")
        asks = [i for i, x in enumerate(lines) if x.strip().startswith("read -r -p ")]
        self.assertEqual(len(asks), 5)
        for i in asks:
            self.assertEqual(lines[i - 1].strip(), "drop_typed", lines[i])

    def test_keys_that_stop_or_kill(self):
        # Ctrl-\\ ends the run as Ctrl-C does: its EXIT trap closes the disks.  Ctrl-Z does nothing.
        echo = "stty -a | grep -o -- '-*echo ' | sed 's/^/ECHO: /'"
        for what, end in (("stop_traps", "stopped by you"), (re.search(r"^trap 'echo_on; .*\ntrap .*TSTP", (SCRIPT.parent / "bko-stick-restore").read_text(), re.M).group(0), "interrupted during: test")):
            ask = f"e() {{ echo \"WHY $REASON\"; {echo}; }}; trap e EXIT\n{what}\nread_password 'A: ' a; echo \"GOT [$a]\""
            out = self.tty(ask, keys=[("A: ", "\x1c")], ctty=True)
            self.assertIn(f"WHY {end}", out)
            self.assertIn("ECHO: echo", out)
            out = self.tty(ask, keys=[("A: ", "x\x1ay\n")], ctty=True)     # (The terminal drops the x.)
            self.assertIn("GOT [y]", out)
            self.assertIn("ECHO: echo", out)

    def test_a_page_counts_the_rows_of_the_screen(self):
        # Paths that nothing can fold, each over several rows.
        paths = " ".join("/" + c * 300 for c in "abcdefgh")
        out = self.tty(self.ASK, state=self.SIX.replace("NEVER=(a b c d e f g h)", f"NEVER=({paths})"), keys=[("Type YES to start: ", "no\n")])
        for page in out[:out.index("Type YES")].split("-- Enter: go on --"):
            self.assertLessEqual(sum(max(1, -(-len(l) // 80)) for l in page.strip("\n").split("\n")), 24)
        for c in "abcdefgh":
            self.assertIn(c * 300, out)
        # One that is few lines, and still too high.
        out = self.tty(self.ASK, state=f"STICK=sdb DRY=no NEVER=(/{'x' * 700})", rows=25, keys=[("Type YES to start: ", "no\n")])
        self.assertIn("go on", out)

    def test_keys_typed_ahead_answer_nothing(self):
        out = self.tty("sleep 0.5; " + self.ASK + "\necho WENT ON", rows=40, state="STICK=sdb DRY=no", typed="YES\nYES\nYE",
                       keys=[("Type YES to start: ", "S\n")])
        self.assertNotIn("WENT ON", out)
        out = self.tty("sleep 0.5; " + self.ASK + "\necho WENT ON", rows=40, state="STICK=sdb DRY=no", typed="no\n",
                       keys=[("Type YES to start: ", "YES\n")])
        self.assertIn("WENT ON", out)
        out = self.tty("sleep 0.5; choose a b c; echo PICKED $PICK", typed="1\n1\n", keys=[("Choose 1-3: ", "3\n")])
        self.assertIn("PICKED 2\n", out)
        # Piped answers keep working.
        self.assertIn("WENT ON", self.go("DRY=no STICK=sdb\n" + self.ASK + "\necho WENT ON", stdin="YES\n").stdout)
        for q in ("Leave $name out?", "Choose 1-$#", "Type YES to start"):
            i = TEXT.index(q)
            self.assertIn("drop_typed\n", TEXT[i - 80:i + 120], q)


class Terminal(io.StringIO):
    def isatty(self):
        return True


class Progress(unittest.TestCase):
    """bko-store progress: what the person sees of rustic-bko --json-progress, and what the log gets."""

    def status(self, done, of=10 * GIB, left=None, secs=None):
        d = {"message_type": "status", "total_bytes": of, "bytes_done": done}
        d.update({k: v for k, v in (("seconds_remaining", left), ("seconds_elapsed", secs)) if v is not None})
        return d

    def go(self, lines, step=5, tty=True, total=None, ended=(0,), saves=True):
        import signal
        keep = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
        clock = iter(range(0, 100000, step))
        src = io.BytesIO(b"".join(x if isinstance(x, bytes) else json.dumps(x).encode() + b"\n" for x in lines))
        log, screen = io.BytesIO(), Terminal() if tty else io.StringIO()
        import tempfile
        with tempfile.NamedTemporaryFile() as err:
            try:
                self.assertEqual(store.progress(err.name, total, src, log, screen, lambda: next(clock), ended, saves), 0)
            finally:
                for s, h in keep.items():
                    signal.signal(s, h)
            return screen.getvalue(), log.getvalue().decode(), open(err.name).read()

    def test_words(self):
        w = store.far_words
        self.assertEqual(w(self.status(int(3.9 * GIB), int(10.6 * GIB), 400), None), "  36% (3.9 GiB of 10.6 GiB), about 7 minutes left")
        self.assertEqual(w(self.status(5 << 20, 0), None), "  5 MiB read so far")
        self.assertEqual(w(self.status(4096, 0), None), "  less than 1 MiB read so far")
        # (A raw volume's: rustic-bko reads a pipe, and can't tell how much comes.)
        self.assertEqual(w(self.status(GIB, 0, secs=60), 2 * GIB), "  50% (1.0 GiB of 2.0 GiB), about 1 minute left")
        self.assertEqual([store.time_words(x) for x in (0, 60, 61, 7100, 7200, 9000, 9100)],
                         ["1 minute", "1 minute", "2 minutes", "119 minutes", "2 hours", "3 hours", "3 hours"])

    def test_one_line_on_a_terminal(self):
        out, log, _ = self.go([self.status(GIB, left=90), b"[INFO] hello\n", self.status(5 * GIB, left=50), self.status(10 * GIB, left=0)])
        self.assertEqual([x.rstrip(" ") for x in out.split("\r")[1:]], [
            "  10% (1.0 GiB of 10.0 GiB), about 2 minutes left", "  50% (5.0 GiB of 10.0 GiB), about 1 minute left",
            "  100% (10.0 GiB of 10.0 GiB)".ljust(74) + "\n"])
        self.assertTrue(all(len(x.rstrip("\n")) == 74 for x in out.split("\r")[1:]))
        self.assertEqual(log, "[INFO] hello\n", "no progress in the log, and all else")

    def test_the_last_line_of_a_step_that_ended_well(self):
        end = lambda of=10 * GIB, **kw: self.go([self.status(GIB, of, 90), self.status(8 * GIB, of, 50)], **kw)[0].split("\r" if kw.get("tty", True) else "\n")[1:]
        full = "  100% (8.0 GiB of 8.0 GiB)"
        for rc in 0, 3:
            self.assertEqual([x.rstrip() for x in end(ended=(rc,))][-1], full)
        self.assertEqual(end(of=5 * GIB)[-1].rstrip(), full, "it read more than was counted")
        # A terminal or not: then it has to have said something before.
        self.assertEqual(end(tty=False, step=100)[-2:], [full, ""])
        # A failure, a stop, a program that isn't there: as the last one was.
        for rc in 1, 2, 130, 143, 127:
            out = end(ended=(rc,))
            self.assertNotIn("100%", "".join(out))
            self.assertIn("80%", out[-1])
        # The check isn't made to look whole, and 3 is a failure of it.
        self.assertEqual(end(saves=False)[-1].rstrip(), "  80% (8.0 GiB of 10.0 GiB)")
        self.assertIn("about 1 minute left", end(saves=False, ended=(3,))[-1])

    def test_not_more_than_every_4_seconds_or_a_line_a_minute(self):
        lines = [self.status(i << 20) for i in range(1, 121)]
        self.assertLessEqual(self.go(lines, step=1)[0].count("\r"), 120 // 4 + 1)
        out = self.go(lines, step=1, tty=False)[0]
        self.assertNotIn("\r", out)
        self.assertIn(out.count("\n"), (1, 2, 3))

    def test_errors_go_to_the_log_and_to_rustics_own(self):
        err = {"message_type": "error", "error": {"message": "Error: Error while backing up `/usr/bin`\nFailed (kind: io): caused by: I/O error (os error 5)"}, "during": "archival", "item": "/usr/bin"}
        out, log, own = self.go([err, {"message_type": "exit_error", "code": 3, "message": "Warning: some"}, b"{not json\n"])
        self.assertEqual(out, "")
        self.assertEqual(log, "error: archival /usr/bin: Error: Error while backing up `/usr/bin`\n"
                         "Failed (kind: io): caused by: I/O error (os error 5)\nerror: Warning: some\n{not json\n")
        # In the form that rustic-bko writes without --json-progress: unreadable_list reads that.
        self.assertEqual(own, "[WARN] - error: archival /usr/bin: I/O error (os error 5)\n")

    def test_speed(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            clock = iter((10.0, 12.0))
            self.assertEqual(store.write_speed(d, 4, lambda: next(clock)), 2 << 20)
            self.assertEqual(list(__import__("os").listdir(d)), [], "its file is removed")


class Long(Base):
    """far_run, how_long and reopen in the script."""

    def test_far_run(self):
        exe(self.t / "bin" / "rustic-bko", """#!/bin/bash
echo "ARGS $*"
echo '{"message_type":"error","error":{"message":"bad"},"during":"scan","item":"/x"}' >&2
for i in 1 2 3; do echo '{"message_type":"status","total_bytes":100,"bytes_done":50}'; done
exit 3
""")
        (self.t / "run" / "log").mkdir()
        r = self.go('FAR=yes; far_run backup - rustic-bko --no-progress --no-cache backup; echo "RC=$? $RUN_RC"')
        log = (self.t / "work" / "run.log").read_text()
        self.assertIn("RC=3 3\n", r.stdout)
        self.assertNotIn("ARGS", r.stdout)
        self.assertIn("ARGS --json-progress --progress-interval 1s --no-cache backup\nerror: scan /x: bad\n", log)
        self.assertNotIn("status", log)
        self.assertIn("exit 3 after", log)
        self.assertEqual((self.t / "run" / "log" / "backup.log").read_text(), "[WARN] - error: scan /x: bad\n")
        # An older rustic-bko, without the option: as before.
        r = self.go('FAR=no; far_run backup - rustic-bko --no-progress backup; echo "RC=$?"')
        self.assertIn("RC=3\n", r.stdout)
        self.assertIn("ARGS --no-progress backup\n", (self.t / "work" / "run.log").read_text())

    def test_the_end_as_the_script_runs_it(self):
        # (bko-store itself, its screen a terminal.)
        for what, code, want in (("backup", 0, "100% (50 MiB of 50 MiB)"), ("backup", 3, "100% (50 MiB of 50 MiB)"), ("backup", 1, "50% (50 MiB of 100 MiB)"),
                                 ("check", 0, "50% (50 MiB of 100 MiB)"), ("backup", "kill", "50% (50 MiB of 100 MiB)")):
            exe(self.t / "bin" / "rustic-bko", """#!/bin/bash
for i in 1 2; do echo '{"message_type":"status","total_bytes":104857600,"bytes_done":52428800,"seconds_remaining":9}'; sleep 1.2; done
%s""" % ("kill -TERM $$" if code == "kill" else f"exit {code}"))
            main, side = pty.openpty()
            r = subprocess.run([BASH, "-c", 'python3 "$1" progress "$2" - rustic-bko $3 3>&2', "-", str(stacks.BIN / "bko-store"), str(self.t / "e"), what],
                               stderr=side, stdout=subprocess.PIPE, env=dict(os.environ, PATH=f"{self.t}/bin:{os.environ['PATH']}"), timeout=60)
            os.close(side)
            out = os.read(main, 65536).decode()
            os.close(main)
            self.assertEqual(r.returncode, 143 if code == "kill" else code)
            self.assertIn(want, out.split("\r")[-2 if out.endswith("\r\n") else -1], out)

    # Partition 4 to be mounted read-write, while the consoles look for backups.
    MOUNTS = """P4=/dev/sdb4 BK={t}/bk PARTNO=4 WROTE=yes; trap finish EXIT; echo 0 >{t}/n; : >{t}/calls
sleep() {{ echo "sleep" >>{t}/calls; [[ ! -e {t}/ends ]] || rm -f {t}/scan {t}/ends; }}
findmnt() {{ [[ -e {t}/scan ]] && echo /run/bko-store/tty1/sdb4; }}
umount() {{ echo "umount $*" >>{t}/calls; [[ -e {t}/busy ]] && {{ echo "target is busy"; return 32; }}; rm -f {t}/scan; }}
part_held() {{ [[ -e {t}/scan || -e {t}/held ]]; }}
mount() {{
    echo "mount $*" >>{t}/calls; local n=$(<{t}/n); echo $((n + 1)) >{t}/n
    [[ ! -e {t}/again ]] || {{ rm {t}/again; : >{t}/scan; }}       # a look that came in between
    [[ ! -e {t}/scan && ! -e {t}/held && ! -e {t}/broken ]] || {{ echo "wrong fs type, bad option"; return 32; }}
}}
"""

    def mount_p4(self, *there):
        for x in "scan", "again", "busy", "ends", "held", "broken":
            (self.t / x).unlink(missing_ok=True)
        for x in there:
            (self.t / x).touch()
        r = self.go(self.MOUNTS.format(t=self.t) + "mount_p4; echo MOUNTED")
        return r.stdout, (self.t / "calls").read_text().splitlines()

    def test_a_consoles_look_for_backups_is_waited_for(self):
        rw, off = "mount -t btrfs -o noatime /dev/sdb4 %s/bk" % self.t, "umount /run/bko-store/tty1/sdb4"
        for there, calls in (((), [rw]), (("scan",), [off, rw]), (("again",), [rw, "sleep", off, rw]),
                             # It still reads there, and ends.
                             (("scan", "busy", "ends"), [off, "sleep", off, rw])):
            out, got = self.mount_p4(*there)
            self.assertIn("MOUNTED", out)
            self.assertEqual(got, calls)
        # Not for ever, and then it says what is the matter.
        out, got = self.mount_p4("scan", "busy")
        out = " ".join(out.split())
        self.assertIn("/dev/sdb4 is in use at /run/bko-store/tty1/sdb4, where a look for backups mounted it: close what uses it", out)
        self.assertEqual((got.count(off), got.count("sleep"), rw in got), (10, 9, False))

    def test_another_holder_of_partition_4_is_left_alone(self):
        out, got = self.mount_p4("held")
        self.assertIn("the stick's partition 4 can't be mounted to write to it: another program or shell has it mounted or open.", " ".join(out.split()))
        self.assertFalse([x for x in got if x.startswith("umount")])
        self.assertLessEqual(got.count("sleep"), 5)
        # A mount that fails for a reason of its own: mount's.
        out, got = self.mount_p4("broken")
        self.assertIn("mount failed (exit 32): wrong fs type, bad option", " ".join(out.split()))
        self.assertLessEqual(got.count("sleep"), 2)
        self.assertEqual(TEXT.count("    mount_p4\n"), 3, "after mkfs, at the start of the writes, and for the check")
        self.assertEqual(TEXT.count('mount -t btrfs -o noatime "$P4" "$BK"'), 2, "in mount_p4 alone")

    def test_an_error_isnt_split_by_a_line_of_progress(self):
        # Two writes to the errors, and a line of output between them, as rustic-bko's threads do.
        exe(self.t / "bin" / "rustic-bko", """#!/usr/bin/env python3
import os, sys, time
err = b'{"message_type":"error","error":{"message":"bad"},"during":"archival","item":"/x"}\\n'
for cut in (1, 20, len(err) - 1):
    os.write(2, err[:cut]); time.sleep(0.05)
    os.write(1, b'{"message_type":"status","total_bytes":100,"bytes_done":50}\\n'); time.sleep(0.05)
    os.write(2, err[cut:])
os.write(1, b"no newline at its end")
""")
        (self.t / "run" / "log").mkdir()
        r = self.go('FAR=yes; far_run backup - rustic-bko --no-progress backup; echo "RC=$?"; far_run backup - nowhere --no-progress; echo "RC=$?"')
        self.assertIn("RC=0\n", r.stdout)
        self.assertIn("RC=127\n", r.stdout)
        self.assertEqual((self.t / "run" / "log" / "backup.log").read_text(), "[WARN] - error: archival /x: bad\n" * 3)
        log = (self.t / "work" / "run.log").read_text()
        self.assertEqual(log.count("error: archival /x: bad\n"), 3)
        self.assertNotIn("message_type", log)
        self.assertIn("no newline at its end\n", log)

    def test_ctrl_c_ends_the_command_that_progress_runs(self):
        exe(self.t / "bin" / "rustic-bko", "#!/bin/bash\necho started >>$SEEN; sleep 30; echo NOT ENDED >>$SEEN\n")
        (self.t / "run" / "log").mkdir()
        script = self.go(f"""export SEEN={self.t}/seen; set -m; FAR=yes
far_run backup - rustic-bko --no-progress & p=$!
for i in $(seq 100); do [[ -s $SEEN ]] && break; sleep 0.1; done; kill -INT -- -$p; wait $p; echo "ENDED $SECONDS" """).stdout
        self.assertLess(int(script.split("ENDED ")[1].split()[0]), 20)
        self.assertEqual((self.t / "seen").read_text(), "started\n")
        self.assertIn("exit 130 after", (self.t / "work" / "run.log").read_text())

    def test_how_long(self):
        for speed, snap, want in ((100 << 20, "", "The stick writes 100 MiB a second: saving up to 10.0 GiB takes about 2 minutes.  "
                                   "Then all of it is read back, which takes more time.\n"),
                                  (5 << 20, 9 * GIB, "The stick writes 5 MiB a second: saving up to 1.5 GiB takes about 6 minutes.")):
            r = self.go(f"BK={self.t} RAW_NEW=0\nSTOREPY=fake; fake() {{ echo {speed}; }}; SNAP_BYTES={snap}; how_long")
            self.assertIn("Measuring how fast the stick writes\n" + want, r.stdout)
            self.assertEqual("This stick is slow." in r.stdout, speed < 10_000_000)

    def test_a_stick_that_takes_nothing_stops_it(self):
        r = self.go(f"BK=/nowhere RAW_NEW=0 SNAP_BYTES= WROTE=yes; trap finish EXIT; how_long")
        self.assertIn("Don't rely on this backup: the stick can't be written to: No such file or directory.\n", r.stdout)

    def test_the_check_reads_the_stick_itself(self):
        b = self.t / "bk"
        b.mkdir()
        r = self.go(f"""BK={b} LOG={b}/run.log STICK=sdb MARK=mark ON_STICK=yes; echo before >"$LOG"; STOREPY=echo
umount() {{ echo "umount $*"; echo "log $LOG" >>{self.t}/seen; }}; mount() {{ echo "mount $*"; }}; btrfs() {{ :; }}; json_get() {{ echo x; }}
reopen; echo "AFTER $LOG $ON_STICK" """)
        self.assertIn(f"AFTER {b}/run.log yes\n", r.stdout)
        self.assertEqual((self.t / "seen").read_text(), f"log {self.t}/work/run.log\n", "the log is off the stick meanwhile")
        log = (b / "run.log").read_text()
        self.assertRegex(log, r"(?s)^before\n.*umount .*SYNCHRONIZE CACHE.*blockdev --flushbufs.*mount -t btrfs -o noatime /dev/sdb4")
        # What it reads was confirmed by the stick first: no check, and so no mark, without that.
        state = f"""BK={b} LOG={b}/run.log STICK=sdb MARK=mark ON_STICK=yes WROTE=yes STORING=yes; trap finish EXIT; SYSFS={self.t}/sys; mkdir -p $SYSFS/class/block/sdb
umount() {{ :; }}; mount() {{ :; }}; btrfs() {{ :; }}; json_get() {{ echo x; }}; STOREPY=store; sleep() {{ echo "SLEPT $*"; }}
"""
        for rc in 0, 3, 4, 7, 5, 6, 8:
            r = self.go(f"{state}store() {{ echo words; return {rc}; }}; reopen; echo WENT ON")
            self.assertEqual(("WENT ON" in r.stdout, "SLEPT 10" in r.stdout), (rc in (0, 3, 4, 7), rc == 3), (rc, r.stdout))
            if rc in (5, 6, 8):
                self.assertIn("RESULT: FAIL.  Don't rely on this backup: the stick didn't say that it has all that was written to it (words).  Try again, and use another stick", r.stdout)
        r = self.go(f"{state}btrfs() {{ return 1; }}; store() {{ :; }}; reopen; echo WENT ON")
        self.assertNotIn("WENT ON", r.stdout)
        self.assertIn("the stick didn't take all that was written to it.  Try again", r.stdout)
        r = self.go(f"""BK={b} LOG={b}/run.log STICK=sdb MARK=mark ON_STICK=yes WROTE=yes; trap finish EXIT
umount() {{ return 32; }}; btrfs() {{ :; }}; reopen""")
        self.assertIn("RESULT: FAIL.  Don't rely on this backup: the stick's partition 4 can't be taken off: a program or a shell uses it.", r.stdout)
        # A copy of the mount elsewhere keeps its data in memory: taken off too, and what stays stops it.
        fakes = f"""BK={b} LOG={b}/run.log STICK=sdb MARK=mark ON_STICK=yes WROTE=yes; trap finish EXIT; sleep() {{ :; }}; STOREPY=:
umount() {{ :; }}; mount() {{ :; }}; btrfs() {{ :; }}; json_get() {{ echo x; }}; release_mnt() {{ echo "release $1" >>{self.t}/rel; }}
"""
        r = self.go(fakes + "part_held() { return 0; }; reopen; echo WENT ON")
        self.assertIn("a program still holds the stick's partition 4, so the check could read this PC's memory", r.stdout)
        self.assertNotIn("WENT ON", r.stdout)
        self.assertIn(f"release {b}\n", (self.t / "rel").read_text())
        r = self.go(fakes + "blockdev() { return 1; }; reopen; echo WENT ON")
        self.assertIn("this PC's memory of the stick can't be emptied", r.stdout)
        self.assertEqual(self.go(f"part_held {b}/run.log; echo $?").stdout.split()[0], "1")
        # It comes before the check, and the check before "checked".
        self.assertRegex(TEXT, r"(?s)\nreopen\n.{0,80}far_run check .*?tag --remove bko-unchecked")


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
