"""bko-stick-backup on stacked disks (docs/design/stick-stacks.md, step S4):
bko-stick-lib's stacked_disks, source_doc, source_refusal, open_source and
close_source, and bko-stick-backup's unreadable_list, run alone against fakes.

bko-holt is a fake that answers `source open` and `source close` as the real
one's documents do (holt-json.md, bko-holt-source); lsblk is a fake; nothing
here can reach a disk.  Everything runs anywhere with bash (3.2 too) and
python3."""

import json
import os
import re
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

    def test_refused_and_problems(self):
        d = doc(ok=False, refused=[{"code": "log_replay", "dev": "/dev/vda2", "text": "dirty\nlog"}],
                close_problems=[{"step": "md /dev/md/0", "why": "busy"}])
        self.assertEqual(self.part(d, "refused"), ["log_replay\t/dev/vda2\tdirty log"])
        self.assertEqual(self.part(d, "problems"), ["md /dev/md/0: busy"])


@unittest.skipUnless(BASH, "needs bash")
class Words(LibBase):

    def say(self, code, dev, text):
        r = self.run_bash(f"source_refusal {code} {dev} '{text}'")
        return r.stdout.split("REASON=")[0].strip()

    def test_v1_words(self):
        self.assertIn("/dev/vda2 wasn't shut down cleanly", self.say("log_replay", "/dev/vda2", "x"))
        self.assertIn("boot the installed system and shut it down properly first", self.say("log_replay", "/dev/vda2", "x"))
        self.assertIn("isn't mounted by the installed system, so it wouldn't be backed up; bko-stick-backup backs up only what the installed system mounts",
                      self.say("uncovered", "/dev/vdb1", "x"))
        self.assertIn("more than one installed system", self.say("two_roots", "-", "a b"))
        self.assertIn("opens only with this machine's own key", self.say("luks_machine_only", "/dev/vda3", "x"))
        self.assertIn("won't start without forcing it", self.say("needs_force", "/dev/md127", "x"))
        self.assertIn("refused (zfs_failed): boom", self.say("zfs_failed", "rpool", "boom"))


@unittest.skipUnless(BASH, "needs bash")
class Stacked(LibBase):

    def lsblk(self, by_disk):
        cases = "".join(f'"-lnro FSTYPE /dev/{d}") printf "%s\\n" {" ".join(repr(f) for f in fs)} ;;\n'
                        for d, fs in by_disk.items())
        exe(self.t / "bin" / "lsblk", f'#!/bin/bash\ncase "$*" in\n{cases}*) exit 1 ;;\nesac\n')

    def test_plain_disks_keep_v1(self):
        self.lsblk({"nvme0n1": ["", "vfat", "ext4", "swap"]})
        r = self.run_bash('INTERNAL=(nvme0n1); stacked_disks && echo STACKED || echo PLAIN "[$STACK_WHAT]"')
        self.assertIn("PLAIN []", r.stdout)

    def test_stacks_named(self):
        self.lsblk({"nvme0n1": ["", "vfat", "linux_raid_member", "crypto_LUKS"], "nvme1n1": ["zfs_member", "LVM2_member"]})
        r = self.run_bash('INTERNAL=(nvme0n1 nvme1n1); stacked_disks && echo "STACKED [$STACK_WHAT]"')
        self.assertIn("STACKED [md RAID, LUKS, ZFS, LVM]", r.stdout)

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
        self.assertIn("that passphrase doesn't open /dev/vda3 (try 2 of 3 next)", log)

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
        self.assertIn("REASON=/dev/vda2 wasn't shut down cleanly (its journal or log needs replaying); "
                      "boot the installed system and shut it down properly first", r.stdout)

    def test_close_after_open(self):
        self.scenario(need={})
        r = self.run_bash('INTERNAL=(vda); release_src() { :; }; open_source; close_source && echo "CLOSED $SRC_OPEN"')
        self.assertIn("CLOSED no", r.stdout, r.stdout + r.stderr)
        self.assertIn("source close --json", (self.t / "calls").read_text())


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
        self.assertIn("open_source", m.group(1))
        self.assertNotIn("--allow-uncovered", t, "D9's filesystems need no --allow-uncovered")

    def test_backup_carries_headers_and_tags(self):
        t = SCRIPT.read_text()
        self.assertIn('--keep-luks-header all --luks-header-dir "$HDR_DIR"', t)
        self.assertIn('--add-file "/.bko-holt/luks-headers/$f=$HDR_DIR/$f"', t)
        self.assertIn('opts+=(--tag "$tg")', t)
        self.assertIn('tag --add "partial:$PARTIAL" "$SNAP_ID"', t)
        self.assertLess(t.index('tag --add "partial:$PARTIAL"'), t.index('tag --remove bko-unchecked "$SNAP_ID"'))
        # Plain disks: a backup's exit 3 still stops the run, as v1's must did.
        self.assertIn('if [[ $STACKED == no ]]; then\n    must "${bk[@]}"', t)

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
