"""bko-stick-backup on stacked disks (docs/design/stick-stacks.md, step S4):
bko-stick-lib's stacked_disks, source_doc, source_refusal, open_source and
close_source, and bko-stick-backup's unreadable_list, run alone against fakes.

bko-holt is a fake that answers `source open` and `source close` as the real
one's documents do (holt-json.md, bko-holt-source); lsblk is a fake; nothing
here can reach a disk.  Everything runs anywhere with bash (3.2 too) and
python3."""

import fnmatch
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("bko-stick-backup's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BIN = TESTS.parent.parent.parent / "stick" / "layer" / "usr" / "local" / "bin"
SCRIPT = BIN / "bko-stick-backup"
LIB = BIN / "bko-stick-lib"
BASH = shutil.which("bash")
PASS_RIGHT = "right horse 7"
PASS_WRONG = "wrong-one"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(text, name, where="bko-stick-backup"):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}() in {where}"
    return m.group(0)


def doc(**over):
    d = {"format": "bko-holt-source", "schema": 1, "action": "open", "ok": True, "altroot": "/mnt/bko-src",
         "disks": [], "opened": [], "root": None, "mounts": [], "extra": [], "degraded": [], "unmounted": [],
         "notes": [], "refused": [], "closed": [], "close_problems": []}
    d.update(over)
    return d


OPENED = doc(
    opened=[{"kind": "set_ro", "dev": "/dev/vda"}, {"kind": "md", "name": "/dev/md/0"},
            {"kind": "luks", "name": "dm_crypt-0", "dev": "/dev/md0", "uuid": "u1", "version": "2", "key": "/dev/md0"},
            {"kind": "vg", "vg": "vg0", "lvs": ["root"]}, {"kind": "pool", "pool": "rpool", "health": "DEGRADED"},
            {"kind": "keystore", "pool": "rpool", "name": "keystore-rpool"}],
    root={"kind": "dev", "dev": "/dev/mapper/vg0-root", "fstype": "ext4", "abroot": None},
    degraded=[{"kind": "md", "name": "/dev/md/0", "uuid": "x", "level": "raid1", "raid_devices": 2,
               "present": ["/dev/vda2"], "missing": 1, "stale": []},
              {"kind": "zfs", "name": "rpool", "health": "DEGRADED",
               "vdevs": [{"vdev": "nvme1n1p4", "state": "UNAVAIL"}, {"vdev": "nvme0n1p4", "state": "ONLINE"}]}],
    extra=[{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "fstype": "vfat"}],
    unmounted=[{"kind": "swap", "name": "/dev/mapper/vg0-swap", "why": "swap: nothing to back up"}],
    notes=["pool rpool is DEGRADED: imported read-only as it is"])


class LibBase(unittest.TestCase):
    """A temp dir with fakes; run(SNIPPET) sources bko-stick-lib and runs it."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-stick-stacks-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        (t / "run").mkdir()

    def run_bash(self, snippet, stdin="", extra=""):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C PATH={t}/bin:$PATH
. {LIB}
RUN={t}/run WORK={t}/work LOG={t}/work/run.log LOGDIR={t}/work BIN={t}/bin SRC={t}/src THIS=bko-stick-backup
STEP=test REASON=
trap 'echo "REASON=$REASON"' EXIT
{extra}
{snippet}
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)


@unittest.skipUnless(BASH, "needs bash")
class Doc(LibBase):

    def part(self, d, what):
        p = self.t / "doc.json"
        p.write_text(json.dumps(d))
        r = self.run_bash(f'source_doc {p} {what}')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split("\nREASON=")[0].rstrip("\n").split("\n") if r.stdout.split("REASON=")[0].strip() else []

    def test_degraded_tags_and_words(self):
        lines = self.part(OPENED, "degraded")
        self.assertEqual(lines[0].split("\t")[0], "degraded:0")
        self.assertIn("the RAID array /dev/md/0 (raid1) is degraded: 1 of its 2 disks are here (/dev/vda2)", lines[0])
        self.assertEqual(lines[1].split("\t"), ["degraded:rpool", "the ZFS pool rpool is DEGRADED: nvme1n1p4 UNAVAIL"])

    def test_tag_never_holds_a_comma(self):
        d = doc(degraded=[{"kind": "zfs", "name": "a,b c", "health": "DEGRADED", "vdevs": []}])
        self.assertEqual(self.part(d, "degraded")[0].split("\t")[0], "degraded:a_b_c")

    def test_root_opened_luks_extra(self):
        self.assertEqual(self.part(OPENED, "root"), ["/dev/mapper/vg0-root\tdev\t"])
        zfs = doc(root={"kind": "zfs", "dataset": "rpool/ROOT/ubuntu", "fstype": "zfs"})
        self.assertEqual(self.part(zfs, "root"), ["rpool/ROOT/ubuntu\tzfs\t"])
        self.assertEqual(self.part(OPENED, "opened"),
                         ["md RAID /dev/md/0; LUKS dm_crypt-0; LVM vg0; ZFS pool rpool; ZFS keystore rpool"])
        self.assertEqual(self.part(OPENED, "luks"), ["2"])
        self.assertEqual(self.part(OPENED, "extra"), ["/run/bko-esp/0b0b\t/dev/vdb1\tesp_copy"])
        self.assertEqual(self.part(OPENED, "unmounted"), ["/dev/mapper/vg0-swap (swap): swap: nothing to back up"])

    def test_unmounted_by_what_it_means(self):
        d = doc(unmounted=[
            {"kind": "missing", "name": "/mnt/usb", "why": "UUID=U1 isn't here; noauto, so not mounted"},
            {"kind": "missing", "name": "/boot/efi", "why": "UUID=E1 isn't here (a degraded machine's missing disk?)"},
            {"kind": "missing", "name": "/all", "why": "fstab mounts it from /a, which isn't in the tree: not backed up"},
            {"kind": "swap", "name": "/dev/vda3", "why": "swap: nothing to back up"}])
        self.assertEqual(self.part(d, "away"), ["/mnt/usb\tUUID=U1"])
        self.assertEqual(self.part(d, "lost"), ["/boot/efi\tUUID=E1"])
        self.assertEqual(self.part(d, "never"), ["/all (missing): fstab mounts it from /a, which isn't in the tree: not backed up",
                                                 "/dev/vda3 (swap): swap: nothing to back up"])
        self.assertEqual(len(self.part(d, "unmounted")), 4)

    def test_refused_and_problems(self):
        d = doc(ok=False, refused=[{"code": "log_replay", "dev": "/dev/vda2", "text": "dirty\nlog"}],
                close_problems=[{"step": "md /dev/md/0", "why": "busy"}])
        self.assertEqual(self.part(d, "refused"), ["log_replay\t/dev/vda2\tdirty log"])
        self.assertEqual(self.part(d, "problems"), ["md /dev/md/0: busy"])

    def test_refusal_without_a_dev_keeps_its_text(self):
        # bash's read merges the tabs around an empty field: - stands in.
        d = doc(ok=False, refused=[{"code": "two_roots", "dev": None, "text": "want one, found 2: a, b"}])
        self.assertEqual(self.part(d, "refused"), ["two_roots\t-\twant one, found 2: a, b"])


@unittest.skipUnless(BASH, "needs bash")
class Words(LibBase):

    def say(self, code, dev, text):
        r = self.run_bash(f"source_refusal {shlex.quote(code)} {shlex.quote(dev)} {shlex.quote(text)}")
        return r.stdout.split("REASON=")[0].strip()

    def test_v1_words(self):
        self.assertIn("the file system on /dev/vda2 wasn't shut down properly", self.say("log_replay", "/dev/vda2", "x"))
        self.assertIn("Start this PC normally, shut it down properly, and try again", self.say("log_replay", "/dev/vda2", "x"))
        self.assertIn("isn't mounted by the installed system, so it wouldn't be backed up; bko-stick-backup backs up only what the installed system mounts",
                      self.say("uncovered", "/dev/vdb1", "x"))
        self.assertIn("more than one installed system", self.say("two_roots", "-", "a b"))
        self.assertIn("opens only with this machine's own key", self.say("luks_machine_only", "/dev/vda3", "x"))
        self.assertIn("won't start without forcing it", self.say("needs_force", "/dev/md127", "x"))
        self.assertIn("refused (zfs_failed): boom", self.say("zfs_failed", "rpool", "boom"))

    def test_an_unreadable_config_names_no_option_the_stick_hasnt(self):
        self.assertEqual(self.say("config_unreadable", "-", "/etc/fstab of the installed system can't be read (Input/output "
                                  "error (os error 5)), so what it mounts can't be told (--allow-uncovered goes on without it)"),
                         "/etc/fstab of the installed system can't be read (Input/output error (os error 5)), so what it "
                         "mounts can't be told; repair that file on the installed system, or check its disk, then run "
                         "bko-stick-backup again")

    def test_no_dev(self):
        self.assertEqual(self.say("uncovered", "-", "the installed system doesn't mount /dev/vdb1, so it wouldn't be "
                                                   "backed up (--allow-uncovered lists it instead)"),
                         "the installed system doesn't mount /dev/vdb1, so it wouldn't be backed up; "
                         "bko-stick-backup backs up only what the installed system mounts")
        self.assertEqual(self.say("no_root", "", "none here"), "no installed Linux was found on this PC's internal disks (none here)")
        self.assertIn("the file system on the internal disks wasn't shut down properly", self.say("log_replay", "-", "x"))


@unittest.skipUnless(BASH, "needs bash")
class Stacked(LibBase):

    def lsblk(self, by_disk):
        # util-linux 2.41 (trixie) refuses --list with --raw, as the image's does.
        cases = "".join(f'"-nro FSTYPE /dev/{d}") printf "%s\\n" {" ".join(repr(f) for f in fs)} ;;\n'
                        for d, fs in by_disk.items())
        exe(self.t / "bin" / "lsblk", '#!/bin/bash\ncase " $* " in *" -"*l*r*" "* | *" -"*r*l*" "*) '
            'echo "lsblk: options --list and --raw cannot be combined" >&2; exit 1 ;; esac\n'
            f'case "$*" in\n{cases}*) exit 1 ;;\nesac\n')

    def test_plain_disks_keep_v1(self):
        self.lsblk({"nvme0n1": ["", "vfat", "ext4", "swap"]})
        r = self.run_bash('INTERNAL=(nvme0n1); stacked_disks && echo STACKED || echo PLAIN "[$STACK_WHAT]"')
        self.assertIn("PLAIN []", r.stdout)

    def test_stacks_named(self):
        self.lsblk({"nvme0n1": ["", "vfat", "linux_raid_member", "crypto_LUKS"], "nvme1n1": ["zfs_member", "LVM2_member"]})
        r = self.run_bash('INTERNAL=(nvme0n1 nvme1n1); stacked_disks && echo "STACKED [$STACK_WHAT]"')
        self.assertIn("STACKED [md RAID, LUKS, ZFS, LVM]", r.stdout)

    def esps(self, rows, mounted, elsewhere=()):
        # MOUNTED: in the tree at $SRC (findmnt -R); ELSEWHERE: mounted, but
        # not there (bko-store scan's, a mount by hand), which counts as none.
        exe(self.t / "bin" / "lsblk", '#!/bin/bash\ncat <<"EOF"\n' + "".join(r + "\n" for r in rows) + "EOF\n")
        exe(self.t / "bin" / "findmnt", '#!/bin/bash\ncase "$*" in\n'
            f'"-R -nro SOURCE {self.t}/src") printf "%s\\n" {" ".join(mounted)} ;;\n'
            f'"-rn -S "*) [[ " {" ".join((*mounted, *elsewhere))} " == *" $3 "* ]] ;;\n'
            '*) exit 1 ;;\nesac\n')
        r = self.run_bash('INTERNAL=(vda); unmounted_esps && echo "ESPS [$UNMOUNTED_ESPS]" || echo "NONE [$UNMOUNTED_ESPS]"')
        return r.stdout.split("REASON=")[0].strip()

    def test_unmounted_esps(self):
        # E6: an ESP partition (GPT's type in either case, MBR's 0xef) holding
        # vfat that nothing mounts; not a mounted one, not another vfat.
        rows = ["/dev/vda disk  ",
                "/dev/vda1 part vfat C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
                "/dev/vda2 part vfat ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
                "/dev/vda3 part ext4 0fc63daf-8483-4772-8e79-3d69d8477de4",
                "/dev/vda4 part vfat 0xef",
                "/dev/vda5 part  c12a7328-f81f-11d2-ba4b-00a0c93ec93b"]
        self.assertEqual(self.esps(rows, ["/dev/vda3"]), "ESPS [/dev/vda1 /dev/vda4]")
        self.assertEqual(self.esps(rows, ["/dev/vda1", "/dev/vda3", "/dev/vda4"]), "NONE []")
        # Audit F2: an ESP mounted outside $SRC is one the installed system doesn't mount.
        self.assertEqual(self.esps(rows, ["/dev/vda3", "/dev/vda4"], ["/dev/vda1"]), "ESPS [/dev/vda1]")

    def test_whole_disk_btrfs(self):
        self.lsblk({"vda": ["btrfs"]})
        r = self.run_bash('INTERNAL=(vda); stacked_disks && echo "STACKED [$STACK_WHAT]"')
        self.assertIn("STACKED [btrfs]", r.stdout)


@unittest.skipUnless(BASH, "needs bash")
class Unreadable(LibBase):

    def test_list_from_rustic_log(self):
        log = self.t / "backup.log"
        log.write_text(textwrap.dedent(f"""\
            2026-12-09T10:00:00 [INFO] - starting
            2026-12-09T10:00:01 [WARN] - error: archival {self.t}/src/srv/big.bin: Input/output error (os error 5)
            2026-12-09T10:00:01 [WARN] - error: archival {self.t}/src/srv/big.bin: Input/output error (os error 5)
            2026-12-09T10:00:02 [WARN] - error: scan {self.t}/src/var/lib/x y: Input/output error
            2026-12-09T10:00:03 [WARN] - {self.t}/src/etc/odd: getxattr failed, saved without its metadata
            2026-12-09T10:00:04 [WARN] - ignoring parent node foo: is no tree!
            """))
        fn = function(SCRIPT.read_text(), "unreadable_list")
        r = self.run_bash(fn + f"unreadable_list {log}")
        lines = r.stdout.split("REASON=")[0].strip().split("\n")
        self.assertEqual(lines, ["/srv/big.bin\tleft out: Input/output error (os error 5)",
                                 "/var/lib/x y\tleft out: Input/output error",
                                 "/etc/odd\tsaved without its metadata: getxattr failed"])

    def test_other_forms_and_colons_in_paths(self):
        src = self.t / "src"
        (src / "srv").mkdir(parents=True)
        (src / "srv" / "a: b").write_text("x")
        log = self.t / "backup.log"
        log.write_text(textwrap.dedent(f"""\
            2026-12-09T10:00:01 [WARN] - error: archival {src}/srv/a: b: Input/output error (os error 5)
            2026-12-09T10:00:02 [WARN] - {src}/home is not a directory, saved without its metadata
            2026-12-09T10:00:03 [WARN] - error: scan {src}/gone: x: No such file or directory
            """))
        fn = function(SCRIPT.read_text(), "unreadable_list")
        r = self.run_bash(fn + f"unreadable_list {log}")
        lines = r.stdout.split("REASON=")[0].strip().split("\n")
        self.assertEqual(lines, ["/srv/a: b\tleft out: Input/output error (os error 5)",
                                 "/home\tsaved without its metadata: not a directory",
                                 "/gone\tleft out: x: No such file or directory"])

    def listed(self, text):
        log = self.t / "backup.log"
        log.write_text(textwrap.dedent(text))
        fn = function(SCRIPT.read_text(), "unreadable_list")
        r = self.run_bash(fn + f"unreadable_list {log}")
        return r.stdout.split("REASON=")[0].strip().split("\n")

    def test_the_forks_metadata_warnings(self):
        # F6: the rustic_core fork's warnings that count toward exit 3
        # (backend/ignore/mapper.rs, osattrs.rs, ignore.rs): the paths are in
        # the backup, without that metadata.
        s = self.t / "src"
        self.assertEqual(self.listed(f"""\
            2026-12-23T10:00:01 [WARN] - ignoring extended attribute security.selinux of {s}/etc/shadow: Permission denied (os error 13)
            2026-12-23T10:00:01 [WARN] - ignoring extended attribute system.posix_acl_access of {s}/etc/shadow: Input/output error (os error 5)
            2026-12-23T10:00:02 [WARN] - ignoring error obtaining xargs: Error getting xattrs for `"{s}/srv/a \\"q\\" \\u{{e9}}"`: `Os {{ code: 5, kind: Uncategorized, message: "Input/output error" }}`
            2026-12-23T10:00:03 [WARN] - ignoring file flags of {s}/var/f: Operation not supported (os error 95)
            2026-12-23T10:00:04 [WARN] - ignoring attributes of {s}/var/g: Input/output error (os error 5)
            2026-12-23T10:00:05 [WARN] - {s}/home/ada/deep: .ignore not read (a path of PATH_MAX bytes or more), so what it excludes is backed up
            """), [
            "/etc/shadow\tsaved without its metadata: extended attribute security.selinux: Permission denied (os error 13); "
            "saved without its metadata: extended attribute system.posix_acl_access: Input/output error (os error 5)",
            '/srv/a "q" \u00e9\tsaved without its metadata: its extended attributes couldn\'t be listed: Input/output error',
            "/var/f\tsaved without its metadata: file flags: Operation not supported (os error 95)",
            "/var/g\tsaved without its metadata: attributes: Input/output error (os error 5)",
            "/home/ada/deep\tsaved without its ignore file: .ignore not read (a path of PATH_MAX bytes or more), "
            "so what it excludes is backed up"])

    def test_left_out_wins_over_metadata(self):
        s = self.t / "src"
        self.assertEqual(self.listed(f"""\
            2026-12-23T10:00:01 [WARN] - ignoring extended attribute user.x of {s}/srv/big: Input/output error (os error 5)
            2026-12-23T10:00:02 [WARN] - error: scan {s}/srv/big: Input/output error (os error 5)
            """), ["/srv/big\tleft out: Input/output error (os error 5)"])

    def words(self, partial, left, unnamed="no", ign=None):
        fn = function(SCRIPT.read_text(), "partial_words")
        n = "" if ign is None else f" NO_IGNORE={ign}"
        r = self.run_bash(fn + f"PARTIAL={partial} LEFT_OUT={left}{n} PARTIAL_UNNAMED={unnamed}; partial_words")
        return r.stdout.split("REASON=")[0].strip()

    def test_unnamed_is_not_said_left_out(self):
        # F6: exit 3 with a log the list knows nothing of: never "NOT in the backup".
        w = self.words(1, 0, "yes")
        self.assertNotIn("NOT in the backup", w)
        self.assertIn("doesn't say what", w)

    def said(self, rows, partial, left):
        f = self.t / "unreadable.txt"
        f.write_text("".join(f"{p}\t{w}\n" for p, w in rows))
        t = SCRIPT.read_text()
        fn = function(t, "partial_list") + function(t, "partial_rest")
        r = self.run_bash(fn + f"SNAP_ID=abc PARTIAL={partial} LEFT_OUT={left} PARTIAL_UNNAMED=no; "
                               f"partial_list {f} /x/unreadable.txt; say \"$(partial_rest)\"")
        return re.sub(r"^\d\d:\d\d:\d\d ", "", r.stdout.split("REASON=")[0].rstrip(), flags=re.M)

    def test_metadata_losses_listed_apart_and_never_the_rest(self):
        out = self.said([("/srv/big", "left out: Input/output error"),
                         ("/etc/shadow", "saved without its metadata: extended attribute security.selinux: x")], 2, 1)
        self.assertEqual(out.split("\n")[:4], [
            "    Left out, NOT in the backup:", "      /srv/big: Input/output error",
            "    Saved without some of their metadata (they ARE in the backup; a restore gives them back without what's said):",
            "      /etc/shadow: saved without its metadata: extended attribute security.selinux: x"])
        self.assertNotIn("The rest is backed up", out)
        out = self.said([("/etc/shadow", "saved without its metadata: x")], 1, 0)
        self.assertNotIn("Left out", out)
        self.assertNotIn("The rest is backed up", out)
        out = self.said([("/srv/big", "left out: Input/output error")], 1, 1)
        self.assertNotIn("Saved without", out)
        self.assertIn("The rest is backed up and checked: snapshot abc, tagged partial:1.", out)

    def test_partial_words(self):
        self.assertEqual(self.words(2, 2), "2 path(s) couldn't be read whole, and are NOT in the backup")
        # (Audit 2026-12-23 review: "some of", as listed: an extended attribute
        # lost is no owner, mode or times lost.)
        self.assertEqual(self.words(1, 0), "1 path(s) couldn't be read whole: they are in the backup WITHOUT "
                                           "some of their metadata (as listed: an extended attribute, such as an "
                                           "SELinux label or an ACL; flags; or all of it)")
        self.assertEqual(self.words(3, 1), "3 path(s) couldn't be read whole: 1 are NOT in the backup, "
                                           "2 are in it WITHOUT some of their metadata")
        self.assertEqual(self.words(3, 1, ign=0), self.words(3, 1))

    def test_partial_words_an_ignore_file_not_read_lost_nothing(self):
        # The fork's PATH_MAX warning (ignore.rs): the folder is in the backup
        # whole, and what its ignore file excludes is in it too.
        self.assertEqual(self.words(1, 0, ign=1), "1 path(s) couldn't be read whole: they are folders whose ignore "
                                                  "file couldn't be read (a path of PATH_MAX bytes or more): they are "
                                                  "in the backup whole, and what that file excludes is too")
        self.assertEqual(self.words(4, 1, ign=1), "4 path(s) couldn't be read whole: 1 are NOT in the backup, 2 are "
                                                  "in it WITHOUT some of their metadata, 1 are in it whole, but their "
                                                  "ignore file couldn't be read (what it excludes is in it too)")
        self.assertEqual(self.words(2, 0, ign=1), "2 path(s) couldn't be read whole: 1 are in the backup WITHOUT some "
                                                  "of their metadata, 1 are in it whole, but their ignore file couldn't "
                                                  "be read (what it excludes is in it too)")
        self.assertEqual(self.words(3, 1, ign=2), "3 path(s) couldn't be read whole: 1 are NOT in the backup, 2 are in "
                                                  "it whole, but their ignore file couldn't be read (what it excludes is "
                                                  "in it too)")

    def test_the_ignore_only_rows_are_counted_apart(self):
        # NO_IGNORE: the rows that lost only their ignore file (a row that
        # lost metadata too counts as metadata).
        text = SCRIPT.read_text()
        line = re.search(r"^    NO_IGNORE=\$\(awk .*$", text, re.M).group(0)
        f = self.t / "work" / "unreadable.txt"
        f.parent.mkdir(exist_ok=True)
        f.write_text("/a\tsaved without its ignore file: .ignore not read\n"
                     "/b\tsaved without its ignore file: .ignore not read; saved without its metadata: x\n"
                     "/c\tsaved without its metadata: y; saved without its ignore file: z\n"
                     "/d\tleft out: e\n/e\tsaved without its ignore file: .gitignore not read\n")
        r = self.run_bash(line.strip() + '\necho "N=$NO_IGNORE"')
        self.assertIn("N=2\n", r.stdout, r.stderr)
        self.assertIn('"not read whole: $PARTIAL: $LEFT_OUT left out, $((PARTIAL - LEFT_OUT - NO_IGNORE)) without some '
                      'of their metadata, $NO_IGNORE without their ignore file (unreadable.txt)"', text)

    def test_a_refused_listing_above_the_tree_isnt_counted(self):
        # The fork leaves out of exit 3 a PermissionDenied listing the
        # extended attributes of a directory above the tree (mapper.rs: above
        # && xattr_list_refused), as restic does: it is no path of the backup,
        # and partial:N doesn't count it (audit 2026-12-23 review).
        s = self.t / "src"
        pd = '`Os { code: 13, kind: PermissionDenied, message: "Permission denied" }`'
        io = '`Os { code: 5, kind: Uncategorized, message: "Input/output error" }`'
        xa = "[WARN] - ignoring error obtaining xargs: Error getting xattrs for"
        self.assertEqual(self.listed(f"""\
            2026-12-23T10:00:01 {xa} `"{self.t}"`: {pd}
            2026-12-23T10:00:01 {xa} `"/"`: {pd}
            2026-12-23T10:00:02 {xa} `"{s}"`: {pd}
            2026-12-23T10:00:03 {xa} `"{s}/etc"`: {pd}
            2026-12-23T10:00:04 {xa} `"{self.t}"`: {io}
            """), [
            "/\tsaved without its metadata: its extended attributes couldn't be listed: Permission denied",
            "/etc\tsaved without its metadata: its extended attributes couldn't be listed: Permission denied",
            f"{self.t}\tsaved without its metadata: its extended attributes couldn't be listed: Input/output error"])

    def warned(self, lines, snippet):
        (self.t / "work" / "warnings.txt").write_text("".join("\t".join(x) + "\n" for x in lines))
        t = SCRIPT.read_text()
        fns = "".join(function(t, n) for n in ("partial_words", "partial_list", "partial_rest", "lacks", "result_partial", "restore_whys", "stick_gone", "stick_full", "log_to_ram", "why_fail", "result_lines", "finish"))
        r = self.run_bash(snippet, extra=fns)
        return r.returncode, r.stdout.split("REASON=")[0]

    FINISH = """OWN_MNT=no S0_PENDING=no ON_STICK=no HDR_DIR= STICK= PW= PW_OURS=no POWEROFF=no EXCL=() DEGRADED=()
SNAP_ID=abc SNAP_CHECKED=yes LEFT_OUT=0 PARTIAL_UNNAMED=no LEFT=() GAPS=() ZVOLS=() BES=() UNLISTED=() RAW_DIRTY=no RESULT=PARTIAL
sync() { :; }
"""

    def test_a_refused_restore_ends_partial(self):
        for mark, kind, words in (("refused", "refused", "a restore will REFUSE it as it is"),
                                  ("asks", "ask", "a restore will need a decision")):
            rc, out = self.warned([(kind, "no pools")], self.FINISH + f"PARTIAL=0 RESTORE={mark}; finish")
            self.assertEqual(rc, 3, out)
            self.assertIn(f"RESULT: PARTIAL.  What is in the backup was read back from the stick, but it lacks:\n  {words}: no pools\n", out)
            self.assertNotIn("couldn't be read whole", out)
            self.assertNotIn("RESULT: PASS", out)

    def test_unreadable_files_and_a_refused_restore(self):
        (self.t / "work" / "unreadable.txt").write_text("/x\tleft out: I/O error\n")
        rc, out = self.warned([("refused", "no pools")], self.FINISH + "PARTIAL=1 LEFT_OUT=1 RESTORE=refused; finish")
        self.assertEqual((rc, out.count("RESULT: ")), (3, 1), out)
        # (partial_list's sections, F6: what is left out under its heading.)
        self.assertIn("Left out, NOT in the backup:", out)
        self.assertIn("/x: I/O error", out)
        self.assertIn("  a restore will REFUSE it as it is: no pools", out)

    def test_a_failed_zfs_from_the_layout_to_the_result(self):
        # What the dump marks when the system's zpool or zfs gave no answer,
        # or a pool isn't imported (holt/src/report/zfs.rs), ends PARTIAL,
        # never powered off; a layout without ZFS, or with one that answers,
        # ends as before.
        t = SCRIPT.read_text()
        read = re.search(r'^"\$STOREPY" warnings "\$WORK/layout.json".*?^fi\n', t, re.M | re.S).group(0)
        ends = re.search(r"^\[\[ -z \$\(lacks\) \]\] \|\| RESULT=PARTIAL$", t, re.M).group(0)
        fns = "".join(function(t, n) for n in ("lacks", "result_partial", "restore_whys", "excl_text", "stick_gone", "stick_full", "log_to_ram", "why_fail", "result_lines", "finish"))
        fakes = 'die() { echo "DIED: $*"; exit 1; }\nsystemctl() { echo "systemctl $*"; }\n'
        run = fakes + self.FINISH.replace("POWEROFF=no", "POWEROFF=yes").replace("RESULT=PARTIAL", "RESULT=PASS") + (
            f"STACKED=no NO_IGNORE=0 LEFT_EMPTY=() NAME=BKOBACKUP STAMP=s MDIR= WROTE=yes ON_STICK=yes PARTIAL=0 RESTORE= STOREPY={BIN}/bko-store\n"
            f"{read}{ends}\nfinish\n")
        pool = {"imported_pools": [{"name": "rpool"}], "datasets": []}
        lost = ["zpool status rpool failed: the pool's vdev tree isn't recorded",
                "ZFS: the labels on sda4 have the pool tank in use, but `zpool list` failed",
                "ZFS: the labels on sdb1 have the pool old exported, and it isn't imported here",
                "ZFS: rpool/work is encrypted with the key of rpool/secure"]
        for why, tools in [(w, pool) for w in lost] + [(None, None), (None, pool)]:
            layout = {"storage": {"zfs": {"tools": tools}}, "warnings": ["something else"] + [why] * bool(why)}
            if why:
                layout["restore_refused"] = [{"text": why, "accept": None}]
            (self.t / "work" / "layout.json").write_text(json.dumps(layout))
            r = self.run_bash(run, extra=fns)
            out, said = r.stdout.split("REASON=")[0], self.t / "work" / "RESULT"
            self.assertTrue(said.exists(), r.stdout + r.stderr)
            result = said.read_text()
            said.unlink()
            if why:
                self.assertEqual((r.returncode, re.findall(r"RESULT: (\w+)", out)), (3, ["PARTIAL"]), out + r.stderr)
                self.assertIn(why, out)
                self.assertNotIn("systemctl", out)
                self.assertEqual(result.splitlines()[0], "PARTIAL")
                self.assertIn(f"\nrestore-refused\nit will refuse: {why}\n", result)
            else:
                self.assertEqual(r.returncode, 0, out + r.stderr)
                self.assertIn("You can turn this PC off now, and then take the stick out.\nsystemctl poweroff", out)
                self.assertNotIn("refuse", out + result)
                self.assertEqual(result.splitlines()[0], "PASS")

    def test_bash_reads_the_script(self):
        r = subprocess.run([BASH, "-n", str(SCRIPT)], capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_warnings_come_before_the_first_write(self):
        t = SCRIPT.read_text()
        read, shown = t.index('"$STOREPY" warnings "$WORK/layout.json"'), t.index("\nshow_confirm\n")
        self.assertLess(read, shown)
        self.assertLess(shown, t.index("STEP=done RESULT=DRY"))
        self.assertIn('for tg in "${DEGRADED[@]}" ${RESTORE:+"restore-$RESTORE"}; do opts+=(--tag "$tg")', t)
        self.assertIn('[[ -z $(lacks) ]] || RESULT=PARTIAL', t)

    def dir_with_a_lost_file(self, listed):
        """$SRC/usr/bin holding ld.gold, ld.bfd and a subdir; a fake rustic-bko whose
        `ls --json SNAP:/usr/bin` answers LISTED (the snapshot's entries there)."""
        b = self.t / "src" / "usr" / "bin"
        (b / "sub").mkdir(parents=True)
        for n in ("ld.gold", "ld.bfd", "bash"):
            (b / n).write_text("x")
        exe(self.t / "bin" / "rustic-bko", textwrap.dedent(f"""\
            #!/bin/sh
            echo "$@" >>{self.t}/rustic-args
            [ "$1 $2 $3" = "ls --json SNAP1:/usr/bin" ] || exit 1
            echo '{json.dumps(listed)}'
            """))
        log = self.t / "backup.log"
        # rustic_core names a file it couldn't read by its directory (the
        # archiver's items carry their parent's path): Q37's ld.gold.
        log.write_text(textwrap.dedent("""\
            2026-12-10T08:07:40 [WARN] - error: archival /usr/bin: Error: Error while backing up `/usr/bin`
            Failed to read from reader in iterator (kind: related to input/output operations): caused by: I/O error (os error 5)
            """))
        fn = function(SCRIPT.read_text(), "unreadable_list")
        return fn + f'RUSTIC=({self.t}/bin/rustic-bko); unreadable_list {log} SNAP1'

    def test_archival_error_on_a_directory_names_the_file(self):
        r = self.run_bash(self.dir_with_a_lost_file(["ld.bfd", "bash", "sub"]))
        lines = r.stdout.split("REASON=")[0].strip().split("\n")
        self.assertEqual(lines, ["/usr/bin/ld.gold\tleft out: its data couldn't be read: "
                                 "Error: Error while backing up `/usr/bin`"], r.stderr)

    def test_archival_error_on_a_directory_unresolved_keeps_it(self):
        # Two names missing for one error: rustic-bko's words can't tell which.
        r = self.run_bash(self.dir_with_a_lost_file(["bash", "sub"]))
        lines = r.stdout.split("REASON=")[0].strip().split("\n")
        self.assertEqual(lines, ["/usr/bin\tleft out: 1 file(s) in this folder couldn't be read (rustic-bko "
                                 "doesn't say which): Error: Error while backing up `/usr/bin`"], r.stderr)

    def test_archival_error_on_a_directory_without_a_snapshot(self):
        r = self.run_bash(self.dir_with_a_lost_file(["ld.bfd", "bash", "sub"]).rsplit(" SNAP1", 1)[0])
        lines = r.stdout.split("REASON=")[0].strip().split("\n")
        self.assertEqual(lines, ["/usr/bin\tleft out: Error: Error while backing up `/usr/bin`"], r.stderr)
        self.assertFalse((self.t / "rustic-args").exists())

    def test_each_run_starts_without_the_last_runs_logs(self):
        # F12: rustic-bko's --log-file appends (log4rs) and /run/backotter
        # lives for the whole boot: every log a run writes (rlog NAME) is
        # removed at its start, or a second run's unreadable_list reads the
        # first run's warnings too.
        text = SCRIPT.read_text()
        used = set(re.findall(r"\$\(rlog ([a-z0-9-]+)\)", text))
        if '$(rlog "backup-$part")' in text:
            parts = re.search(r"^    for part in ([a-z ]+); do$", text, re.M)
            self.assertTrue(parts, "the ESP/BE loop moved")
            used |= {"backup-" + x for x in parts.group(1).split()}
        rm = re.search(r'^rm -f "\$RUN"/log/\{([a-z0-9,-]+)\}\.log((?: "\$RUN"/log/[a-z0-9*-]+\.log)*)$', text, re.M)
        self.assertTrue(rm, "the run's rm of its logs moved")
        self.assertIn("backup-be", used)
        # (And by a glob after the list: the raw volumes' backup-raw*.)
        globs = re.findall(r'"\$RUN"/log/([a-z0-9*-]+)\.log', rm.group(2))
        left = {u for u in used - set(rm.group(1).split(",")) if not any(fnmatch.fnmatchcase(u, g) for g in globs)}
        self.assertEqual(left, set())

    def test_list_waits_for_the_snapshot(self):
        # The list is made once the run's snapshot is known, from it.
        text = SCRIPT.read_text()
        self.assertIn('unreadable_list "$RUN/log/backup.log" "$SNAP_ID"', text)
        self.assertLess(text.index("SNAP_ID=${NEW_SNAPS[0]}"), text.index('unreadable_list "$RUN/log/backup.log"'))


@unittest.skipUnless(BASH, "needs bash")
class EspCopies(LibBase):
    """E2 (the user 2026-12-10): source open mounts the ESPs nothing mounts on
    the stick, outside the tree (each extra entry's `at`); the backup takes
    their one directory as /run/bko-esp and merges it with the tree's
    snapshot."""

    AT = "/run/bko-holt/source/esp"

    def copies(self, *extra):
        p = self.t / "doc.json"
        p.write_text(json.dumps(doc(extra=list(extra))))
        return self.run_bash(f'SRC_DOC={p}; esp_copies_dir; echo "ESP_COPIES=[$ESP_COPIES]"')

    def test_doc_part(self):
        d = doc(extra=[{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": f"{self.AT}/0b0b"},
                       {"kind": "esp_gpt_auto", "dev": "/dev/vda1", "target": "/efi"}])
        p = self.t / "doc.json"
        p.write_text(json.dumps(d))
        r = self.run_bash(f"source_doc {p} esp_copies")
        self.assertEqual(r.stdout.split("REASON=")[0].strip(), f"/run/bko-esp/0b0b\t{self.AT}/0b0b")

    def test_one_directory_on_the_stick(self):
        r = self.copies({"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": f"{self.AT}/0b0b"},
                        {"kind": "esp_copy", "dev": "/dev/vdc1", "target": "/run/bko-esp/0c0c", "at": f"{self.AT}/0c0c"},
                        {"kind": "esp_cbm", "dev": "/dev/vda1", "target": "/boot"})
        self.assertIn(f"ESP_COPIES=[{self.AT}]", r.stdout, r.stdout + r.stderr)
        r = self.copies({"kind": "abroot_init", "dev": "/dev/vda6", "target": "/boot/init"})
        self.assertIn("ESP_COPIES=[]", r.stdout, r.stdout + r.stderr)

    def test_refused_when_not_so(self):
        # An older bko-holt's copies in the tree (no `at`), two directories,
        # a key that isn't the target's, a place in the tree.
        bad = [
            [{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b"}],
            [{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": f"{self.AT}/0b0b"},
             {"kind": "esp_copy", "dev": "/dev/vdc1", "target": "/run/bko-esp/0c0c", "at": "/run/other/0c0c"}],
            [{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": f"{self.AT}/0c0c"}],
            [{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": f"{self.t}/src/run/0b0b"}],
        ]
        for extra in bad:
            r = self.copies(*extra)
            self.assertNotIn("ESP_COPIES=[", r.stdout, extra)
            self.assertIn("REASON=", r.stdout)
            self.assertNotEqual(r.stdout.split("REASON=")[1].strip(), "", extra)

    def test_unreadable_on_a_copy_is_named_by_its_backup_path(self):
        esp = self.t / "esp"
        (esp / "0b0b" / "EFI").mkdir(parents=True)
        log = self.t / "backup-esp.log"
        log.write_text(textwrap.dedent(f"""\
            2026-12-10T10:00:01 [WARN] - error: scan {esp}/0b0b/EFI/x.efi: Input/output error (os error 5)
            2026-12-10T10:00:02 [WARN] - {esp}/0b0b: getxattr failed, saved without its metadata
            """))
        fn = function(SCRIPT.read_text(), "unreadable_list")
        r = self.run_bash(fn + f"unreadable_list {log} '' {esp} /run/bko-esp")
        lines = r.stdout.split("REASON=")[0].strip().split("\n")
        self.assertEqual(lines, ["/run/bko-esp/0b0b/EFI/x.efi\tleft out: Input/output error (os error 5)",
                                 "/run/bko-esp/0b0b\tsaved without its metadata: getxattr failed"], r.stderr)

    def test_backed_up_then_merged_into_one_snapshot(self):
        t = SCRIPT.read_text()
        self.assertIn('--group-by "host,label" --as-path / --tag bko-unchecked', t)
        self.assertIn('--group-by "host,label" --as-path "$as"', t)
        self.assertIn('from=$ESP_COPIES as=/run/bko-esp', t)
        self.assertIn('from=$BE_COPIES as=/run/bko-be', t)
        self.assertIn('merged=("${tree_snap[0]}")', t)
        self.assertIn('merged+=("${part_snap[0]}")', t)
        self.assertIn('merge --delete --tag bko-unchecked "${SNAPOPTS[@]}" "${merged[@]}"', t)
        # The tree first, then the copies, merged before the run's snapshot
        # is looked up; the snapshot keeps the tree's tags and host.
        self.assertLess(t.index("save_rustic_log backup\n"), t.index('$(rlog "backup-$part")'))
        self.assertLess(t.index("merge --delete"), t.index("SNAP_ID=${NEW_SNAPS[0]}"))
        self.assertIn('opts+=(--tag "$tg"); SNAPOPTS+=(--tag "$tg")', t)
        # (chosen: too: bko-rescue says "You left this out" by that alone.)
        for opts in "opts", "SNAPOPTS":
            self.assertIn(f'    {opts}+=(--tag "excluded:$(tag_name "$p")" --tag "chosen:$(tag_name "$p")")\n', t)
        self.assertIn('SNAPOPTS+=(--host "$SNAPHOST")', t)
        self.assertIn("esp_copies_dir", function(t, "open_stacked"))
        self.assertIn("be_copies_dir", function(t, "open_stacked"))
        self.assertIn('unreadable_list "$RUN/log/backup-be.log" "$SNAP_ID" "$BE_COPIES" /run/bko-be', t)


@unittest.skipUnless(BASH, "needs bash")
class BeCopies(LibBase):
    """F6 (the user 2026-12-16): source open mounts each inactive ZFS boot
    environment's datasets on the stick, outside the tree (each extra entry
    of kind zfs_be's `at`); the backup takes their one directory as
    /run/bko-be and merges it with the tree's snapshot."""

    AT = "/run/bko-holt/source/be"

    def be(self, ds, rel, at=None):
        return {"kind": "zfs_be", "dev": ds, "target": f"/run/bko-be/{rel}",
                "at": at if at is not None else f"{self.AT}/{rel}", "fstype": "zfs"}

    def copies(self, *extra):
        p = self.t / "doc.json"
        p.write_text(json.dumps(doc(extra=list(extra))))
        return self.run_bash(f'SRC_DOC={p}; be_copies_dir; echo "BE_COPIES=[$BE_COPIES]"')

    def test_doc_part(self):
        d = doc(extra=[self.be("rpool/ROOT/old", "old"),
                       {"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": "/x/0b0b"}])
        p = self.t / "doc.json"
        p.write_text(json.dumps(d))
        r = self.run_bash(f"source_doc {p} be_copies")
        self.assertEqual(r.stdout.split("REASON=")[0].strip(), f"/run/bko-be/old\t{self.AT}/old")

    def test_one_directory_on_the_stick(self):
        r = self.copies(self.be("rpool/ROOT/old", "old"), self.be("rpool/ROOT/old/var", "old/var"),
                        self.be("zroot/ROOT/b", "zroot/ROOT/b"))
        self.assertIn(f"BE_COPIES=[{self.AT}]", r.stdout, r.stdout + r.stderr)
        # Names with dots in them, .. too, are names like any other (the
        # review of F6, 2026-12-16).
        r = self.copies(self.be("zroot/ROOT/void..old", "void..old"), self.be("zroot/ROOT/void..old/v", "void..old/..v"),
                        self.be("zroot/ROOT/.x", ".x"), self.be("zroot/ROOT/x..", "x../..."))
        self.assertIn(f"BE_COPIES=[{self.AT}]", r.stdout, r.stdout + r.stderr)
        r = self.copies({"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b", "at": "/x/0b0b"})
        self.assertIn("BE_COPIES=[]", r.stdout, r.stdout + r.stderr)

    def test_refused_when_not_so(self):
        # No `at`, two directories, a place that isn't the target's, one in
        # the tree, a target outside /run/bko-be.
        bad = [
            [self.be("rpool/ROOT/old", "old", "")],
            [self.be("rpool/ROOT/old", "old"), self.be("rpool/ROOT/new", "new", "/run/other/new")],
            [self.be("rpool/ROOT/old", "old", f"{self.AT}/new")],
            [self.be("rpool/ROOT/old", "old", f"{self.t}/src/run/old")],
            [dict(self.be("rpool/ROOT/old", "old"), target="/run/elsewhere/old")],
            [self.be("rpool/ROOT/old", "../old")],
            [self.be("rpool/ROOT/old", "old/..")],
            [self.be("rpool/ROOT/old", "old/../new")],
            [self.be("rpool/ROOT/old", "./old")],
            [self.be("rpool/ROOT/old", "old//var")],
            [self.be("rpool/ROOT/old", "..")],
            [self.be("rpool/ROOT/old", "old", f"{self.AT}/../be/old")],
        ]
        for extra in bad:
            r = self.copies(*extra)
            self.assertNotIn("BE_COPIES=[", r.stdout, extra)
            self.assertIn("REASON=", r.stdout)
            self.assertNotEqual(r.stdout.split("REASON=")[1].strip(), "", extra)


class RestoreFinds(unittest.TestCase):
    """bko-stick-restore's machine_layout: a PARTIAL run (D2) is a finished,
    checked backup, so its layout tells the machine's disks."""

    RESTORE = BIN / "bko-stick-restore"

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-stick-restore-finds-"))
        self.addCleanup(shutil.rmtree, t, True)

    def layout_of(self, *runs):
        m = Path(tempfile.mkdtemp(dir=self.t))
        for stamp, result in runs:
            d = m / "logs" / stamp
            d.mkdir(parents=True)
            (d / "layout.json").write_text("{}")
            (d / "RESULT").write_text(result + "\nstep: done\n")
        fn = function(self.RESTORE.read_text(), "machine_layout", "bko-stick-restore")
        r = subprocess.run([BASH, "-c", fn + f"machine_layout {m}"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip().replace(str(m) + "/", "")

    @unittest.skipUnless(BASH, "needs bash")
    def test_partial_counts(self):
        self.assertEqual(self.layout_of(("20261210-080728", "PARTIAL")), "logs/20261210-080728/layout.json")

    @unittest.skipUnless(BASH, "needs bash")
    def test_newest_pass_or_partial_not_fail(self):
        self.assertEqual(self.layout_of(("20261201-000000", "PASS"), ("20261205-000000", "PARTIAL"),
                                        ("20261209-000000", "FAIL")), "logs/20261205-000000/layout.json")
        self.assertEqual(self.layout_of(("20261211-000000", "FAIL")), "layout.json")


@unittest.skipUnless(BASH, "needs bash")
class ReadmeLoad(LibBase):
    """F9: README.txt's restore command names each disk by its /dev/disk/by-id
    link, never by the kernel name it had at the backup, its serial beside it."""

    def readme(self, only_disk="no"):
        t = self.t
        dev, byid = t / "dev", t / "by-id"
        dev.mkdir()
        byid.mkdir()
        for n in ("nvme0n1", "nvme1n1", "nvme0n1p1", "vda"):
            (dev / n).write_text("")
        for link, to in (("nvme-eui.0025385", "nvme0n1"), ("nvme-Samsung_990_S7KGNU0X123", "nvme0n1"),
                         ("nvme-Samsung_990_S7KGNU0X123-part1", "nvme0n1p1"), ("wwn-0x5002538e", "nvme1n1"),
                         ("nvme-WD_SN770_22X9", "nvme1n1")):
            os.symlink(dev / to, byid / link)
        exe(t / "bin" / "lsblk", textwrap.dedent("""\
            #!/bin/bash
            case ${@: -1} in
                */nvme0n1) echo "S7KGNU0X123" ;;
                */nvme1n1) echo "22X9" ;;
                *) echo "" ;;
            esac
            """))
        s = SCRIPT.read_text()
        fn = function(s, "disk_by_id") + function(s, "readme_load")
        r = self.run_bash(fn + f"BY_ID={byid} INTERNAL=(nvme0n1 nvme1n1 vda) ONLY_DISK={only_disk} SNAP_ID=abc; readme_load")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split("REASON=")[0], byid

    def test_by_id_with_the_serial_beside_it(self):
        out, b = self.readme()
        self.assertIn(f"--map nvme0n1={b}/nvme-Samsung_990_S7KGNU0X123 --erase {b}/nvme-Samsung_990_S7KGNU0X123 \\\n", out)
        self.assertIn(f"--map nvme1n1={b}/wwn-0x5002538e --erase {b}/wwn-0x5002538e \\\n", out)  # the WWN first
        self.assertIn(f"nvme0n1, serial S7KGNU0X123: {b}/nvme-Samsung_990_S7KGNU0X123\n", out)
        self.assertIn(f"nvme1n1, serial 22X9: {b}/wwn-0x5002538e\n", out)
        # No by-id link at all: the kernel name, said as one that can change.
        self.assertIn("--map vda=/dev/vda --erase /dev/vda \\\n", out)
        self.assertIn("vda, serial none: no /dev/disk/by-id name", out)
        self.assertNotIn("--only-disk", out)
        self.assertNotIn("--map nvme0n1=/dev/nvme0n1", out)

    def test_only_disk_by_id_too(self):
        out, b = self.readme("yes")
        self.assertIn(f"--erase {b}/nvme-Samsung_990_S7KGNU0X123 --only-disk {b}/nvme-Samsung_990_S7KGNU0X123 \\\n", out)
        self.assertIn("--erase /dev/vda --only-disk vda \\\n", out)

    def test_the_readme_runs_it(self):
        self.assertIn("\n    readme_load\n", SCRIPT.read_text())


@unittest.skipUnless(BASH, "needs bash")
class Binds(LibBase):

    def test_a_failed_bind_leaves_the_openers_tmpfs(self):
        # mount fails on sys; findmnt says everything is mounted (the
        # opener's tmpfs is at $SRC/run): only dev and proc come off.
        calls = self.t / "mounts"
        exe(self.t / "bin" / "mount", f'#!/bin/bash\necho "mount $*" >>{calls}\n[[ $3 != /sys ]]\n')
        exe(self.t / "bin" / "umount", f'#!/bin/bash\necho "umount $*" >>{calls}\n')
        exe(self.t / "bin" / "findmnt", "#!/bin/bash\nexit 0\n")
        r = self.run_bash('INTERNAL=(vda); DUMP_EXTRA=(); chroot_dump {}/out; echo "rc=$? BOUND=$BOUND"'.format(self.t))
        self.assertIn("rc=1 BOUND=no", r.stdout, r.stdout + r.stderr)
        um = [x for x in calls.read_text().splitlines() if x.startswith("umount")]
        self.assertEqual(um, [f"umount --recursive {self.t}/src/proc", f"umount --recursive {self.t}/src/dev"])

    def test_unbind_after_a_dump_takes_all_four(self):
        calls = self.t / "mounts"
        exe(self.t / "bin" / "mount", f'#!/bin/bash\necho "mount $*" >>{calls}\n')
        exe(self.t / "bin" / "umount", f'#!/bin/bash\necho "umount $*" >>{calls}\n')
        exe(self.t / "bin" / "findmnt", "#!/bin/bash\nexit 0\n")
        exe(self.t / "bin" / "chroot", "#!/bin/bash\necho '{}'\n")
        exe(self.t / "bin" / "env", '#!/bin/bash\nwhile [[ $1 == -i || $1 == *=* ]]; do shift; done\nexec "$@"\n')
        r = self.run_bash('INTERNAL=(vda); DUMP_EXTRA=(); chroot_dump {}/out; echo "rc=$? BOUND=$BOUND"'.format(self.t))
        self.assertIn("rc=0 BOUND=no", r.stdout, r.stdout + r.stderr)
        um = [x.split("/src/")[1] for x in calls.read_text().splitlines() if x.startswith("umount")]
        self.assertEqual(um, ["run", "sys", "proc", "dev"])


FAKE_HOLT = r'''#!/usr/bin/env python3
# A fake bko-holt: `source --help`, `source open`, `source close`, as the
# scenario file says.  Logs its argv (never a key's contents: it reads them).
import json, os, sys
t = os.environ["FAKE_T"]
sc = json.load(open(os.path.join(t, "scenario.json")))
with open(os.path.join(t, "calls"), "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\n")
a = sys.argv[1:]
if a[:2] == ["source", "--help"]:
    print("Usage: bko-holt source open --disk DISK... [--key-file NAME=FILE]...")
    sys.exit(0)
if a[:2] == ["source", "close"]:
    if sc.get("close"):
        print(json.dumps(sc["close"])); sys.exit(1)
    print(json.dumps({"format": "bko-holt-source", "action": "close", "ok": True, "nothing_open": True}))
    sys.exit(0)
keys = [a[i + 1] for i, x in enumerate(a) if x == "--key-file"]
contents = []
for k in keys:
    name, path = k.split("=", 1)
    st = os.stat(path)
    contents.append((name, open(path).read(), oct(st.st_mode & 0o777)))
with open(os.path.join(t, "keys-seen"), "a") as f:
    f.write(json.dumps(contents) + "\n")
base = {"format": "bko-holt-source", "action": "open", "closed": [], "close_problems": [], "degraded": [],
        "extra": [], "unmounted": [], "notes": [], "opened": []}
if sc.get("cut"):
    print(json.dumps(base)[:40], end="")
    print("bko-holt: standard output: No space left on device (os error 28)", file=sys.stderr); sys.exit(1)
if sc.get("refuse"):
    base.update(ok=False, refused=[sc["refuse"]])
    print(json.dumps(base)); sys.exit(1)
need = sc["need"]       # {dev: passphrase}
for dev, pw in need.items():
    if not any(c[1] == pw for c in contents):
        text = "%s is LUKS and needs a key: give --key-file NAME=FILE" % dev if not keys else "no key file given opens %s (the last try: No key available)" % dev
        base.update(ok=False, refused=[{"code": "no_key", "dev": dev, "text": text}])
        print(json.dumps(base)); sys.exit(1)
base.update(ok=True, refused=[], root={"kind": "dev", "dev": "/dev/mapper/vg0-root", "fstype": "ext4"})
print(json.dumps(base))
'''


@unittest.skipUnless(BASH, "needs bash")
class Open(LibBase):

    def setUp(self):
        super().setUp()
        exe(self.t / "bin" / "bko-holt", FAKE_HOLT)
        os.environ["FAKE_T"] = str(self.t)

    def scenario(self, **sc):
        (self.t / "scenario.json").write_text(json.dumps(sc))

    def open_it(self, stdin):
        return self.run_bash('INTERNAL=(vda vdb); open_source; echo "ROOT=$SRC_ROOT OPEN=$SRC_OPEN KEYS=${KEYS[*]}"', stdin)

    def seen(self):
        return [json.loads(x) for x in (self.t / "keys-seen").read_text().splitlines()]

    def test_wrong_then_right(self):
        self.scenario(need={"/dev/vda3": PASS_RIGHT})
        r = self.open_it(f"{PASS_WRONG}\n{PASS_RIGHT}\n")
        self.assertIn("ROOT=/dev/mapper/vg0-root OPEN=yes", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"KEYS=/dev/vda3={self.t}/work/keys/key-1", r.stdout)
        seen = self.seen()
        self.assertEqual(seen[0], [])
        self.assertEqual(seen[1], [["/dev/vda3", PASS_WRONG, "0o600"]], "no final newline, mode 600")
        self.assertEqual(seen[2], [["/dev/vda3", PASS_RIGHT, "0o600"]])
        calls = (self.t / "calls").read_text()
        log = (self.t / "work" / "run.log").read_text()
        for text in (calls, log, r.stdout, r.stderr):
            self.assertNotIn(PASS_RIGHT, text)
            self.assertNotIn(PASS_WRONG, text)
        self.assertIn("--disk /dev/vda --disk /dev/vdb", calls)
        self.assertIn("That passphrase doesn't open /dev/vda3 (try 2 of 3 next).", log)

    def test_one_passphrase_for_two_volumes(self):
        self.scenario(need={"/dev/vda3": PASS_RIGHT, "/dev/vdb1": PASS_RIGHT})
        r = self.open_it(f"{PASS_RIGHT}\n")
        self.assertIn("OPEN=yes", r.stdout, r.stdout + r.stderr)
        self.assertEqual(len(self.seen()), 2, "asked once: the file named for one volume opens the other")

    def test_three_wrong_stop(self):
        self.scenario(need={"/dev/vda3": PASS_RIGHT})
        r = self.open_it(f"a\nb\nc\n{PASS_RIGHT}\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("REASON=three passphrases were typed for /dev/vda3, and none of them opens it", r.stdout)
        self.assertEqual(len(self.seen()), 4)

    def test_no_answer_stops(self):
        self.scenario(need={"/dev/vda3": PASS_RIGHT})
        r = self.open_it("")
        self.assertIn("REASON=no passphrase was given for /dev/vda3", r.stdout)

    def test_given_key_file_used_first(self):
        self.scenario(need={"rpool": PASS_RIGHT})
        k = self.t / "work" / "given"
        k.write_text(PASS_RIGHT)
        os.chmod(k, 0o600)
        r = self.run_bash(f'INTERNAL=(vda); KEYS=(rpool={k}); open_source; echo "OPEN=$SRC_OPEN KEYS=${{KEYS[*]}}"')
        self.assertIn(f"OPEN=yes KEYS=rpool={k}", r.stdout, r.stdout + r.stderr)

    def test_refusal_in_v1_words(self):
        self.scenario(refuse={"code": "log_replay", "dev": "/dev/vda2", "text": "an XFS log that isn't clean"})
        r = self.open_it("")
        self.assertIn("REASON=the file system on /dev/vda2 wasn't shut down properly (its journal or log needs replaying).  "
                      "Start this PC normally, shut it down properly, and try again", r.stdout)

    def test_words_cut_short(self):
        self.scenario(cut=True)
        r = self.open_it("")
        self.assertIn("REASON=bko-holt source open failed (exit 1): bko-holt: standard output: No space left on device", r.stdout)

    def test_refusal_without_a_dev(self):
        self.scenario(refuse={"code": "two_roots", "dev": None, "text": "want one installed system, found 2: a, b"})
        r = self.open_it("")
        self.assertIn("REASON=more than one installed system was found on this PC's internal disks (want one installed system, "
                      "found 2: a, b): this backs up a PC with one", r.stdout)

    def test_close_after_open(self):
        self.scenario(need={})
        r = self.run_bash('INTERNAL=(vda); release_src() { :; }; open_source; close_source && echo "CLOSED $SRC_OPEN"')
        self.assertIn("CLOSED no", r.stdout, r.stdout + r.stderr)
        self.assertIn("source close --json", (self.t / "calls").read_text())

    def closed_with(self, **doc):
        self.scenario(need={}, close=doc)
        r = self.run_bash('INTERNAL=(vda); release_src() { :; }; open_source; close_source || echo "LEFT $SRC_OPEN"')
        self.assertIn("LEFT yes", r.stdout, r.stdout + r.stderr)
        return re.search("source close didn't close everything: (.*)", r.stdout).group(1)

    def test_a_close_that_fails_says_why(self):
        self.assertEqual(self.closed_with(refused=[{"code": "state_unreadable", "text": "S isn't JSON: x", "dev": None}],
                                          close_problems=[]), "S isn't JSON: x;")
        self.assertEqual(self.closed_with(refused=[], close_problems=[{"step": "umount /a", "why": "busy"}]),
                         "umount /a: busy;")


@unittest.skipUnless(BASH, "needs bash")
class ReleaseMnt(LibBase):
    """release_mnt over a fake /proc, as on ImgTest2's ubuntu24+img close
    (2026-12-15, bko-holt's copy of the same walk): the first process found
    in udevd's namespace was a udev worker, gone before nsenter opened its
    namespace.  The namespace must still be done, by the next process in it,
    and each namespace only once; our own is never entered."""

    def test_namespace_done_when_its_first_process_is_gone(self):
        t = self.t
        proc_ = t / "proc"
        d = "/mnt/bko-src"
        held = f"22 1 0:40 / {d} rw,relatime shared:9 - ext4 /dev/vda2 rw\n"
        free = "21 1 0:20 / / rw - ext4 /dev/sdz1 rw\n"
        # Glob order: 27677 464 468 500 600.
        for pid, ns, comm, info in [("self", "mnt:[1]", "bash", free),
                                    ("27677", "mnt:[2]", "(udev-worker)", held),
                                    ("464", "mnt:[3]", "systemd-resolve", held),
                                    ("468", "mnt:[2]", "systemd-udevd", held),
                                    ("500", "mnt:[2]", "udevadm", held),
                                    ("600", "mnt:[1]", "bash", held)]:
            p = proc_ / pid
            (p / "ns").mkdir(parents=True)
            os.symlink(ns, p / "ns" / "mnt")
            (p / "comm").write_text(comm + "\n")
            (p / "mountinfo").write_text(info)
        # nsenter -t PID -m umount --recursive DIR: the worker is gone by the
        # time nsenter opens its namespace.
        exe(t / "bin" / "nsenter", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$2" = 27677 ]; then
                rm -r {proc_}/27677
                echo "nsenter: cannot open /proc/$2/ns/mnt: No such file or directory" >&2
                exit 1
            fi
            echo "$*" >> {t}/nsenter.log
            """))
        fn = function(LIB.read_text(), "release_mnt", "bko-stick-lib")
        self.assertIn("/proc/", fn)
        r = self.run_bash(f"release_mnt {d}", extra=fn.replace("/proc/", f"{proc_}/"))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        log = t / "nsenter.log"
        self.assertEqual(log.read_text() if log.exists() else "",
                         f"-t 464 -m umount --recursive {d}\n-t 468 -m umount --recursive {d}\n",
                         r.stdout + r.stderr)


class Script(unittest.TestCase):
    """What bko-stick-backup says of the stacked path, read off its text."""

    def test_plain_disks_keep_v1s_path(self):
        t = SCRIPT.read_text()
        m = re.search(r"^if stacked_disks; then\n(.*?)^else\n(.*?)^fi\n", t, re.M | re.S)
        self.assertTrue(m, "the stacked/plain fork moved")
        plain = m.group(2)
        for line in ("refuse_unhandled", "find_roots", 'mount_installed "$ROOT"',
                     'refuse_unmounted "$THIS backs up only what the installed system mounts"'):
            self.assertIn(line, plain)
        self.assertIn("open_stacked", m.group(1))
        self.assertIn("open_source", function(t, "open_stacked"))
        self.assertNotIn("--allow-uncovered", t, "D9's filesystems need no --allow-uncovered")

    def test_plain_disks_with_an_esp_nothing_mounts_open_as_stacks(self):
        # E6: an ESP the installed system never mounts takes the stacked
        # path (source open's D9), after the plain mounts are gone; else v1's
        # refusal of what nothing mounts.
        t = SCRIPT.read_text()
        plain = re.search(r"^if stacked_disks; then\n.*?^else\n(.*?)^fi\n", t, re.M | re.S).group(1)
        e6 = re.search(r"if unmounted_esps; then\n(.*?)\n        else\n(.*?)\n        fi\n", plain, re.S)
        self.assertTrue(e6, plain)
        self.assertLess(plain.index('mount_installed "$ROOT"'), plain.index("if unmounted_esps"))
        self.assertLess(e6.group(1).index('umount -R "$SRC"'), e6.group(1).index("open_stacked"))
        self.assertIn("refuse_unmounted", e6.group(2))

    def test_backup_carries_headers_and_tags(self):
        t = SCRIPT.read_text()
        self.assertIn('--keep-luks-header all --luks-header-dir "$HDR_DIR"', t)
        self.assertIn('--add-file "/.bko-holt/luks-headers/$f=$HDR_DIR/$f"', t)
        self.assertIn('opts+=(--tag "$tg")', t)
        self.assertIn('tag --add "partial:$PARTIAL" "$SNAP_ID"', t)
        self.assertLess(t.index('tag --add "partial:$PARTIAL"'), t.index('tag --remove bko-unchecked "$SNAP_ID"'))
        # Plain disks: a backup's exit 3 still stops the run, as v1's must did.
        self.assertIn('if [[ $STACKED == no ]]; then\n    far_run backup - "${bk[@]}" || die', t)

    def test_each_retag_looked_up_by_the_first_id(self):
        # rustic's tag --add and --remove can't go in one call, and every
        # rewrite keeps the first ID as "original": a PARTIAL run's second
        # lookup must ask for the backup's own ID, not the first retag's.
        t = SCRIPT.read_text()
        self.assertIn("FIRST_ID=$SNAP_ID\nif [[ $PARTIAL -gt 0 ]]", t)
        self.assertEqual(t.count('renamed "$WORK/snapshots-after.json" "$FIRST_ID"'), 2)
        self.assertNotIn('renamed "$WORK/snapshots-after.json" "$SNAP_ID"', t)
        a, b, c = "a" * 64, "b" * 64, "c" * 64
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "snaps.json"
            # A tagged partial (B, original A), then B untagged (C, original A):
            # A and B are forgotten.
            p.write_text(json.dumps([{"id": c, "time": "2026-12-09T10:00:00Z", "tree": "t", "original": a}]))
            r = subprocess.run(["python3", str(BIN / "bko-store"), "renamed", str(p), a],
                               capture_output=True, text=True, timeout=60)
            self.assertEqual(r.stdout.strip(), c, r.stderr)
            r = subprocess.run(["python3", str(BIN / "bko-store"), "renamed", str(p), b],
                               capture_output=True, text=True, timeout=60)
            self.assertNotEqual(r.stdout.strip(), c, "B's own ID finds nothing: the bug the first ID avoids")

    def test_close_on_every_exit_path(self):
        t = SCRIPT.read_text()
        fin = function(t, "finish")
        self.assertIn("close_source", fin)
        self.assertLess(fin.index("close_source"), fin.index('rm -rf "$WORK/keys"'))

    def test_no_passphrase_in_argv(self):
        lib = LIB.read_text()
        ask = function(lib, "ask_passphrase", "bko-stick-lib")
        self.assertIn("printf '%s' \"$pp\" >\"$2\"", ask)
        self.assertIn("umask 077", ask)
        self.assertNotRegex(ask, r"say [^\n]*\$pp")


if __name__ == "__main__":
    unittest.main()
