"""bko-stick-restore --any-disk (docs/design/boot-menu.md, "Restore this PC",
step B3): scan_backups and choose_backup run alone against fakes, and the
console's item 6 and bko.restore read off its text.

lsblk, blkid, findmnt, mount, umount and udevadm are fakes reading a JSON
fixture; a "mount" copies a fixture tree into the mount point and "umount"
empties it.  Nothing here can reach a disk.  Runs anywhere with bash (3.2
too) and python3."""

import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("bko-stick-restore's tests don't run as root")

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
BIN = REPO / "stick" / "layer" / "usr" / "local" / "bin"
SCRIPT = BIN / "bko-stick-restore"
LIB = BIN / "bko-stick-lib"
CONSOLE = REPO / "stick" / "layer" / "usr" / "lib" / "backotter" / "console"
BASH = shutil.which("bash")


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}() in bko-stick-restore"
    return m.group(0)


# The fakes: each logs its arguments to $FAKE_T/calls, and reads $FAKE_T/fx.json:
#   {"order": [disk...], "disks": {NAME: {"type", "model", "size", "serial", "tran",
#    "fs": whole-disk fs, "parts": [{"name", "fs", "uuid", "label"}]}},
#    "mounted": {DEV: DIR}}
FAKE = r'''#!/usr/bin/env python3
import json, os, shutil, sys
T = os.environ["FAKE_T"]
me = os.path.basename(sys.argv[0])
a = sys.argv[1:]
with open(os.path.join(T, "calls"), "a") as f:
    f.write(me + " " + " ".join(a) + "\n")
fx = json.load(open(os.path.join(T, "fx.json")))
disks = fx["disks"]

def dev_info(dev):
    for n, d in disks.items():
        if dev == "/dev/" + n:
            return {"fs": d.get("fs", ""), "uuid": "", "label": ""}
        for p in d.get("parts", []):
            if p["name"] == dev:
                return p
    return None

def fill(src, dst):
    if not os.path.isdir(src):
        sys.exit(32)
    shutil.copytree(src, dst, dirs_exist_ok=True)

if me == "lsblk":
    s = " ".join(a)
    if s == "-dnro NAME,TYPE":
        for n in fx["order"]:
            print(n, disks[n].get("type", "disk"))
    elif s.startswith("-nrpo NAME,TYPE /dev/"):   # not -l with -r: util-linux 2.41 refuses both
        n = a[-1][5:]
        print("/dev/" + n, disks[n].get("type", "disk"))
        for p in disks[n].get("parts", []):
            print(p["name"], "part")
    elif s == "-nrpo NAME,TYPE":
        for n in fx["order"]:
            print("/dev/" + n, disks[n].get("type", "disk"))
            for p in disks[n].get("parts", []):
                print(p["name"], "part")
    elif s.startswith("-snro NAME,TYPE /dev/"):  # a device and what it sits on
        for n in fx["order"]:
            if a[-1] == "/dev/" + n:
                print(n, disks[n].get("type", "disk"))
            elif any(p["name"] == a[-1] for p in disks[n].get("parts", [])):
                print(a[-1][5:], "part")
                print(n, disks[n].get("type", "disk"))
    elif a[0] == "-dno" and a[1] in ("MODEL", "SIZE", "SERIAL", "TRAN"):
        print(disks.get(a[-1][5:], {}).get(a[1].lower(), ""))
    else:
        sys.exit(1)
elif me == "blkid":
    # -p -s KEY -o value DEV
    p = dev_info(a[-1])
    v = (p or {}).get({"TYPE": "fs", "UUID": "uuid", "LABEL": "label"}[a[2]], "")
    if not v:
        sys.exit(2)
    print(v)
elif me == "findmnt":
    if a[:2] == ["-rn", "-S"]:
        t = fx.get("mounted", {}).get(a[2])
        if not t:
            sys.exit(1)
        print(t)
    else:
        sys.exit(1)
elif me == "mount":
    if a[0] == "--bind":
        fill(a[1], a[2])
    elif a[0] == "-o" and a[1].startswith("remount"):
        pass
    elif a[0] == "-t" and a[2] == "-o":
        fill(os.path.join(T, "trees", os.path.basename(a[4])), a[5])
    else:
        sys.exit(1)
elif me == "umount":
    d = a[-1]
    for n in os.listdir(d):
        p = os.path.join(d, n)
        shutil.rmtree(p) if os.path.isdir(p) and not os.path.islink(p) else os.remove(p)
elif me == "udevadm":
    if a and a[0] == "settle":
        c = os.path.join(T, "settles")
        n = int(open(c).read()) + 1 if os.path.exists(c) else 1
        open(c, "w").write(str(n))
        # A disk plugged in before the Nth look (the "No backups found" question's Enter).
        nxt = os.path.join(T, "fx-%d.json" % n)
        if os.path.exists(nxt):
            shutil.copy(nxt, os.path.join(T, "fx.json"))
'''


def layout(serial, host="the-stick"):
    return json.dumps({"host": {"hostname": host}, "os": {"pretty_name": "BackOtter rescue"},
                       "storage": {"disks": [{"name": "vda", "size_bytes": 1073741824, "serial": serial,
                                              "model": "QEMU HARDDISK", "partition_table": {"kind": "gpt"}}]}})


def machine(top, rel, host, serial="X", old=False, readme=True):
    d = top / rel
    (d / "repo").mkdir(parents=True)
    (d / "repo" / "config").write_text("cfg")
    if old:
        (d / "layout.json").write_text(layout(serial))
    else:
        (d / "logs" / "20261206-135612").mkdir(parents=True)
        (d / "logs" / "20261206-135612" / "layout.json").write_text(layout(serial))
        (d / "logs" / "20261206-135612" / "RESULT").write_text("PASS\n")
    if readme:
        (d / "README.txt").write_text(f"Machine:     {host}, Debian 13\nLast backup: 20261206-135612\n")


@unittest.skipUnless(BASH, "needs bash")
class AnyDisk(unittest.TestCase):

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-anydisk-"))
        self.addCleanup(shutil.rmtree, t, True)
        for d in ("bin", "trees", "probe", "bk", "run"):
            (t / d).mkdir()
        for n in ("lsblk", "blkid", "findmnt", "mount", "umount", "udevadm"):
            exe(t / "bin" / n, FAKE)
        os.environ["FAKE_T"] = str(t)
        text = SCRIPT.read_text()
        self.funcs = "".join(function(text, n) for n in (
            "fs_opts", "scan_backups", "bk_disks", "choose_backup", "machine_dir", "machine_layout", "layout_info",
            "printable", "serials_of", "serial_hits", "serial_disk", "made_elsewhere", "matches", "src_words", "machine_rest", "machine_id",
            "machine_text"))
        self.funcs += re.search(r"^stamp_text\(\) \{.*\}\n", text, re.M).group(0)
        # The stick (sdb): partition 4 a btrfs with the marker, two machines,
        # restorable.json naming the second, one unfinished and one badly named.
        tr = t / "trees"
        s = tr / "sdb4"
        (s / "backotter").mkdir(parents=True)
        (s / "backotter-backup.json").write_text("{}")
        (s / "restorable.json").write_text('{"machine": "backotter/machines/bbbb"}')
        machine(s, "backotter/machines/aaaa", "lovelace")
        machine(s, "backotter/machines/bbbb", "babbage")
        machine(s, "backotter/machines/nnnn", "unfinished", readme=False)
        machine(s, "backotter/machines/x y", "badname")
        # A rescue disk on USB (as mybig512): XFS with the marker, an old stick's
        # folder, made on this PC's disk (its serial S1).
        machine(tr / "sdc4", "backups/machines/cccc", "turing", serial="S1", old=True)
        (tr / "sdc4" / "backotter-backup.json").write_text("{}")
        # A store without the marker: not a BackOtter backup partition.
        machine(tr / "sdd1", "backotter/machines/dddd", "hopper")
        (tr / "sda1").mkdir()
        # One mounted already (from a shell): read where it is, not mounted again.
        e = t / "mnt-sde1"
        machine(e, "backotter/machines/eeee", "noether")
        (e / "backotter-backup.json").write_text("{}")
        self.fx = {
            "order": ["sda", "sdb", "sdc", "sdd", "sde", "sr0"],
            "disks": {
                "sda": {"model": "Samsung SSD", "size": "512G", "serial": "S1",
                        "parts": [{"name": "/dev/sda1", "fs": "ext4"}, {"name": "/dev/sda2", "fs": "crypto_LUKS"}]},
                "sdb": {"model": "Gigastone", "size": "64G", "serial": "G1", "tran": "usb", "fs": "iso9660",
                        "parts": [{"name": "/dev/sdb1", "fs": "iso9660"}, {"name": "/dev/sdb3", "fs": "vfat", "label": "BACKOTTER"},
                                  {"name": "/dev/sdb4", "fs": "btrfs", "uuid": "U1", "label": "BKOBACKUP"}]},
                "sdc": {"model": "Samsung T7", "size": "476.9G", "serial": "T7", "tran": "usb",
                        "parts": [{"name": "/dev/sdc4", "fs": "xfs", "label": "mybig512"}]},
                "sdd": {"model": "WD", "size": "1T", "serial": "W1", "parts": [{"name": "/dev/sdd1", "fs": "xfs"}]},
                "sde": {"model": "Kingston", "size": "240G", "serial": "K1", "parts": [{"name": "/dev/sde1", "fs": "btrfs", "uuid": "U5"}]},
                "sr0": {"type": "rom"},
            },
            "mounted": {"/dev/sde1": str(e)},
        }
        self.write_fx(self.fx)

    def write_fx(self, fx, name="fx.json"):
        (self.t / name).write_text(json.dumps(fx))

    def run_bash(self, snippet, stdin="", opt_machine="", stick="sdb"):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C PATH={t}/bin:$PATH
. {LIB}
RUN={t}/run LOG={t}/run.log STEP=x REASON= MARK=backotter-backup.json PROBE={t}/probe BK={t}/bk
STICK={stick} CONFIG_DEV= OPT_MACHINE={opt_machine} HOLD_DISKS=() BK_MNT=no TO_MENU=no MACHINES=()
PARTNO=4 BKON="this stick" BKPART="the stick's partition 4" BKTHING="the stick"
FOUND=() FOUND_TEXT=() FOUND_MATCH=()
die() {{ echo "DIED: $*"; exit 1; }}
real_disk() {{ [[ $1 != sr0 ]]; }}
find_disks() {{ INTERNAL=(sda); }}
stick_look() {{ :; }}
from_ram() {{ [[ ${{FAKE_RAM:-no}} == yes ]]; }}
hsize() {{ echo "$1 B"; }}
{self.funcs}
trap 'echo "TO_MENU=$TO_MENU"' EXIT
{snippet}
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def calls(self):
        p = self.t / "calls"
        return p.read_text().splitlines() if p.exists() else []

    def test_every_disks_backups_listed_the_sticks_first(self):
        r = self.run_bash('scan_backups; for i in "${!FOUND[@]}"; do echo "F=${FOUND[$i]}|${FOUND_MATCH[$i]}|${FOUND_TEXT[$i]}"; done')
        found = [l[2:] for l in r.stdout.splitlines() if l.startswith("F=")]
        self.assertEqual([f.split("|")[0] for f in found], [
            "/dev/sdb4\tbtrfs\tsdb\tbbbb", "/dev/sdb4\tbtrfs\tsdb\taaaa",
            "/dev/sdc4\txfs\tsdc\tcccc", "/dev/sde1\tbtrfs\tsde\teeee"], r.stdout + r.stderr)
        self.assertEqual([f.split("|")[1] for f in found], ["no", "no", "yes", "no"])
        self.assertEqual(found[0].split("|")[2],
                         "babbage, Debian 13, newest backup 2026-12-06 13:56 UTC; disks: vda (1073741824 B, QEMU HARDDISK, serial X); on this stick")
        self.assertEqual(found[2].split("|")[2],
                         "turing, Debian 13, newest backup 2026-12-06 13:56 UTC; disks: vda (1073741824 B, QEMU HARDDISK, serial S1), "
                         "made on this PC's disks; on /dev/sdc (Samsung T7, 476.9G, serial T7), sdc4 (xfs, labelled mybig512)")
        calls = self.calls()
        p = self.t / "probe"
        # Read-only, nothing replayed; each unmounted at once; the one mounted already not mounted again.
        self.assertIn(f"mount -t btrfs -o ro,rescue=nologreplay,nodev,nosuid,noexec /dev/sdb4 {p}", calls)
        self.assertIn(f"mount -t xfs -o ro,norecovery,loop,nodev,nosuid,noexec /dev/sdc4 {p}", calls)
        self.assertIn(f"mount -t ext4 -o ro,noload,loop,nodev,nosuid,noexec /dev/sda1 {p}", calls)
        self.assertIn(f"mount -t xfs -o ro,norecovery,loop,nodev,nosuid,noexec /dev/sdd1 {p}", calls)
        mounts = [c for c in calls if c.startswith("mount ")]
        self.assertEqual(len(mounts), 4, mounts)
        self.assertEqual(len([c for c in calls if c.startswith("umount ")]), 4)
        self.assertFalse(any("sde1" in c or "sda2" in c or "sdb3" in c or "sdb1" in c for c in mounts))
        self.assertEqual(list(p.iterdir()), [], "nothing left mounted")

    def test_a_btrfs_on_two_devices_is_looked_in_once(self):
        self.fx["disks"]["sdd"]["parts"] = [{"name": "/dev/sdd1", "fs": "btrfs", "uuid": "U1"}]
        self.write_fx(self.fx)
        r = self.run_bash('scan_backups; echo "N=${#FOUND[@]}"')
        self.assertIn("N=4", r.stdout, r.stdout + r.stderr)
        self.assertFalse(any("sdd1" in c for c in self.calls() if c.startswith("mount ")))

    def test_without_the_stick_the_other_disks_are_listed(self):
        r = self.run_bash('scan_backups; for f in "${FOUND[@]}"; do echo "F=$f"; done', stick="")
        found = [l[2:] for l in r.stdout.splitlines() if l.startswith("F=")]
        # The stick is only another disk: its backups in the kernel's order.
        self.assertEqual([f.split("\t")[3] for f in found], ["aaaa", "bbbb", "cccc", "eeee"], r.stdout + r.stderr)

    def test_the_pick_is_mounted_read_only_and_its_disk_held(self):
        r = self.run_bash('choose_backup; echo "MID=$MID BKDEV=$BKDEV HOLD=${HOLD_DISKS[*]:-} BK_MNT=$BK_MNT"; '
                          'echo "BKON=$BKON"; echo "BKPART=$BKPART"; echo "BKTHING=$BKTHING"', "3\n")
        self.assertIn("MID=cccc BKDEV=/dev/sdc4 HOLD=sdc BK_MNT=yes", r.stdout, r.stdout + r.stderr)
        self.assertIn("BKON=/dev/sdc (Samsung T7, 476.9G, serial T7)", r.stdout)
        self.assertIn("BKPART=/dev/sdc4 on /dev/sdc (Samsung T7, 476.9G, serial T7)", r.stdout)
        self.assertIn("BKTHING=the disk", r.stdout)
        self.assertIn("The backups found, this stick's first:", r.stdout)
        self.assertIn(f"mount -t xfs -o ro,norecovery,loop,nodev,nosuid,noexec /dev/sdc4 {self.t}/bk", self.calls())

    def test_every_disk_of_a_btrfs_on_several_is_held(self):
        # sdd1 and sde1 are one btrfs (U5): listed once, through sdd1; both disks held.
        self.fx["disks"]["sdd"]["parts"] = [{"name": "/dev/sdd1", "fs": "btrfs", "uuid": "U5"}]
        self.fx["mounted"] = {}
        (self.t / "trees" / "sdd1" / "backotter-backup.json").write_text("{}")
        self.write_fx(self.fx)
        r = self.run_bash('choose_backup; echo "MID=$MID BKDEV=$BKDEV HOLD=${HOLD_DISKS[*]:-}"', opt_machine="dddd")
        self.assertIn("MID=dddd BKDEV=/dev/sdd1 HOLD=sdd sde", r.stdout, r.stdout + r.stderr)
        self.assertFalse(any("sde1" in c for c in self.calls() if c.startswith("mount ")))

    def test_an_ext4_backup_holds_its_disk_only(self):
        (self.t / "trees" / "sda1" / "backotter-backup.json").write_text("{}")
        machine(self.t / "trees" / "sda1", "backotter/machines/ffff", "fermi")
        r = self.run_bash('choose_backup; echo "MID=$MID HOLD=${HOLD_DISKS[*]:-}"', opt_machine="ffff")
        self.assertIn("MID=ffff HOLD=sda", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"mount -t ext4 -o ro,noload,loop,nodev,nosuid,noexec /dev/sda1 {self.t}/bk", self.calls())

    def test_enter_takes_the_only_one_made_here(self):
        r = self.run_bash('choose_backup; echo "MID=$MID"', "\n")
        self.assertIn("MID=cccc", r.stdout, r.stdout + r.stderr)

    def test_the_sticks_backup_is_not_held(self):
        r = self.run_bash('choose_backup; echo "MID=$MID HOLD=${HOLD_DISKS[*]:-none} BKON=$BKON BKPART=$BKPART"', "1\n")
        self.assertIn("MID=bbbb HOLD=none BKON=this stick BKPART=the stick's partition 4", r.stdout, r.stdout + r.stderr)

    def test_one_mounted_already_is_read_through_a_read_only_bind(self):
        r = self.run_bash('choose_backup; echo "MID=$MID"', opt_machine="eeee")
        self.assertIn("MID=eeee", r.stdout, r.stdout + r.stderr)
        calls = self.calls()
        bind = calls.index(f"mount --bind {self.t}/mnt-sde1 {self.t}/bk")
        self.assertEqual(calls[bind + 1], f"mount -o remount,bind,ro {self.t}/bk")
        self.assertNotIn("Choose", r.stdout, "--machine asks nothing")

    def test_machine_not_found(self):
        r = self.run_bash('choose_backup', opt_machine="zzzz")
        self.assertIn("DIED: --machine zzzz: no disk holds a finished backup of that name", r.stdout)

    def test_anything_but_a_number_stops(self):
        r = self.run_bash('choose_backup; echo REACHED', "x\n")
        self.assertNotIn("REACHED", r.stdout)
        self.assertEqual(r.returncode, 1)
        self.assertFalse(any(c.endswith("/bk") for c in self.calls()), "nothing mounted at BK")

    def test_none_found_asks_and_looks_again_then_menu(self):
        self.write_fx({"order": ["sda", "sdb"], "disks": {"sda": self.fx["disks"]["sda"],
                       "sdb": {"model": "Gigastone", "size": "64G", "serial": "G1", "parts": []}}})
        r = self.run_bash('choose_backup; echo REACHED', "\n\nm\n")
        self.assertEqual(r.stdout.count("No backups found on this stick or any other disk.  Plug in the disk "
                                        "that holds one and press Enter, or m for the menu"), 3, r.stdout + r.stderr)
        self.assertEqual((self.t / "settles").read_text(), "3", "a look each time")
        self.assertNotIn("REACHED", r.stdout)
        self.assertIn("TO_MENU=yes", r.stdout)
        self.assertNotIn("unplug the stick", r.stdout)

    def test_a_disk_plugged_in_at_the_question_is_found(self):
        later = json.loads(json.dumps(self.fx))
        self.write_fx({"order": ["sda"], "disks": {"sda": self.fx["disks"]["sda"]}})
        later["order"] = ["sda", "sdc"]
        self.write_fx(later, "fx-2.json")
        os.environ["FAKE_RAM"] = "yes"
        self.addCleanup(os.environ.pop, "FAKE_RAM", None)
        r = self.run_bash('choose_backup; echo "MID=$MID TO_MENU_NOW=$TO_MENU"', "\n\n", stick="")
        self.assertIn("Running from RAM: you may unplug the stick now", r.stdout)
        self.assertIn("The backups found:", r.stdout, r.stdout + r.stderr)
        self.assertIn("MID=cccc TO_MENU_NOW=no", r.stdout, "the only one, made here: Enter takes it")

    def only_another_machines(self):
        # One backup on any disk, and it was made on another machine (eeee's
        # disk has serial X; this PC's sda is S1).
        self.write_fx({"order": ["sda", "sde"], "disks": {"sda": self.fx["disks"]["sda"], "sde": self.fx["disks"]["sde"]},
                       "mounted": self.fx["mounted"]})

    def test_the_only_one_found_is_no_default_when_another_machines(self):
        self.only_another_machines()
        r = self.run_bash('choose_backup; echo REACHED', "\n", stick="")
        # (read -p shows no prompt without a terminal: the answer tells.)
        self.assertIn("not confirmed; nothing was changed", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("REACHED", r.stdout, "another machine's backup is never the default: Enter takes nothing")
        self.assertEqual(r.returncode, 1)
        self.assertFalse(any(c.endswith("/bk") for c in self.calls()), "nothing mounted at BK")

    def test_the_only_one_found_another_machines_is_taken_by_its_number(self):
        self.only_another_machines()
        r = self.run_bash('choose_backup; echo "MID=$MID"', "1\n", stick="")
        self.assertIn("MID=eeee", r.stdout, r.stdout + r.stderr)

    def test_several_none_made_here_no_default(self):
        self.fx["disks"]["sda"]["serial"] = "S9"
        self.write_fx(self.fx)
        r = self.run_bash('choose_backup; echo REACHED', "\n")
        self.assertIn("not confirmed; nothing was changed", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("REACHED", r.stdout)

    def twin_serial(self):
        # sdd is internal here too, and has sda's serial S1 (NVMe namespaces of
        # one controller, or two no-name SSDs): S1 names neither disk.
        self.fx["disks"]["sdd"]["serial"] = "S1"
        self.write_fx(self.fx)
        return 'find_disks() { INTERNAL=(sda sdd); }; INTERNAL=(sda sdd); '

    def test_a_serial_two_internal_disks_have_names_none(self):
        pre = self.twin_serial()
        r = self.run_bash(pre + 'serial_disk S1 && echo "HIT=$(serial_disk S1)" || echo NONE; '
                          'serial_disk W1 || echo NONE-W1; INTERNAL=(sda); echo "ONE=$(serial_disk S1)"')
        out = r.stdout.split()
        self.assertIn("NONE", out, r.stdout + r.stderr)
        self.assertNotIn("HIT=sda", r.stdout)
        self.assertIn("NONE-W1", out, "W1 is no disk's now")
        self.assertIn("ONE=sda", out, "one disk with it: that disk")

    def test_serial_hits_names_every_disk_with_it(self):
        # (bko-stick-restore's disk question tells none from several: audit
        # 2026-12-23 review, F1.)
        pre = self.twin_serial()
        r = self.run_bash(pre + 'echo "TWO=$(serial_hits S1 | paste -sd, -)"; echo "NO=$(serial_hits W1 | paste -sd, -)"')
        self.assertIn("TWO=sda,sdd", r.stdout.split(), r.stdout + r.stderr)
        self.assertIn("NO=", r.stdout.split())

    def test_the_disk_question_names_the_disks_that_share_a_serial(self):
        # The text of the mapping loop: several with the serial are named, not
        # "isn't in this PC".
        text = SCRIPT.read_text()
        i = text.index('elif [[ ${#twins[@]} -gt 1 ]]; then')
        self.assertIn('may be any of the ${#twins[@]} disks here with that serial (${twins[*]})', text[i:i + 400])
        j = text.index('while IFS= read -r d; do twins+=("/dev/$d"); done < <(serial_hits "$serial")')
        self.assertLess(j, i)
        self.assertIn('if [[ $serial != - && -z ${OPT_MAP[$name]+x} ]]; then', text[j - 120:j])

    def test_a_twin_serial_is_no_match_and_no_default(self):
        pre = self.twin_serial()
        r = self.run_bash(pre + 'scan_backups; for i in "${!FOUND[@]}"; do echo "F=${FOUND[$i]}|${FOUND_MATCH[$i]}"; done')
        found = [l[2:] for l in r.stdout.splitlines() if l.startswith("F=")]
        self.assertEqual([f.split("|")[1] for f in found], ["no", "no", "no", "no"], r.stdout + r.stderr)
        # cccc was the only one made here: with the serial on two disks, Enter takes nothing.
        r = self.run_bash(pre + 'choose_backup; echo REACHED', "\n")
        self.assertNotIn("REACHED", r.stdout, r.stdout + r.stderr)
        self.assertIn("not confirmed; nothing was changed", r.stdout + r.stderr, r.stdout + r.stderr)

    def test_made_elsewhere(self):
        pre = self.twin_serial()
        r = self.run_bash(pre + 'for a in "sda S1" "sdd S1" "sda -" "sda K1"; do '
                          'set -- $a; echo "$1/$2=$(made_elsewhere "$1" "$2" || echo same)"; done; '
                          'INTERNAL=(sda); echo "sda/S1/one=$(made_elsewhere sda S1 || echo same)"')
        out = r.stdout.split()
        for want in ("sda/S1=twin", "sdd/S1=twin", "sda/-=other", "sda/K1=other", "sda/S1/one=same"):
            self.assertIn(want, out, r.stdout + r.stderr)

    def test_a_backup_disks_words_reach_the_screen_printable_only(self):
        # A crafted README.txt and layout (any plugged-in disk's): ESC[8m hides
        # what follows, ESC[2J clears the screen, \r and a cursor move overwrite
        # the line, a bell; none of it may reach the confirm screen's lines.
        esc = "\x1b"
        d = self.t / "trees" / "sdb4" / "backotter" / "machines" / "aaaa"
        (d / "README.txt").write_text(f"Machine:     love{esc}[8mlace, Debian{esc}[2J 13\r{esc}[1A\x07\n"
                                      "Last backup: 20261206-135612\n")
        lay = json.loads(layout("X"))
        lay["storage"]["disks"][0]["model"] = f"QEMU{esc}[8m HARDDISK\x9b2J"
        lay["storage"]["disks"][0]["serial"] = f"X{esc}[1A"
        lay["os"]["pretty_name"] = f"Evil{esc}]0;title\x07 OS"
        lj = d / "logs" / "20261206-135612" / "layout.json"
        lj.write_text(json.dumps(lay))
        r = self.run_bash(f'BK={self.t}/trees/sdb4; TOPDIR=$BK; '
                          'IFS=$\'\\t\' read -r h o < <(machine_id aaaa); echo "H=$h"; echo "O=$o"; '
                          'echo "T=$(machine_text aaaa)"; '
                          f'mv {d}/README.txt {d}/R; IFS=$\'\\t\' read -r h o < <(machine_id aaaa); echo "LH=$h"; echo "LO=$o"; '
                          'echo "W=$(src_words "v$(printf \'\\033\')da" 1 "S$(printf \'\\033[8m\')1" "M$(printf \'\\a\')x")"')
        out = r.stdout
        self.assertNotIn(esc, out, repr(out))
        self.assertNotIn("\x07", out)
        self.assertNotIn("\x9b", out)
        self.assertNotIn("\r", out)
        lines = dict(l.split("=", 1) for l in out.splitlines() if "=" in l and l[:2] in ("H=", "O=", "T=", "LH", "LO", "W="))
        self.assertEqual(lines["H"], "love[8mlace", repr(out))
        self.assertEqual(lines["O"], "Debian[2J 13[1A")
        self.assertTrue(lines["T"].startswith("love[8mlace, Debian[2J 13[1A, newest backup 2026-12-06 13:56 UTC; disks: "
                                              "vda (1073741824 B, QEMU[8m HARDDISK2J, serial X[1A)"), lines["T"])
        self.assertEqual(lines["LH"], "the-stick", "the layout's own, when README.txt has none")
        self.assertEqual(lines["LO"], "Evil]0;title OS")
        self.assertEqual(lines["W"], "vda (1 B, Mx, serial S[8m1)")

    def test_no_answer_stops(self):
        self.write_fx({"order": ["sda"], "disks": {"sda": self.fx["disks"]["sda"]}})
        r = self.run_bash('choose_backup', "")
        self.assertIn("DIED: no answer", r.stdout)
        self.assertIn("TO_MENU=no", r.stdout)


class Texts(unittest.TestCase):
    """The flow and the console, read off their text."""

    def test_any_disk_flow(self):
        t = SCRIPT.read_text()
        self.assertIn("--any-disk) ANY=yes; shift ;;", t)
        # Exit 4 only for the menu, after the statuses that say something was written.
        fin = function(t, "finish")
        self.assertLess(fin.index("[[ $ERASING == yes ]] && exit 2"), fin.index("[[ $TO_MENU == no ]] || exit 4"))
        # The stick-only path keeps its words.
        self.assertIn('nobackup() { die "This stick holds no backups: $*"; }', t)
        self.assertIn('BKON="this stick" BKPART="the stick\'s partition $PARTNO" BKTHING="the stick"', t)
        # Chosen before the tools and before the internal disks are found
        # (find_disks then leaves the backup's disk out).
        self.assertLess(t.index("\nchoose_backup\n"), t.index('step "the tools"'))
        self.assertLess(t.index("\nchoose_backup\n"), t.index('step "finding this PC\'s backup"'))

    @unittest.skipUnless(BASH, "needs bash")
    def test_what_a_stopped_backup_left_is_not_listed(self):
        def snap(n, *paths):
            return {"id": str(n), "time": "2026-12-22T0%d:00:00Z" % n, "tree": "t", "paths": list(paths), "tags": ["bko-unchecked"]}
        snaps = [snap(1, "/"), snap(2, "/run/bko-esp"), snap(3, "/run/bko-be"), snap(4, "/", "/run/bko-be", "/run/bko-esp"),
                 snap(5, "/mnt/bko-src"), snap(6), snap(7, "/run/bko-espx")]
        with tempfile.NamedTemporaryFile("w", suffix=".json") as f:
            json.dump([{"group_key": {}, "snapshots": snaps}], f)
            f.flush()
            r = subprocess.run([BASH, "-c", function(SCRIPT.read_text(), "snapshot_list") + 'snapshot_list "$1"', "x", f.name],
                               capture_output=True, text=True, timeout=60)
        self.assertEqual([line.split("\t")[0] for line in r.stdout.splitlines()], ["7", "6", "5", "4", "1"], r.stderr)

    def test_console(self):
        c = CONSOLE.read_text()
        self.assertIn("RESTORE_ANY_ARG=bko.restore", c)
        self.assertIn('"$RESTORE_ANY_ARG") echo restore-any; return 0 ;;', c)
        self.assertIn("restore-any) run_restore any boot ;;", c)
        self.assertIn("restore) run_restore stick boot ;;", c)
        self.assertIn('echo "  6) Restore this PC"', c)
        self.assertIn('read -r -p "Choose [1-6]: " choice', c)
        self.assertIn("6) run_restore any ;;", c)
        self.assertNotIn("stick_has_backup", c)
        self.assertIn("args=(--any-disk)", c)


@unittest.skipUnless(BASH, "needs bash")
class RamLine(unittest.TestCase):
    """The console's line on a toram boot: from RAM, or short of RAM from the stick."""

    def run_line(self, cmdline, cdrom_fs):
        t = Path(tempfile.mkdtemp(prefix="bko-ramline-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "cmdline").write_text(cmdline + "\n")
        exe(t / "bin" / "findmnt", f"#!/bin/sh\n[ -n '{cdrom_fs}' ] && echo '{cdrom_fs}'\n")
        body = function(CONSOLE.read_text(), "ram_line").replace("/proc/cmdline", str(t / "cmdline"))
        r = subprocess.run([BASH, "-c", f"export PATH={t}/bin:$PATH\n{body}\nram_line"],
                           capture_output=True, text=True, timeout=30)
        return r.stdout.strip()

    def test_lines(self):
        self.assertEqual(self.run_line("BOOT_IMAGE=/casper/vmlinuz toram bko.restore", "tmpfs"),
                         "Running from RAM: you may unplug the stick once it says so")
        self.assertEqual(self.run_line("BOOT_IMAGE=/casper/vmlinuz toram bko.restore", "iso9660"),
                         "Not enough RAM to copy the stick: running from it; leave it plugged in")
        self.assertEqual(self.run_line("BOOT_IMAGE=/casper/vmlinuz bko.restore", "iso9660"), "")
        self.assertEqual(self.run_line("BOOT_IMAGE=/casper/vmlinuz toram", ""), "")


if __name__ == "__main__":
    unittest.main()
