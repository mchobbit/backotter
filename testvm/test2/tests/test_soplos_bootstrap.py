"""soplos-bootstrap.sh (testvm/realworld: Soplos Linux by its own installer's
helper, from the rescue stick), its QEMU rehearsal and make-soplos.sh.  Their
headers say what has run.  Here, without a Soplos image: the arguments, the
arithmetic of the five layouts, the plan, the comparison with the helper's dry
run (a made-up log in the shape of the installer's source at 95c06396), the
refusal of a wrong disk with fake tools, no secret in a log or on a command
line, and the order of the steps.
No root, no disk: the script stops at its root check."""

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("soplos-bootstrap.sh's tests don't run as root")

import test_vitruvian_bootstrap as vit  # its function reader and its fake lsblk, findmnt, losetup

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "soplos-bootstrap.sh"
QEMU = TESTVM / "realworld" / "soplos-bootstrap-qemu.sh"
MAKE = TESTVM / "make-soplos.sh"
BASH = shutil.which("bash")
TEXT, QTEXT = SCRIPT.read_text(), QEMU.read_text()
CODE = vit.code(TEXT)
MIB, GIB = 1 << 20, 1 << 30
SIZE = 40 * GIB
SHA = "0123456789abcdef" * 4
IMAGE = {"SOPLOS_ISO_NAME": "soplos.iso", "SOPLOS_ISO_BYTES": "4000000000", "SOPLOS_ISO_SHA256": SHA}
ESP, BIOS, LINUX, SWAP, DATA = ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "21686148-6449-6e6f-744e-656564454649",
                                "0fc63daf-8483-4772-8e79-3d69d8477de4", "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
                                "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7")
FIVE = [("uefi", "grub"), ("uefi", "systemd-boot"), ("uefi", "limine"), ("bios", "grub"), ("bios", "limine")]
# The constants, from the script itself.
HEAD = "".join(re.findall(r"^(?:INSTALLER\w*|GUID_\w+|MIB|LOCALE|KARGS)=.*\n", TEXT, re.M))
FUNCTIONS = ("check_passphrase", "layout_parts", "min_root", "json_file", "plan_json", "part", "part_of", "expected_lines",
             "finished", "no_secret", "check_dry_run", "console_words")
SECRET, PASSWORD = 'open "the\\door" 9', "k3v9q2x7m1z8b4n6c5d0"


def bash(body, env=None, stdin=""):
    script = ('set -euo pipefail\ndie() { echo "die: $*"; exit 1; }\n' + HEAD
              + "".join(vit.function(n, TEXT) for n in FUNCTIONS) + body)
    return subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=60,
                          env=dict(os.environ, **(env or {})))


class Base(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        (self.t / "tester-password").write_text(PASSWORD + "\n")
        (self.t / "key").write_text(SECRET)

    def out(self, body, **kw):
        r = bash(body, **kw)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout


class Arguments(unittest.TestCase):
    """A good command line gets as far as "run it as root"; a bad one stops
    with its reason first."""

    GOOD = ("BKOSOPTEST", "/d/soplos.iso", "/d/keys", "soplostest", "limine", "LUKS")

    def run_script(self, args, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith("SOPLOS_")}
        e.update({k: v for k, v in dict(IMAGE, **env).items() if v is not None})
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30, env=e)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def refused(self, want, args, **env):
        out = self.run_script(args, **env)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def changed(self, i, word):
        return [*self.GOOD[:i], word, *self.GOOD[i + 1:]]

    def test_good(self):
        for loader in ("grub", "systemd-boot", "limine"):
            for mode in ("PLAIN", "LUKS"):
                self.assertIn("run it as root", self.run_script([*self.GOOD[:4], loader, mode]))

    def test_bad(self):
        self.refused("usage:", [])
        self.refused("usage:", self.GOOD[:5])
        self.refused("usage:", [*self.GOOD, "extra"])
        for i, word, want in ((0, "BKO SOP", "plain serial number"), (0, "S;rm", "plain serial number"), (0, "", "plain serial number"),
                              (1, "soplos.iso", "absolute paths"), (2, "keys", "absolute paths"),
                              (3, "Soplos", "plain host name"), (3, "a.b", "plain host name"), (3, "a-", "plain host name"),
                              (4, "refind", "LOADER is"), (4, "", "LOADER is"), (5, "luks", "PLAIN or LUKS"),
                              (1, "/d/other.iso", "not soplos.iso")):
            self.refused(want, self.changed(i, word))

    def test_the_image_s_facts_have_no_default(self):
        for name in IMAGE:
            self.refused("there is no default", self.GOOD, **{name: None})
        for bad in ({"SOPLOS_ISO_BYTES": "4G"}, {"SOPLOS_ISO_BYTES": "0"}, {"SOPLOS_ISO_SHA256": SHA[:63]}, {"SOPLOS_ISO_SHA256": SHA.upper()}):
            self.refused("there is no default", self.GOOD, **bad)
        for text in (CODE, vit.code(QTEXT), vit.code(MAKE.read_text())):
            for never in ("https://", "http://", "wget", "curl -"):
                self.assertNotIn(never, text)

    def test_the_headers_say_what_was_rehearsed(self):
        for text in (TEXT, QTEXT, MAKE.read_text()):
            self.assertTrue(text.splitlines()[1].startswith("# REHEARSED"))
        self.assertIn("# Never run on a real machine.", TEXT)


class Layouts(Base):
    def parts(self, firmware, loader, mode="PLAIN", size=SIZE):
        return [r.split() for r in self.out(f"layout_parts {firmware} {loader} {mode} {size}").splitlines()]

    def test_the_five_on_40_gib(self):
        # What eraseLayout (partitioning.ts) gives: the pieces before /, then / as the rest, then 8 GiB of swap.
        want = {("uefi", "grub"): [(GIB, "vfat", "/boot/efi", ESP)],
                ("uefi", "systemd-boot"): [(2 * GIB, "vfat", "/boot/efi", ESP)],
                ("uefi", "limine"): [(2 * GIB, "vfat", "/boot/efi", ESP)],
                ("bios", "grub"): [(MIB, "-", "-", BIOS)],
                ("bios", "limine"): [(MIB, "-", "-", BIOS), (2 * GIB, "vfat", "/boot/limine", DATA)]}
        for five in FIVE:
            before = want[five] + [(2 * GIB, "ext4", "/boot", LINUX)]
            used = sum(p[0] for p in before)
            pieces = before + [(SIZE - 2 * MIB - used - 8 * GIB, "btrfs", "/", LINUX), (8 * GIB, "swap", "-", SWAP)]
            at, rows = MIB, []
            for size, fs, mount, guid in pieces:
                rows.append([str(at), str(size), fs, mount, guid, "false"])
                at += size
            self.assertEqual(self.parts(*five), rows, five)
            self.assertEqual(at, SIZE - MIB)

    def test_one_worked_by_hand(self):
        self.assertEqual([r[:2] for r in self.parts("uefi", "limine")],
                         [["1048576", "2147483648"], ["2148532224", "2147483648"], ["4296015872", "30062673920"],
                          ["34358689792", "8589934592"]])

    def test_luks_is_on_the_root_alone(self):
        for five in FIVE:
            plain, luks = self.parts(*five), self.parts(*five, "LUKS")
            self.assertEqual([r[3] for r in luks if r[5] == "true"], ["/"])
            self.assertEqual([r[:5] for r in luks], [r[:5] for r in plain])

    def test_real_disk_sizes(self):
        # 256 and 512 GB disks aren't whole MiB: all is aligned, and the last MiB stays free.
        for size in (256060514304, 512110190592, SIZE + 512):
            for five in FIVE:
                rows = self.parts(*five, size=size)
                end = int(rows[-1][0]) + int(rows[-1][1])
                self.assertEqual(end, (size - MIB) // MIB * MIB)
                self.assertTrue(all(int(n) % MIB == 0 for r in rows for n in r[:2]))

    def test_smallest_root(self):
        for codename, gb in (("tyron", 18), ("tyson", 28), ("boro", 18), ("sway", 18)):
            self.assertEqual(int(self.out(f"min_root {codename}")), gb * 10**9 - 3 * GIB)
        self.assertLess(CODE.index("min_root \"$CODENAME\")"), CODE.index('helper "$W/dry-run.log"'))


class Plan(Base):
    def plan(self, firmware, loader, mode):
        return json.loads(self.out(f"layout_parts {firmware} {loader} {mode} {SIZE} | plan_json {firmware} {loader} {mode} "
                                   f"/dev/nvme0n1 soplostest {self.t}/tester-password {self.t}/key"))

    def test_plan(self):
        for five in FIVE:
            p = self.plan(*five, "LUKS")
            self.assertEqual((p["firmware"], p["bootloader"]), five)
            self.assertEqual(p["kernel"], {"flavor": "", "mode": "minimal"})
            self.assertEqual({k: p["disk"][k] for k in ("device", "mode", "filesystem", "encrypt", "passphrase", "swap", "shrink")},
                             {"device": "/dev/nvme0n1", "mode": "erase", "filesystem": "btrfs", "encrypt": True,
                              "passphrase": SECRET, "swap": "swap", "shrink": None})
            self.assertEqual(p["user"], {"fullName": "tester", "login": "tester", "hostname": "soplostest", "password": PASSWORD,
                                         "sameRootPassword": True, "rootPassword": ""})
            self.assertTrue(p["disk"]["layout"]["newTable"])
            self.assertEqual([x["encrypt"] for x in p["disk"]["layout"]["parts"] if x["mount"] == "/"], [True])
            self.assertEqual({x["action"] for x in p["disk"]["layout"]["parts"]}, {"create"})

    def test_a_plain_plan_has_no_passphrase(self):
        p = self.plan("bios", "grub", "PLAIN")
        self.assertEqual((p["disk"]["encrypt"], p["disk"]["passphrase"]), (False, ""))
        self.assertEqual({k: v for k, v in p["disk"]["layout"]["parts"][0].items() if k in ("fs", "mount", "size", "start")},
                         {"fs": "", "mount": "", "size": MIB, "start": MIB})

    def test_passphrase_shape(self):
        for text, want in (("x" * 8, 0), ("x" * 512, 0), (SECRET, 0), ("x" * 7, 1), ("x" * 513, 1), ("long enough\n", 1), ("pässword1", 1)):
            (self.t / "k").write_text(text)
            r = bash(f"check_passphrase {self.t}/k")
            self.assertEqual(r.returncode, want, text)
            self.assertNotIn(text.strip(), r.stdout + r.stderr)


class DryRun(Base):
    """check_dry_run on a log in the shape that the installer's source gives."""

    LOADERS = {("uefi", "grub"): "grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=tyron --force-extra-removable --recheck",
               ("bios", "grub"): "grub-install --target=i386-pc --recheck /dev/sda",
               ("uefi", "systemd-boot"): "bootctl install --esp-path=/boot/efi",
               ("uefi", "limine"): "limine-install --force", ("bios", "limine"): "limine-install --force"}

    def log(self, five, mode="LUKS"):
        rows = [r.split() for r in self.out(f"layout_parts {five[0]} {five[1]} {mode} {SIZE}").splitlines()]
        n = [r[3] for r in rows].index("/") + 1
        table = "".join(f"\n    start={int(r[0]) // 512}, size={int(r[1]) // 512}, type={r[4].upper()}" for r in rows)
        lines = ["Soplos Linux Installer 3.0.1-6 — dry run: nothing is changed", "$ wipefs -a -f /dev/sda",
                 "$ sfdisk --wipe always --wipe-partitions always /dev/sda\n    label: gpt" + table, "$ udevadm settle"]
        if mode == "LUKS":
            lines += [f"$ cryptsetup luksFormat --type luks2 --batch-mode --key-file=- /dev/sda{n}  <<< (passphrase)",
                      f"$ cryptsetup open --key-file=- /dev/sda{n} soplos-root  <<< (passphrase)",
                      "$ mkfs.btrfs -f -L Soplos /dev/mapper/soplos-root"]
        else:
            lines += [f"$ mkfs.btrfs -f -L Soplos /dev/sda{n}"]
        lines += ["$ mount --rbind /dev /target/dev", "$ chroot /target " + self.LOADERS[five]]
        out = [json.dumps({"kind": "log", "line": x}, ensure_ascii=False, separators=(",", ":")) for x in lines]
        return "\n".join(out + ['{"kind":"done","success":true,"message":"","dryRun":true}']) + "\n"

    def check(self, text, five=("uefi", "grub"), mode="LUKS"):
        (self.t / "log").write_text(text)
        return bash(f"W={self.t} KEY={self.t}/key DISK=/dev/sda CODENAME=tyron FIRMWARE={five[0]} LOADER={five[1]} MODE={mode}\n"
                    f"LAYOUT=$(layout_parts {five[0]} {five[1]} {mode} {SIZE})\ncheck_dry_run {self.t}/log 512\necho fine\n")

    def refused(self, want, text, **kw):
        r = self.check(text, **kw)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(want, r.stdout)
        self.assertNotIn(SECRET, r.stdout + r.stderr)
        self.assertNotIn(PASSWORD, r.stdout + r.stderr)

    def test_good(self):
        for five in FIVE:
            for mode in ("PLAIN", "LUKS"):
                r = self.check(self.log(five, mode), five, mode)
                self.assertEqual((r.returncode, r.stdout), (0, "fine\n"), f"{five} {mode} {r.stderr}")

    def test_anything_else(self):
        good = self.log(("uefi", "grub"))
        self.refused("isn't version 3.0.1-6", good.replace("3.0.1-6", "3.0.1-7"))
        self.refused("isn't version 3.0.1-6", good.replace("3.0.1-6", "3.0.1-61"))
        self.refused("dry run failed", good.replace('"success":true', '"success":false'))
        self.refused("dry run failed", good.replace('"dryRun":true', '"dryRun":false'))
        self.refused("dry run failed", "")
        self.refused("doesn't have: ", good.replace("start=2048,", "start=4096,"))
        self.refused("doesn't have: ", good.replace("/dev/sda", "/dev/sdb"))
        self.refused("doesn't have: ", good.replace("grub-install", "limine-install"))
        extra = '{"kind":"log","line":"$ mkfs.ext4 -F -L Boot /dev/%s"}\n'
        for dev in ("sdb1", "sdaa1", "sda6", "sda12", "mapper/other"):
            self.refused(f"names /dev/{dev}, which isn't on /dev/sda", extra % dev + good)
        self.refused("doesn't encrypt exactly 0", good.replace("mkfs.btrfs -f -L Soplos /dev/mapper/soplos-root", "mkfs.btrfs -f -L Soplos /dev/sda3"),
                     mode="PLAIN")

    def test_a_secret_in_the_log(self):
        for s in (PASSWORD, SECRET, json.dumps(SECRET)):
            self.refused("shows a secret", s + "\n" + self.log(("uefi", "grub")))


class Secrets(unittest.TestCase):
    def test_the_plan_is_a_pipe_and_in_no_file(self):
        self.assertEqual(len(re.findall(r"\bplan_json\b", CODE)), 2)    # its definition, and helper's pipe
        self.assertRegex(vit.function("helper", TEXT), r'(?s)plan_json .*<<<"\$LAYOUT" \|\n\s*session "\$INSTALLER" --helper "\$@" >"\$log"')

    def test_no_secret_on_a_command_line_or_in_the_output(self):
        self.assertNotIn("set -x", CODE)
        # The key file is only read by redirection, or named to grep and to the script's own functions.
        for line in CODE.splitlines():
            if re.search(r"\$KEY\b", line):
                self.assertRegex(line, r'-s \$KEY|die "no \$KEY"|check_passphrase "\$KEY"|<"\$KEY"|-f "\$KEY"|"\$KEY" <<<"\$LAYOUT"')
        self.assertLess(CODE.index('no_secret "$W/install.log" || die'), CODE.index("grep -v '^{\"kind\":\"progress\"' \"$W/install.log\""))


class Console(Base):
    def test_words_are_added_once(self):
        u = "0a9b8c7d-6e5f-4a3b-8c2d-1e0f9a8b7c6d"
        f = self.t / "x.conf"
        f.write_text(f"title Soplos\noptions root=UUID={u} ro quiet splash  \ncmdline: root=UUID=1234 ro\n")
        want = f"title Soplos\noptions root=UUID={u} ro quiet splash console=tty0 console=ttyS0,115200n8\ncmdline: root=UUID=1234 ro\n"
        for _ in range(2):
            self.out(f"console_words {u} {f}")
            self.assertEqual(f.read_text(), want)
        self.assertFalse((self.t / "x.conf.bko").exists())


T0, U0, X0 = vit.T0, vit.U0, vit.X0


class Disk(unittest.TestCase):
    """find_disk and refuse_disk, with test_vitruvian_bootstrap's fake tools."""

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        (self.t / "bin").mkdir()
        for n in vit.REAL:
            os.symlink(shutil.which(n), self.t / "bin" / n)
        for n in ("lsblk", "findmnt", "losetup"):
            vit.exe(self.t / "bin" / n, vit.FAKE.replace("/usr/bin/env python3", shutil.which("python3")))
        self.state = {
            "disks": {T0: {"type": "disk", "serial": "TARGET", "tran": "nvme"}, T0 + "p1": {"type": "part", "on": [T0]},
                      U0: {"type": "disk", "serial": "DRIVE", "tran": "usb"}, U0 + "1": {"type": "part", "on": [U0]},
                      X0: {"type": "disk", "serial": "OTHER", "tran": "sata"}},
            "mounts": {"/": "overlay", "/drive": U0 + "1"}}
        self.disks, self.mounts = self.state["disks"], self.state["mounts"]
        self.mountinfo = "30 1 0:28 / / rw - overlay overlay rw\n"

    def choose(self, serial="TARGET", body="find_disk\nrefuse_disk\n", disk=""):
        (self.t / "state.json").write_text(json.dumps(self.state))
        (self.t / "mountinfo").write_text(self.mountinfo)
        script = ('set -euo pipefail\ndie() { echo "die: $*"; exit 1; }\n'
                  + "".join(vit.function(n, TEXT) for n in ("find_disk", "on_disk", "refuse_disk"))
                  + 'is_block() { grep -qF "\\"$1\\": {" "$FAKE"; }\n'
                  + f"SERIAL={serial} DISK={disk} ISO=/drive/soplos.iso KEYS=/drive/keys MOUNTINFO={self.t}/mountinfo\n{body}echo \"fine $DISK\"\n")
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                              env={"PATH": str(self.t / "bin"), "FAKE": str(self.t / "state.json"), "LC_ALL": "C"})

    def ok(self, want=T0, **kw):
        r = self.choose(**kw)
        self.assertEqual((r.returncode, r.stdout), (0, f"fine {want}\n"), r.stderr)

    def refused(self, want, **kw):
        r = self.choose(**kw)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("die: ", r.stdout)
        self.assertIn(want, r.stdout)

    def test_by_serial(self):
        self.ok()
        self.ok(want=X0, serial="OTHER")
        self.refused("not exactly one disk has serial NONE (found: none)", serial="NONE")
        self.refused("not exactly one disk has serial TARGE ", serial="TARGE")
        self.disks[X0]["serial"] = "TARGET"
        self.refused(f"(found: {T0} {X0})")

    def test_a_name_that_moved(self):
        self.refused("is no longer the disk with serial TARGET", body="refuse_disk\n", disk=X0)

    def test_usb(self):
        self.refused("is a USB disk", serial="DRIVE")

    def test_the_disk_it_runs_from_and_reads_from(self):
        self.mounts["/drive"] = T0 + "p1[/sub]"
        self.refused(f"/drive/soplos.iso is on {T0}")
        self.mounts.update({"/drive": U0 + "1", "/drive/keys": T0 + "p1"})
        self.refused(f"/drive/keys is on {T0}")
        del self.mounts["/drive/keys"]
        self.mounts["/"] = T0 + "p1"
        self.refused(f"/ is on {T0}")
        self.mounts.update({"/": "overlay", "/cdrom": T0 + "p1"})
        self.mountinfo += "31 30 259:1 / /cdrom ro - iso9660 x ro\n"
        self.refused(f"/cdrom is on {T0}")
        self.disks["/dev/loop7"] = {"type": "loop"}
        self.state["loops"] = {"/dev/loop7": "/inner/x.img"}
        self.mounts.update({"/cdrom": U0 + "1", "/drive": "/dev/loop7", "/inner": T0 + "p1"})
        self.refused(f"/drive/soplos.iso is on {T0}")

    def test_mounted_swap_or_held(self):
        for m in ("/mnt", "[SWAP]"):
            self.disks[T0 + "p1"]["mount"] = m
            self.refused(f"something on {T0} is mounted, or in use as swap")
        del self.disks[T0 + "p1"]["mount"]
        for kind in ("crypt", "lvm", "raid1"):
            self.disks["/dev/mapper/held"] = {"type": kind, "on": [T0 + "p1"]}
            self.refused("/dev/mapper/held still sits on")

    def test_tools_that_fail(self):
        for word in ("NAME,TYPE,SERIAL", "TYPE,SERIAL " + T0, "TRAN", "MOUNTPOINTS", "-lnpo NAME,TYPE", "-snlpo NAME,TYPE", "findmnt"):
            self.state["fail"] = [word]
            r = self.choose()
            self.assertEqual(r.returncode, 1, word)
            self.assertNotIn("fine", r.stdout, word)


class Order(unittest.TestCase):
    def test_steps(self):
        marks = ['[[ $EUID -eq 0 ]]', "\nfind_disk\nrefuse_disk\n", '[[ $sum == "$ISO_SHA256" ]] || die', "ID=soplos", '>"$L/etc/soplos-edition"',
                 'helper "$W/dry-run.log" --dry-run', 'check_dry_run "$W/dry-run.log"', '\nrefuse_disk\nstep "erasing', 'helper "$W/install.log" ||',
                 'finished "$W/install.log" false || die', "/etc/ssh/ssh_host_ed25519_key\"", '\nconsole_words "$ROOT_UUID"', "a secret is in",
                 'step "unmounting"', "teardown || die", "echo BKO-SOPLOS-INSTALL-OK"]
        at = [CODE.index(m) for m in marks]
        self.assertEqual(at, sorted(at), list(zip(marks, at)))

    def test_the_script_writes_no_disk_itself(self):
        # The helper does it; so nothing here may, before or after.
        for tool in (r"^\s*wipefs\b", r"^\s*sfdisk\b", r"^\s*mkfs", r"luksFormat (?!--type)", r"\bof=", r"blkdiscard"):
            self.assertNotRegex(CODE.replace("' luksFormat '", ""), re.compile(tool, re.M))

    def test_its_mounts_are_in_a_namespace_of_its_own(self):
        # Before the first mount, or the rescue's polkitd gets a copy of it.
        ns = CODE.index('exec unshare --mount --propagation private bash "$0" "$@"')
        self.assertLess(ns, CODE.index("\nfind_disk\nrefuse_disk\n"))
        self.assertLess(ns, CODE.index("\nmount -t tmpfs"))
        # And the end asks the kernel, which knows every namespace.
        self.assertLess(CODE.index("teardown || die"), CODE.index('blockdev --rereadpt "$DISK"'))
        self.assertLess(CODE.index('die "something still holds $DISK"'), CODE.index("echo BKO-SOPLOS-INSTALL-OK"))

    def test_no_pid_namespace(self):
        # systemd takes one for a container: bootctl then takes the ext4 /boot
        # for the loader's partition, and makes no boot entry.
        self.assertNotIn("--pid", CODE)
        # So "udevadm settle" is told to wait in the chroot, in the live root only.
        self.assertIn('SYSTEMD_IGNORE_CHROOT=1 exec /usr/bin/udevadm.bko "$@"', CODE)
        self.assertEqual(CODE.count("SYSTEMD_IGNORE_CHROOT"), 1)
        self.assertNotIn('"$T/usr/bin/udevadm', CODE)
        # And what the installer leaves running is stopped, also when this script is.
        self.assertRegex(CODE, r"(?m)^trap 'set \+e; \(stop_left\); teardown' EXIT$")
        for f in ("session", "in_target"):
            self.assertRegex(CODE, rf"(?m)^{f}\(\) {{ contained chroot ")

    def test_what_is_left_running_is_stopped_by_its_namespace(self):
        # A fake readlink: sleep's PID is in the namespace, no other is.
        with tempfile.TemporaryDirectory() as t:
            Path(t, "ns").write_text("mnt:[7]\n")
            r = bash(f"""W={t}
die() {{ echo "died: $*"; exit 1; }}
in_ns() {{ [[ $1 == 'mnt:[7]' ]] || echo wrong; ! kill -0 "$P" 2>/dev/null || echo "$P"; }}
readlink() {{ echo 'mnt:[1]'; }}
exec 3>&1
""" + vit.function("stop_left", TEXT) + """
sleep 60 & P=$!; disown
stop_left
! kill -0 "$P" 2>/dev/null && echo gone
[[ ! -e $W/ns ]] && echo forgotten
stop_left && echo nothing
readlink() { echo 'mnt:[7]'; }; echo 'mnt:[7]' >"$W/ns"; stop_left
""")
        said = r.stdout.splitlines()
        self.assertIn("left running, now stopped (TERM):", said[0])
        self.assertIn("sleep 60", said[0])
        self.assertEqual(said[1:4], ["gone", "forgotten", "nothing"], r)
        self.assertIn("died: that wasn't a mount namespace of its own", said[4])

    def test_apt_says_yes(self):
        for line in re.findall(r"apt-get .*install", CODE):
            self.assertIn("apt-get -y", line)


class Run(unittest.TestCase):
    """The live root's /run: the helper binds it, without the mounts below it,
    on the new root's, where lsblk needs udev's database."""

    def test_udev_is_in_the_mount_that_the_helper_binds(self):
        self.assertIn('mount --bind /run "$L/run"; mount --make-private "$L/run"\n', CODE)
        self.assertNotRegex(CODE, r'(?m)^[^#\n]*\bmount\b.*"\$L/run/')     # nothing apart below it
        self.assertNotRegex(CODE, r'(?m)^\s*mkdir .*"\$L/run/')              # and nothing made in this system's /run
        self.assertLess(CODE.index("mount --bind /run /tmp/run"), CODE.index('helper "$W/dry-run.log"'))


class Rehearsal(unittest.TestCase):
    def run_it(self, script, *args, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith("SOPLOS_") and k not in ("TEST_IMG", "WORK_DIR")}
        r = subprocess.run([BASH, str(script), *args], capture_output=True, text=True, timeout=30, env=dict(e, **env))
        self.assertEqual(r.returncode, 1, r.stdout)
        return r.stderr

    def test_syntax(self):
        for f in (SCRIPT, QEMU, MAKE):
            self.assertEqual(subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True).stderr, "")
            self.assertTrue(os.access(f, os.X_OK), f)

    def test_rehearsal_arguments(self):
        facts = {k: v for k, v in IMAGE.items() if k != "SOPLOS_ISO_NAME"}
        good = ("/no/img", "/no/iso", "/no/work", "grub", "uefi", "LUKS")
        self.assertIn("usage:", self.run_it(QEMU, *good[:5], **facts))
        self.assertIn("usage:", self.run_it(QEMU, *good[:4], "csm", "LUKS", **facts))
        self.assertIn("systemd-boot needs uefi", self.run_it(QEMU, *good[:3], "systemd-boot", "bios", "LUKS", **facts))
        self.assertIn("there is no default", self.run_it(QEMU, *good))
        self.assertIn("no /no/img", self.run_it(QEMU, *good, **facts))

    def test_make_arguments(self):
        six = [("grub", "uefi", "PLAIN"), ("grub", "uefi", "LUKS"), ("grub", "bios", "PLAIN"), ("systemd-boot", "uefi", "LUKS"),
               ("limine", "uefi", "LUKS"), ("limine", "bios", "PLAIN")]
        for guest in six:
            self.assertIn("it has no default", self.run_it(MAKE, *guest))
        self.assertIn("none of the six", self.run_it(MAKE, "systemd-boot", "bios", "LUKS"))
        self.assertIn("usage:", self.run_it(MAKE, "grub", "uefi"))
        env = dict(IMAGE, TEST_IMG=str(SCRIPT), SOPLOS_ISO=str(QEMU), WORK_DIR="/no/work")
        for name in env:
            self.assertIn(f"{name} isn't set", self.run_it(MAKE, *six[0], **{k: v for k, v in env.items() if k != name}))
        self.assertIn("not soplos.iso", self.run_it(MAKE, *six[0], **env))

    def test_refusals_expect_the_script_s_words(self):
        words = re.findall(r'^refused "[^"]*" "([^"]+)"', QTEXT, re.M)
        self.assertEqual(len(words), 5)
        for w in words:
            self.assertIn(w, CODE)
        self.assertLess(QTEXT.index("none of them changed the disk"), QTEXT.index('bootstrap "$W/bootstrap.log"'))

    def test_refused_wants_exit_1_and_the_words(self):
        # With each refusal's own words: "isn't" once broke the quoting.
        for w in re.findall(r'^refused "[^"]*" "([^"]+)"', QTEXT, re.M):
            for rc, said, want in ((1, w, "ok"), (0, w, "FAIL"), (255, w, "FAIL"), (1, "other words", "FAIL")):
                with tempfile.TemporaryDirectory(prefix="a b") as t:
                    script = ('set -euo pipefail\nfails=()\n' + re.search(r"^check\(\) .*\n", QTEXT, re.M).group(0)
                              + 'bootstrap() { echo "soplos-bootstrap: $SAID" >"$1"; return "$RC"; }\n'
                              + vit.function("refused", QTEXT) + 'refused "a case" "$WORDS" SERIAL\n')
                    r = subprocess.run([BASH, "-c", script], capture_output=True, text=True,
                                       env=dict(os.environ, W=t, SAID=said, RC=str(rc), WORDS=w))
                self.assertEqual((r.returncode, r.stdout.split(), r.stderr), (0, [want, "refused:", "a", "case"], ""), (w, rc, said))

    def test_only_the_two_virtualbox_units_may_fail(self):
        line = re.search(r"^ *(bad=\$\(grep .*)$", QTEXT, re.M).group(1)
        two = "vboxadd-service.service loaded failed failed x\nvboxadd.service         loaded failed failed x\n"
        for text, want in (("", ""), (two, ""), (two + "ssh.service loaded failed failed x\n", "ssh.service loaded failed failed x "),
                           ("vboxadd-other.service loaded failed\n", "vboxadd-other.service loaded failed "),
                           ("vboxaddXservice loaded\n", "vboxaddXservice loaded ")):
            with tempfile.TemporaryDirectory() as t:
                Path(t, "first-failed.txt").write_text(text)
                r = subprocess.run([BASH, "-c", 'set -euo pipefail\n' + line + '\nprintf %s "$bad"', "_", "first"],
                                   capture_output=True, text=True, env=dict(os.environ, W=t))
            self.assertEqual((r.returncode, r.stdout), (0, want), text)

    def test_a_guest_s_check_boot_lets_only_those_two_fail(self):
        pattern = re.search(r'! echo "\$f" \| grep -vE "(\^\(vboxadd[^"]*)" && grep -qx ID=soplos', MAKE.read_text()).group(1)
        two = "vboxadd-service.service loaded failed failed x\nvboxadd.service loaded failed failed x\n"
        for text, want in (("\n", 1), (two, 1), (two + "ssh.service loaded failed failed x\n", 0),
                           ("vboxadd-other.service loaded failed\n", 0), ("vboxaddXservice loaded\n", 0)):
            r = subprocess.run(["grep", "-vE", pattern.replace("\\$", "$")], input=text, capture_output=True, text=True)
            self.assertEqual(r.returncode, want, text)

    def test_serial_console_words(self):
        # GRUB's own default words come after them; the other loaders end with them.
        pattern = re.search(r"grep -qE \"(console=tty0 [^\"]*)\" /proc/cmdline", QTEXT).group(1)
        for line, want in (("root=UUID=1 ro console=tty0 console=ttyS0,115200n8 quiet splash", 0),
                           ("root=UUID=1 ro quiet splash console=tty0 console=ttyS0,115200n8", 0),
                           ("root=UUID=1 ro quiet splash", 1), ("console=tty0 console=ttyS0,115200n81", 1)):
            r = subprocess.run(["grep", "-qE", pattern], input=line + "\n", text=True)
            self.assertEqual(r.returncode, want, line)

    def test_a_pass_deletes_the_bulk_and_a_guest_keeps_its_disk(self):
        end = QTEXT[QTEXT.index('echo "FAILED: ${fails[*]}"; exit 1; fi\nif [[ -n ${SOPLOS_GUEST:-} ]]'):]
        for guest, want in (("", "PASS"), ("1", "INSTALLED")):
            with tempfile.TemporaryDirectory() as t:
                bulk = [Path(t) / n for n in ("stick.img", "stick.qcow2", "drive.raw", "internal.qcow2")]
                for f in [*bulk, Path(t) / "bootstrap.log"]:
                    f.write_text("x")
                r = subprocess.run([BASH, "-euc", "if false; then " + end], capture_output=True, text=True,
                                   env=dict(os.environ, W=t, INTERNAL=str(bulk[3]), SOPLOS_GUEST=guest))
                self.assertEqual((r.returncode, r.stdout), (0, want + "\n"), r.stderr)
                self.assertEqual([f.exists() for f in bulk], [bool(guest)] * 4)
                self.assertTrue((Path(t) / "bootstrap.log").exists())

    def test_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{7:-(\d+)\}", QTEXT, re.M).group(1)
        for other in QEMU.parent.glob("*-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)

    def test_the_lists_know_them(self):
        self.assertIn("/mnt/bko-ram/soplos-wt\trecord\t-\treport\t", (TESTVM / "janitor-rules.tsv").read_text())
        self.assertIn("testvm/make-soplos.sh", json.loads((TESTVM / "test2" / "classes.json").read_text())["policy"]["unmapped_ignore"])
        rows = json.loads((QEMU.parent / "backshot1" / "bs1-all" / "rows.json").read_text())["rows"]
        row, = [r for r in rows if r["id"] == "bs-soplos"]
        self.assertIn("never rehearsed", row["waiting"])


if __name__ == "__main__":
    unittest.main()
