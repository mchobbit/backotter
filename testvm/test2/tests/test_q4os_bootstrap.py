"""q4os-bootstrap.sh (testvm/realworld: Q4OS 6.11 "Andromeda" x64 Plasma, Debian
trixie 13.8, on the Thinkpad, the Lenovo A100, from the rescue stick, laid
out as Q4OS's Calamares 3.3.14 does "Erase disk" with "Encrypt system" and
the default swap choice) and its QEMU rehearsal: the arguments, and the
installer's rules as the script's own functions run them from its text:
the swap's size (swapSuggestion for "suspend"), the partition table (the
ESP, the root, the swap ending 67 sectors before the disk's end),
/etc/fstab and /etc/crypttab to the byte as the fstab module's Python
formats them, GRUB's command line and the grubcfg module's rewrite of the
image's /etc/default/grub (GRUB_ENABLE_CRYPTODISK=y), localecfg's
locale.gen rewrite, the keyboard module's files, the users module's
/etc/hosts, settings.conf's exec sequence, the passphrase file's shape.
The rehearsal: what it stages (`backshot1 stage`'s scripts), its three
boots, family A (attended) as bs1-luks writes it for this install (run on
a fake root, with bash 4 or later).  No root, no disk: the script stops at
its root check.  Runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("q4os-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "q4os-bootstrap.sh"
QEMU = TESTVM / "realworld" / "q4os-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
SUUID = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d"
SMAP = "luks-" + SUUID

FSTAB_HEADER = """# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a device; this may
# be used with UUID= as a more robust way to name devices that works even if
# disks are added and removed. See fstab(5).
#
# <file system>             <mount point>  <type>  <options>  <dump>  <pass>"""

CRYPTTAB_HEADER = """# /etc/crypttab: mappings for encrypted partitions.
#
# Each mapped device will be created in /dev/mapper, so your /etc/fstab
# should use the /dev/mapper/<name> paths for encrypted devices.
#
# See crypttab(5) for the supported syntax.
#
# NOTE: You need not list your root (/) partition here, but it must be set up
#       beforehand by the initramfs (/etc/mkinitcpio.conf). The same applies
#       to encrypted swap, which should be set up with mkinitcpio-openswap
#       for resume support.
#
# <name>               <device>                         <password> <options>"""

CRYPTTAB_OPTIONS = "luks,discard,keyscript=/bin/cat"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in q4os-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M)
    assert m, f"no {name}=\"...\" in q4os-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "ESP_NAME", "GPT_TAIL", "REQUIRED_GIB", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "swap_bytes", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "grub_cmdline", "grub_default_params",
             "grub_default_rewrite", "locale_gen_rewrite", "locale_conf_text", "vconsole_rewrite",
             "x11_keyboard_text", "default_keyboard_text", "hosts_text", "exec_sequence"]


# The image's /etc/default/keyboard (vconsole.conf links to it).
DEFAULT_KEYBOARD_IMAGE = ('# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\nXKBMODEL="pc105"\n'
                          'XKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n')


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def swap_py(memtotal_kib):
    """Calamares 3.3.14's swapSuggestion for SwapChoice::FullSwap (suspend):
    getTotalMemoryB is sysinfo's totalram (MemTotal) and the factor 1.1;
    the size is qRound64 of the suggestion times that factor, no cap."""
    gib = 1024 ** 3
    r = memtotal_kib * 1024
    if r <= 4 * gib:
        base = 2 * r
    elif r <= 8 * gib:
        base = 8 * gib
    else:
        base = r
    return int(base * 1.1 + 0.5)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


def modern_bash():
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            return b
    return None


BASH4 = modern_bash()


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def tmpfile(self, text):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(text)
        self.addCleanup(os.unlink, f.name)
        return f.name


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def accepted(self, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def refused(self, want, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_lines(self):
        iso = "/mnt/bs1-backup/backshot1/q4os/q4os-6.11-x64.r1.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "thinkpad")
        self.accepted("BKOQ4OTEST", iso, "/mnt/bs1-backup/backshot1/keys", "q4otest")

    def test_bad_command_lines(self):
        iso, keys = "/x/q.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "q.iso", keys, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "thinkpad")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "e29032193ac73f97184e520935ce6af24dbb2cd3bbf813fe25d4c33b89775463")
        self.assertEqual(pinned("ISO_NAME"), "q4os-6.11-x64.r1.iso")
        self.assertEqual(quoted("DISK_INFO"), "Q4OS 6 Andromeda based on Debian GNU/Linux trixie - Live")
        self.assertEqual(pinned("Q4OS_VERSION"), "6.11-deb13u1")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("ESP_NAME"), pinned("GPT_TAIL")),
                         ("2", "300", "EFI", "67"))
        self.assertEqual((pinned("REQUIRED_GIB"), pinned("KEYFILE_BYTES")), ("9", "2048"))
        self.assertEqual(pinned("EFI_ID"), "Q4OS_Andromeda")

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED").split(),
                         ["cdrom", "floppy", "sudo", "audio", "dip", "video", "plugdev", "netdev", "lpadmin",
                          "scanner", "bluetooth"])
        self.assertEqual(quoted("TRY_REMOVE").split(), ["live-boot", "live-config", "live-config-systemd", "live-tools"])
        self.assertEqual(pinned("PROFILE"), "/usr/share/apps/q4os_system/q4os_swprofiler/q4os-live.qdprrc")

    def test_kpmcore_and_module_commands(self):
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$1" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$1" "luks-$u" <"$KEY"', TEXT)
        self.assertIn('live mkfs.fat -F32 -I "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$MAP"', TEXT)
        self.assertIn('live mkswap "/dev/mapper/$SMAP"', TEXT)
        self.assertIn('live swaplabel --label swap "/dev/mapper/$SMAP"', TEXT)
        self.assertIn('in_root cryptsetup luksAddKey --key-file=- "$p" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        self.assertIn("grub-mkconfig -o /boot/grub/grub.cfg", TEXT)
        self.assertIn("in_root update-initramfs -k all -c -t", TEXT)
        self.assertIn("printf 'UMASK=0077\\n' >\"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf\"", TEXT)
        self.assertIn("useradd -m -U -s /bin/bash -c", TEXT)
        self.assertIn("printf '%%sudo ALL=(ALL) ALL\\n'", TEXT)
        self.assertIn("chpasswd -c SHA512", TEXT)
        self.assertIn("'--filter=-x trusted.overlay.*'", TEXT)

    def test_exec_order(self):
        # The installer's exec sequence, as the script replays it.
        order = ["luks_volume \"$ROOTP\"", '\nswapon "/dev/mapper/$SMAP"\n', "mount -t ext4 -o defaults", "live rsync -aHAXSr",
                 "luksAddKey", "run_job dpkg-unsafe-io ", "run_job sources-media ", "systemd-machine-id-setup",
                 "fstab_text \"$ESP_UUID\"", "x11_keyboard_text us >", "locale_gen_rewrite \"$T", "useradd -m",
                 "printf '[Autologin]", "/run/systemd/resolve/resolv.conf ]]", "in_root hwclock",
                 "run_job q4oshook2", "run_job bootloader-config", "grub_default_rewrite \"$T", "in_root grub-install",
                 "cp --preserve=mode,timestamps \"$efi_dir", "in_root grub-mkconfig", "run_job q4oshook3",
                 "for p in $TRY_REMOVE", "initramfscfg/encrypt_hook\" \"$T", "in_root update-initramfs",
                 "run_job q4oshook5", "run_job dpkg-unsafe-io-undo", "run_job sources-media-unmount",
                 "in_root apt-get -y -q install", "echo BKO-Q4OS-INSTALL-OK"]
        code = TEXT.index("# --- partition: erase")
        where = [TEXT.index(o, code) for o in order]
        self.assertEqual(where, sorted(where), [o for o, w in zip(order, where)])
        # The modules the script replays are settings.conf's, in order.
        seq = quoted("EXEC_SEQUENCE").split()
        self.assertEqual(seq[:4], ["partition", "mount", "unpackfs", "luksbootkeyfile"])
        self.assertEqual(seq[-1], "umount")
        self.assertLess(seq.index("grubcfg"), seq.index("bootloader"))
        self.assertLess(seq.index("initramfscfg"), seq.index("initramfs"))
        for m in ("q4oshook2", "q4oshook3", "q4oshook5", "bootloader-config", "sources-media", "dpkg-unsafe-io"):
            self.assertIn(m, seq)

    def test_process_jobs_as_calamares_runs_them(self):
        run_job = function("run_job")
        self.assertIn('/bin/sh -c "cd /usr/lib/calamares/modules/$1 && $2" </dev/null', run_job)
        self.assertIn('chroot "$L"', run_job)
        self.assertIn("chroot_check", run_job)
        # The hooks find the target by its proc mount, so the target is at
        # the installer's mkdtemp name in the live root, without "proc".
        self.assertIn("TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)", TEXT)
        self.assertIn("[[ $TL != *proc* ]]", TEXT)
        self.assertIn("mount | grep proc | grep calamares", function("chroot_check"))
        self.assertIn("printf '; selected: %s\\n' \"$PROFILE\" >\"$L/tmp/.pckgchooser.tmp\"", TEXT)
        self.assertIn('mount --bind "$W/iso" "$L/run/live/medium"', TEXT)

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("unlock-key", "rd.luks.key", "cryptomount -k", "bs1-"):
            self.assertNotIn(word, code)

    def test_resume_is_the_swap_volume(self):
        # cryptsetup-initramfs's RESUME=auto takes the largest active swap:
        # checked before the target is mounted and before update-initramfs.
        self.assertEqual(TEXT.count("grep '^/dev/' /proc/swaps | sort -rnk3 | head -n 1"), 2)
        on = '\nswapon "/dev/mapper/$SMAP"\n'
        self.assertLess(TEXT.index(on), TEXT.index("grep '^/dev/' /proc/swaps"))
        # Rehearsal run 2: the swapon runs from the stick's root, not in the
        # live root (/proc/swaps would name it $L/dev/dm-N, which
        # get_resume_devno's ^/dev/ skips); the second check is the target's
        # view, update-initramfs's.
        self.assertNotIn("live swapon", TEXT)
        self.assertEqual(TEXT.count(on), 1)
        self.assertIn('big=$(in_root sh -c "grep \'^/dev/\' /proc/swaps | sort -rnk3 | head -n 1 | cut -d \' \' -f 1")\n',
                      TEXT)
        self.assertEqual(TEXT.count('same_dev "$big" "/dev/mapper/$SMAP" ||'), 2)
        self.assertLess(TEXT.rindex("grep '^/dev/' /proc/swaps"), TEXT.index("in_root update-initramfs"))
        # The stick's own swaps (its zram) go off after the swap volume's
        # swapon and before the first check, once, keeping the swap volume.
        off = 'host_swaps_off "$PROC_SWAPS" "/dev/mapper/$SMAP"\n'
        self.assertEqual(TEXT.count(off), 1)
        self.assertLess(TEXT.index(on), TEXT.index(off))
        self.assertLess(TEXT.index(off), TEXT.index("grep '^/dev/' /proc/swaps"))


class Swap(Base):
    def test_swap_bytes(self):
        for kib in (1, 2097152, 4194304, 4194305, 7990000, 8388608, 8388609, 16000000, 16777216, 33554432, 65000000):
            self.assertEqual(self.out(f"swap_bytes {kib}"), f"{swap_py(kib)}\n", kib)

    def test_rehearsal_and_a100(self):
        # QEMU's 8 GiB (MemTotal a little under), and the A100's 8 GiB.
        self.assertEqual(self.out("swap_bytes 8135464"), f"{int(8 * 1024 ** 3 * 1.1 + 0.5)}\n")


class StickSwaps(unittest.TestCase):
    """The stick's own swaps (its zram) off from the swap volume's swapon to
    the end, the swap volume kept on: a unit's swap goes off and on through
    systemctl, a bare one by swapoff and swapon with its priority."""

    HEAD = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n"
    KEEP = "/dev/mapper/" + SMAP
    # A fake stat -Lc '%F %t:%T': the swap volume is dm-1 (fd:1), under
    # either name /proc/swaps may give it.
    STAT = ("stat() { local f; for f; do :; done; case $f in "
            f"/dev/dm-1|/run/bko-q4os/live/dev/dm-1|/dev/mapper/{SMAP}) echo 'block special file fd:1' ;; "
            "/dev/dm-2) echo 'block special file fd:2' ;; /dev/zram0) echo 'block special file fc:0' ;; "
            "/dev/sdb2) echo 'block special file 8:12' ;; /swapfile) echo 'regular file 0:0' ;; "
            "/odd) echo 'regular file fd:1' ;; *) return 1 ;; esac; }\n")

    def swaps(self, *entries):
        return self.HEAD + "".join(f"{d:<40}\tpartition\t4018552\t\t{u}\t\t{p}\n" for d, u, p in entries)

    def run_sh(self, before, after, body, units=(), fail="", path=None):
        """before: /proc/swaps when the swaps go off; after: when they come
        back; units: the active swap units; fail: a systemctl verb or
        swapoff that fails.  Returns rc, stdout, stderr, the commands run."""
        t = Path(tempfile.mkdtemp(prefix="q4-swaps-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "before").write_text(before)
        (t / "after").write_text(after)
        log = t / "log"
        log.write_text("")
        stubs = (f"LOG={log}\n"
                 + self.STAT +
                 "swapoff() { echo \"swapoff $*\" >>\"$LOG\"; " + ("return 1; " if fail == "swapoff" else "") + "}\n"
                 "swapon() { echo \"swapon $*\" >>\"$LOG\"; }\n")
        if path is None:
            stubs += ("systemd-escape() { [ \"$1 $2\" = '-p --suffix=swap' ] || return 1; local p=${3#/}; "
                      "printf '%s.swap\\n' \"${p//\\//-}\"; }\n"
                      "systemctl() { case $1 in show) [ \"$2 $3\" = '--property=ActiveState --value' ] || return 1; "
                      f"case ' {' '.join(units)} ' in *\" $4 \"*) echo active ;; *) echo inactive ;; esac ;; "
                      f"{fail or 'no-such-verb'}) echo \"systemctl $*\" >>\"$LOG\"; return 1 ;; "
                      "*) echo \"systemctl $*\" >>\"$LOG\" ;; esac; }\n")
        script = ("set -euo pipefail\nHOST_SWAPS=()\n" + function("die") + function("same_dev") + function("swap_unit") +
                  function("host_swaps_off") + function("host_swaps_back") + stubs +
                  f"PROC_SWAPS={t}/after\n" + body.replace("BEFORE", f"{t}/before {self.KEEP}"))
        env = None
        if path is not None:
            # No systemd at all: only the tools the functions need.
            (t / "bin").mkdir()
            for tool in ("tail", "awk"):
                os.symlink(shutil.which(tool), t / "bin" / tool)
            env = {"PATH": str(t / "bin")}
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30, env=env)
        return r.returncode, r.stdout, r.stderr, log.read_text().splitlines()

    def test_zram_off_and_on_through_systemctl_the_swap_volume_kept(self):
        # Rehearsal run 1: the stick's zram0 larger than the swap volume.
        before = self.swaps(("/dev/zram0", 2048, 100), ("/dev/dm-1", 0, -2))
        after = self.swaps(("/dev/zram0", 0, 100), ("/dev/dm-1", 0, -2))
        rc, out, err, cmds = self.run_sh(before, after, 'host_swaps_off BEFORE\nprintf "<%s>\\n" "${HOST_SWAPS[@]}"\n'
                                         'host_swaps_back\necho "left: ${#HOST_SWAPS[@]}"\n', units=["dev-zram0.swap"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(err, "")
        self.assertEqual(cmds, ["systemctl stop dev-zram0.swap", "systemctl start dev-zram0.swap"])
        self.assertEqual(out.splitlines(), [
            "the stick's swap /dev/zram0 is off until the end (priority 100, 2048 kB were in use, dev-zram0.swap)",
            "</dev/zram0 100 dev-zram0.swap>", "the stick's swap /dev/zram0 is on again", "left: 0"])

    def test_bare_swaps_by_swapoff_and_swapon(self):
        # No unit holds them: swapoff, then swapon with the priority it had
        # (none for the kernel's own negative count).  The swap volume stays.
        before = self.swaps(("/dev/sdb2", 0, 5), ("/dev/dm-1", 0, -3), ("/swapfile", 0, -2))
        after = self.swaps(("/dev/sdb2", 0, 5), ("/dev/dm-1", 0, -3), ("/swapfile", 0, -4))
        rc, out, err, cmds = self.run_sh(before, after, "host_swaps_off BEFORE\nhost_swaps_back\n")
        self.assertEqual(rc, 0, err)
        self.assertEqual(err, "")
        self.assertEqual(cmds, ["swapoff /dev/sdb2", "swapoff /swapfile", "swapon -p 5 /dev/sdb2", "swapon /swapfile"])

    def test_no_systemd(self):
        zram = self.swaps(("/dev/zram0", 0, 100))
        rc, out, err, cmds = self.run_sh(zram, zram, "host_swaps_off BEFORE\nhost_swaps_back\n", path="bare")
        self.assertEqual(rc, 0, err)
        self.assertEqual(cmds, ["swapoff /dev/zram0", "swapon -p 100 /dev/zram0"])

    def test_only_the_swap_volume(self):
        for name in ("/dev/dm-1", self.KEEP, "/run/bko-q4os/live/dev/dm-1"):
            rc, out, err, cmds = self.run_sh(self.swaps((name, 0, -2)), self.swaps((name, 0, -2)),
                                             "host_swaps_off BEFORE\nhost_swaps_back\necho done\n")
            self.assertEqual((rc, out, err, cmds), (0, "done\n", "", []), name)

    def test_rehearsal_run_2_live_prefixed_swap_volume_kept(self):
        # Run 2: the swap volume swapped on in the live root showed in
        # /proc/swaps as /run/bko-q4os/live/dev/dm-1, a systemd swap unit
        # of its own; only the zram goes off.
        before = self.swaps(("/dev/zram0", 0, 100), ("/run/bko-q4os/live/dev/dm-1", 0, -1))
        units = ["dev-zram0.swap", "run-bko\\x2dq4os-live-dev-dm\\x2d1.swap"]
        rc, out, err, cmds = self.run_sh(before, before, "host_swaps_off BEFORE\nhost_swaps_back\n", units=units)
        self.assertEqual(rc, 0, err)
        self.assertEqual(err, "")
        self.assertEqual(cmds, ["systemctl stop dev-zram0.swap", "systemctl start dev-zram0.swap"])
        self.assertNotIn("dm-1", out)

    def test_same_dev(self):
        for a, b, want in (("/dev/dm-1", self.KEEP, 0), ("/run/bko-q4os/live/dev/dm-1", self.KEEP, 0),
                           (self.KEEP, self.KEEP, 0), ("/dev/dm-2", self.KEEP, 1), ("/dev/zram0", self.KEEP, 1),
                           ("/odd", self.KEEP, 1), ("/swapfile", "/odd", 1), ("/gone", self.KEEP, 1),
                           ("", self.KEEP, 1), ("", "", 1)):
            r = subprocess.run([BASH, "-c", self.STAT + function("same_dev") + f"same_dev '{a}' '{b}'"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, want, (a, b, r.stderr))

    def test_back_only_warns(self):
        zram = self.swaps(("/dev/zram0", 0, 100))
        body = "host_swaps_off BEFORE\nhost_swaps_back\necho done\n"
        rc, out, err, _ = self.run_sh(zram, self.HEAD, body, units=["dev-zram0.swap"])
        self.assertEqual((rc, out.splitlines()[-1]), (0, "done"), err)
        self.assertIn("the stick's swap /dev/zram0 isn't on again", err)
        rc, out, err, _ = self.run_sh(zram, self.swaps(("/dev/zram0", 0, 50)), body, units=["dev-zram0.swap"])
        self.assertEqual(rc, 0, err)
        self.assertIn("the stick's swap /dev/zram0 is on again with priority 50, not 100", err)
        rc, out, err, _ = self.run_sh(zram, self.HEAD, body, units=["dev-zram0.swap"], fail="start")
        self.assertEqual(rc, 0, err)
        self.assertIn("couldn't start dev-zram0.swap (/dev/zram0) again", err)

    def test_off_stops_when_a_swap_stays_on(self):
        # A swapoff with no room for what the swap holds stops the run; the
        # ones already off are recorded for the cleanup to bring back.
        before = self.swaps(("/dev/sdb2", 10, 5), ("/dev/zram0", 3000000, 100))
        body = "trap 'host_swaps_back' EXIT\nhost_swaps_off BEFORE\necho past\n"
        rc, out, err, cmds = self.run_sh(before, before, body, units=["dev-zram0.swap"], fail="stop")
        self.assertEqual(rc, 1)
        self.assertNotIn("past", out)
        self.assertIn("couldn't stop the stick's swap /dev/zram0 (dev-zram0.swap, 3000000 kB in use", err)
        self.assertEqual(cmds, ["swapoff /dev/sdb2", "systemctl stop dev-zram0.swap", "swapon -p 5 /dev/sdb2"])
        rc, out, err, _ = self.run_sh(self.swaps(("/dev/sdb2", 10, 5)), self.HEAD, "host_swaps_off BEFORE\necho past\n",
                                      fail="swapoff", path="bare")
        self.assertEqual(rc, 1)
        self.assertIn("couldn't turn the stick's swap /dev/sdb2 off (10 kB in use", err)

    def test_cleanup_and_the_end_bring_them_back(self):
        cleanup = function("cleanup")
        self.assertLess(cleanup.index("host_swaps_back"), cleanup.index('swapoff "$SWAPON"'))
        end = TEXT[TEXT.index("trap - EXIT"):]
        self.assertLess(end.index("host_swaps_back"), end.index('swapoff "$SWAPON"'))
        self.assertIn('HOST_SWAPS=() PROC_SWAPS=/proc/swaps\n', TEXT)
        self.assertLess(TEXT.index("HOST_SWAPS=() PROC_SWAPS"), TEXT.index("trap cleanup EXIT"))

    def test_rehearsal_checks_them_back_on(self):
        self.assertIn("stick_swaps=$(on backotter 'swapon --show=NAME --noheadings --raw | sort'", QTEXT)
        self.assertLess(QTEXT.index("stick_swaps=$("), QTEXT.index("q4os-bootstrap.sh $SERIAL"))
        self.assertIn("check \"the stick's own swaps are on again", QTEXT)
        self.assertIn("check \"no swap of the target is on\"", QTEXT)


class Layout(Base):
    @staticmethod
    def want(lss, total, swap):
        mib = 1048576 // lss
        last = total - 67
        rend = last - swap // lss - 1
        s2 = (2 + 300) * mib
        return ["label: gpt",
                f'start={2 * mib}, size={300 * mib}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
                f"start={s2}, size={rend - s2 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4",
                f"start={rend + 1}, size={last - rend}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"]

    def test_sfdisk_512(self):
        # The rehearsal's 40 GiB disk, and the A100's 512 GB one.
        swap = swap_py(8135464)
        for total in (83886080, 1000215216, 1000215215):
            got = self.out(f"layout_sfdisk 512 {total} {swap}").splitlines()
            self.assertEqual(got, self.want(512, total, swap))
            s3, n3 = (int(x) for x in re.search(r"start=(\d+), size=(\d+)", got[3]).groups())
            self.assertEqual(s3 + n3 - 1, total - 67)
            self.assertGreater(n3 * 512, swap)
            self.assertLessEqual(s3 + n3 - 1, total - 34, "inside GPT's last usable sector")
        self.assertEqual(self.out(f"layout_sfdisk 512 83886080 {swap}").splitlines()[1:3], [
            'start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            f"start=618496, size={83886080 - 67 - swap // 512 - 1 - 618496 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_sfdisk_4096(self):
        swap = swap_py(16000000)
        self.assertEqual(self.out(f"layout_sfdisk 4096 10485760 {swap}").splitlines(), self.want(4096, 10485760, swap))

    def test_too_small_for_the_swap(self):
        # 20 GiB with 16 GiB of RAM: doAutopartition would make no swap.
        rc, out, err = self.sh(f"layout_sfdisk 512 41943040 {swap_py(16777216)}")
        self.assertEqual(rc, 1)
        self.assertIn("would make no swap partition", err)


class Ssd(Base):
    def test_fstab_module_disk(self):
        out = self.out("for p in /dev/nvme0n1p2 /dev/sda2 /dev/sdb12 /dev/mmcblk0p2 /dev/vda1; do fstab_module_disk $p; done")
        self.assertEqual(out.splitlines(), ["nvme0n1", "sda", "sdb", "mmcblk0", "vda"])

    def test_disk_ssd(self):
        with tempfile.TemporaryDirectory() as d:
            for disk, rot in (("nvme0n1", "0"), ("sda", "1")):
                q = Path(d, disk, "queue")
                q.mkdir(parents=True)
                (q / "rotational").write_text(rot + "\n")
            self.assertEqual(self.out(f"disk_ssd {d} nvme0n1; disk_ssd {d} sda; disk_ssd {d} vdz").split(), ["yes", "no", "no"])


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} / ext4 defaults 1"),
                         fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} /crypto_keyfile.bin {CRYPTTAB_OPTIONS}"),
                         crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", CRYPTTAB_OPTIONS) + "\n")

    def fstab(self, ssd):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1),
                 fstab_py(f"/dev/mapper/{SMAP}", "swap", "swap", "defaults", 0)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} {SMAP} {ssd}"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        # The A100's NVMe.
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        self.fstab("no")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID} {SMAP} {SUUID}"),
                         CRYPTTAB_HEADER + "\n" +
                         crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", CRYPTTAB_OPTIONS) + "\n" +
                         crypttab_py(SMAP, "UUID=" + SUUID, "/crypto_keyfile.bin", CRYPTTAB_OPTIONS) + "\n")

    def test_rehearsal_crypttab_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertRegex(crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", CRYPTTAB_OPTIONS), r.stdout.strip())
        self.assertNotRegex(crypttab_py(MAP, "UUID=" + UUID, "none", "luks"), r.stdout.strip())


# Q4OS 6.11's /etc/default/grub, as in its live image, shortened (the
# comments the module's rule reads kept).
GRUB_IMAGE = """# If you change this file or any /etc/default/grub.d/*.cfg file,
# run 'update-grub' afterwards to update /boot/grub/grub.cfg.

GRUB_DEFAULT=0
GRUB_TIMEOUT_STYLE=menu
GRUB_TIMEOUT=4
# GRUB_TABLE_DISTRIBUTOR is the name shown in the GRUB boot menu title,
# it is safe to customize freely.
GRUB_TABLE_DISTRIBUTOR='Q4OS 6 Andromeda'
GRUB_CMDLINE_LINUX_DEFAULT="quiet loglevel=3 systemd.log_color=0 systemd.show_status=1"
GRUB_CMDLINE_LINUX=""

GRUB_DISABLE_OS_PROBER=true

#GRUB_BADRAM="0x01234567,0xfefefefe,0x89abcdef,0xefefefef"
# Uncomment if you don't want GRUB to pass "root=UUID=xxx" parameter to Linux
#GRUB_DISABLE_LINUX_UUID=true

# Background image
GRUB_BACKGROUND=""

# GRUB_DISTRIBUTOR sets the identifier grub-install and shim/grub
# /boot/efi/EFI/. Do not edit this value by hand: changing it can
GRUB_DISTRIBUTOR='Q4OS_Andromeda'
"""

CMDLINE = (f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} resume=/dev/mapper/{SMAP} "
           "loglevel=3 systemd.log_color=0 systemd.show_status=1")


class Grub(Base):
    def rewrite_py(self, text, items):
        """The grubcfg module's update_existing_config."""
        out = []
        items = dict(items)
        for line in text.splitlines(True):
            line = line.strip()
            if "=" in line:
                key = line.lstrip("#").split("=")[0].strip()
                if key in items:
                    out.append(f"{key}={items.pop(key)}")
                    continue
            out.append(line)
        out += [f"{k}={v}" for k, v in items.items()]
        return "".join(line + "\n" for line in out)

    def test_cmdline_image(self):
        f = self.tmpfile(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} {SUUID} {SMAP} no no $(grub_default_params {f})")
        self.assertEqual(out, CMDLINE + "\n")

    def test_cmdline_systemd_naming_and_plymouth(self):
        out = self.out(f"grub_cmdline {UUID} {MAP} {SUUID} {SMAP} yes yes quiet splash resume=/x loglevel=3 loglevel=4")
        self.assertEqual(out, f"quiet rd.luks.uuid={UUID} splash rd.luks.uuid={SUUID} resume=/dev/mapper/{SMAP} loglevel=3\n")

    def test_rewrite_image_file(self):
        f = self.tmpfile(GRUB_IMAGE)
        got = self.out(f"grub_default_rewrite {f} '{CMDLINE}' Q4OS_Andromeda yes")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{CMDLINE}'",
                                            "GRUB_DISTRIBUTOR": "'Q4OS_Andromeda'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertTrue(got.endswith("GRUB_DISTRIBUTOR='Q4OS_Andromeda'\nGRUB_ENABLE_CRYPTODISK=y\n"))
        self.assertIn(f"\nGRUB_CMDLINE_LINUX_DEFAULT='{CMDLINE}'\nGRUB_CMDLINE_LINUX=\"\"\n", got)
        self.assertIn("GRUB_TABLE_DISTRIBUTOR='Q4OS 6 Andromeda'\n", got)
        self.assertIn("GRUB_DISABLE_OS_PROBER=true\n", got)

    def test_rewrite_appends(self):
        text = "#GRUB_DISTRIBUTOR=x\nGRUB_DISTRIBUTOR=y\nGRUB_SAVEDEFAULT=true\n"
        f = self.tmpfile(text)
        got = self.out(f"grub_default_rewrite {f} 'quiet' Q4OS_Andromeda yes")
        want = self.rewrite_py(text, {"GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'", "GRUB_DISTRIBUTOR": "'Q4OS_Andromeda'",
                                      "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertTrue(got.endswith("GRUB_CMDLINE_LINUX_DEFAULT='quiet'\nGRUB_ENABLE_CRYPTODISK=y\n"))

    def test_rehearsal_checks_this_command_line(self):
        self.assertIn("GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid "
                      "resume=/dev/mapper/luks-$suuid loglevel=3 systemd.log_color=0 systemd.show_status=1'", QTEXT)


LOCALE_GEN = """# This file lists locales that you wish to have built.
#
# de_DE.UTF-8 UTF-8
# en_GB.UTF-8 UTF-8
# en_US ISO-8859-1
# en_US.UTF-8 UTF-8
# fr_FR.UTF-8 UTF-8
"""


class Locale(Base):
    def test_locale_gen(self):
        f = self.tmpfile(LOCALE_GEN)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} fr_FR.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\nfr_FR.UTF-8 UTF-8\n")

    def test_locale_gen_image(self):
        # The image's: en_US.UTF-8 active already.
        f = self.tmpfile("# C.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         "# C.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\n")

    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

    def test_vconsole(self):
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        # The image's vconsole.conf is a link to default/keyboard, so the
        # module reads (and writes) /etc/default/keyboard.
        f = self.tmpfile(DEFAULT_KEYBOARD_IMAGE)
        image = DEFAULT_KEYBOARD_IMAGE
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), image + "KEYMAP=us\n")
        f = self.tmpfile("FONT=ter-v16n\n  KEYMAP=de\nKEYMAP_TOGGLE=x\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=ter-v16n\nKEYMAP=us\nKEYMAP_TOGGLE=x\n")

    def test_default_keyboard(self):
        # The module's template for us/pc105 is the image's own file, byte for byte.
        self.assertEqual(self.out("default_keyboard_text pc105 us"), DEFAULT_KEYBOARD_IMAGE)

    def test_keyboard_writes(self):
        # The module's order: vconsole.conf (through its link), the X.org
        # file, then /etc/default/keyboard, so the KEYMAP line is undone.
        v, x, d = (TEXT.index('cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"'),
                   TEXT.index('x11_keyboard_text us >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"'),
                   TEXT.index('cat "$W/default-keyboard" >"$T/etc/default/keyboard"'))
        self.assertLess(v, x)
        self.assertLess(x, d)

    def test_x11_keyboard(self):
        self.assertEqual(self.out("x11_keyboard_text us"),
                         "# Read and parsed by systemd-localed. It's probably wise not to edit this file\n"
                         "# manually too freely.\n"
                         "Section \"InputClass\"\n"
                         "        Identifier \"system-keyboard\"\n"
                         "        MatchIsKeyboard \"on\"\n"
                         "        Option \"XkbLayout\" \"us\"\n"
                         "EndSection\n")

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text thinkpad"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  thinkpad\n")


SETTINGS = """---
modules-search: [ local ]
sequence:
- show:
  - welcome
  - partition
- exec:
""" + "".join(f"  - {m}\n" for m in quoted("EXEC_SEQUENCE").split()) + """- show:
  - finished
branding: debian
dont-chroot: false
"""


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}").strip(), quoted("EXEC_SEQUENCE"))
        self.assertEqual(len(quoted("EXEC_SEQUENCE").split()), 29)


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        rc, out, err = self.sh(f"check_passphrase {f.name}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            rc, out = self.check(p)
            self.assertEqual((rc, out), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("q4os-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: q4os-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/q4os", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("q4os-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-Q4OS-INSTALL-OK", QTEXT)
        self.assertIn("BKO-Q4OS-INSTALL-OK", TEXT)


class Guards(unittest.TestCase):
    """The erase's and the writes' guards, as text."""

    def test_holders_checked_before_the_wipe(self):
        code = TEXT[TEXT.index("# --- partition: erase"):]
        self.assertIn("also sits on $others: take it down by hand first", code)
        self.assertIn("crypt|lvm|raid*) ;;", code)
        self.assertLess(code.index("also sits on $others"), code.index('cryptsetup close "$n"'))
        self.assertLess(code.index('cryptsetup close "$n"'), code.index("xargs wipefs -aq"))

    def test_disk_checks_fail_closed(self):
        self.assertIn('mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die', TEXT)
        self.assertIn('local s=${1%%\\[*}', TEXT)

    def test_on_disk(self):
        # A fake lsblk/losetup/findmnt: /dev/sdb1 on sdb; /dev/md0 on sda and
        # sdb; /dev/loop0 backed by a file on /dev/sda2.
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            exe(b / "lsblk", "#!/bin/sh\nfor a; do d=$a; done\ncase $d in\n"
                "/dev/sdb1) printf '/dev/sdb1 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/md0) printf '/dev/md0 raid1\\n/dev/sda1 part\\n/dev/sda disk\\n/dev/sdb2 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/loop0) printf '/dev/loop0 loop\\n' ;;\n"
                "/dev/sda2) printf '/dev/sda2 part\\n/dev/sda disk\\n' ;;\n"
                "/dev/odd) printf '/dev/odd mpath\\n' ;;\nesac\n")
            exe(b / "losetup", "#!/bin/sh\necho '/srv/x.img  '\n")
            exe(b / "findmnt", "#!/bin/sh\necho '/dev/sda2[/srv]'\n")
            fn = function("on_disk", TEXT)
            self.assertIn("[[ -b $s ]] || return 0", fn)
            fn = fn.replace("[[ -b $s ]]", "[[ $s == /dev/* ]]")
            for src, disk, want in (("/dev/sdb1", "/dev/sda", 0), ("/dev/sdb1[/@]", "/dev/sdb", 1),
                                    ("/dev/md0", "/dev/sda", 1), ("/dev/md0", "/dev/nvme0n1", 0),
                                    ("/dev/loop0", "/dev/sda", 1), ("/dev/loop0", "/dev/sdb", 0),
                                    ("tmpfs", "/dev/sda", 0), ("/dev/odd", "/dev/sda", 1), ("", "/dev/sda", 1)):
                r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                                    f"DISK={disk}\n{fn}on_disk '{src}' it; echo fine"],
                                   capture_output=True, text=True, timeout=30,
                                   env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
                self.assertEqual(r.returncode, want, (src, disk, r.stdout, r.stderr))
                self.assertEqual("fine" in r.stdout, want == 0, (src, disk, r.stdout))

    def test_writes_resolve_inside_the_target(self):
        files = re.search(r'^WRITE_FILES="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        dirs = re.search(r'^WRITE_DIRS="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        for f in ("root/.ssh/authorized_keys", "etc/ssh/sshd_config.d/10-backshot1.conf", "etc/fstab", "etc/crypttab",
                  "crypto_keyfile.bin", "etc/default/grub", "usr/share/initramfs-tools/hooks/encrypt_hook"):
            self.assertIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "boot/efi"):
            self.assertIn(d, dirs)
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        checks = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)]
        self.assertEqual(len(checks), 3)
        # Again after the ISO's hooks and packages have run.
        self.assertLess(TEXT.index("run_job q4oshook3"), checks[1])
        self.assertLess(TEXT.index("run_job sources-media-unmount"), checks[2])

    def test_teardown_closes_the_swap_and_both_volumes(self):
        cleanup = function("cleanup")
        self.assertIn('swapoff "$SWAPON"', cleanup)
        self.assertIn('cryptsetup close "$SMAP"', cleanup)
        self.assertIn('cryptsetup close "$MAP"', cleanup)
        self.assertLess(cleanup.index("swapoff"), cleanup.index("teardown"))

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(line for line in QTEXT.splitlines() if not line.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))


GRUB_REASON = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
               " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the boots, family A."""

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertTrue(ours)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))
        for x in ours.group(1).split():
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)
        self.assertIn("BACKUP_LABEL=mybig512", (BS1 / "thinkpad.conf").read_text())

    def test_three_boots(self):
        for want in ("vm rescue rescue", "vm q4os drive typed", "vm q4os-nodrive - typed",
                     "adopt q4os\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py", "EFI.Q4OS_Andromeda.shimx64.efi"):
            self.assertIn(want, QTEXT)
        # No drive-only boot: family A unlocks nothing from the drive.  No
        # typing after GRUB's: the initramfs opens both from the key file.
        self.assertNotIn("UNLOCK=drive", QTEXT)
        self.assertNotIn("type-luks-passphrase.py", QTEXT)
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 3)
        self.assertTrue((TESTVM / "console-boot.py").is_file())

    def rehearsal_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + f"want_family_a {UUID} {SUUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def record_fields(self, rec):
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(rec)
        self.addCleanup(os.unlink, f.name)
        return subprocess.run([BASH, "-c", f'. "{f.name}" && {fields}'], capture_output=True, text=True).stdout.strip()

    def test_family_a_record(self):
        pat = self.rehearsal_pattern()
        own = f"{MAP}:{UUID} {SMAP}:{SUUID}"
        out = self.record_fields(f"family=A\ngenerator=initramfs-tools\nvolumes=''\nown='{own}'\nreason='{GRUB_REASON}'\n")
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=D"), pat)
        self.assertNotRegex(out.replace("initramfs-tools", "dracut"), pat)
        self.assertNotRegex(out.replace(own, f"{MAP}:{UUID}"), pat)
        self.assertNotRegex(out.replace(GRUB_REASON, GRUB_REASON + "; another"), pat)

    def test_bs1_has_family_a_for_this(self):
        # What docs/design/q4os.md says BackShot1 does with this install:
        # initramfs-tools makes it a family D candidate, crypttab's key file
        # makes both volumes own, and GRUB opening /boot from LUKS makes it
        # attended (lk_grub_luks); the cycle refuses an attended run.
        luks = (BS1 / "bs1-luks").read_text()
        self.assertRegex(luks, r"initramfs-tools\) family=D")
        self.assertIn('unhandled=("$(grub_luks_reason "$g")" ${unhandled[@]+"${unhandled[@]}"})', luks)
        self.assertIn("GRUB asks for the passphrase of", (BS1 / "bs1-common").read_text())
        self.assertRegex((BS1 / "backshot1").read_text(), r"attended\) die .*restore it by hand")

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\ncase $2 in *socket*) exit 0 ;; esac\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOQ4OTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("q4os drive typed", True), ("rescue rescue", False), ("q4os-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=2984 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                                    f"die() {{ echo \"$*\" >&2; exit 1; }}\n{head}{function('vm', QTEXT)}vm {args}\nwait\n"],
                                   capture_output=True, text=True, timeout=30,
                                   env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
                self.assertEqual(r.returncode, 0, r.stderr)
                argv = log.read_text().splitlines()
                name = args.split()[0]
                if wrapped:
                    self.assertEqual(argv[:4], ["/h/../console-boot.py", f"{t}/console-{name}.log", "/p", "--"])
                    self.assertIn("stdio", argv)
                else:
                    self.assertEqual(argv[0], "qemu")
                    self.assertIn(f"file:{t}/console-{name}.log", argv)
                drives = " ".join(argv)
                self.assertEqual("usb-storage,bus=usb.0,drive=big" in drives, args.split()[1] in ("drive", "rescue"))
                self.assertIn("nvme,drive=internal,serial=BKOQ4OTEST", drives)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or later")
class AdoptFamilyA(unittest.TestCase):
    """bs1-luks's luks_adopt on a fake Q4OS 6.11 as q4os-bootstrap.sh leaves
    it: systemd, initramfs-tools, the root's LUKS1 volume and the swap's,
    both opened by cryptroot from /crypto_keyfile.bin (crypttab_text's
    lines, keyscript=/bin/cat), GRUB opening the root's (/boot inside it).
    Family A: both volumes own, GRUB's reason alone; crypttab and the
    initramfs untouched; the record the rehearsal's want_family_a wants."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="q4o-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/initramfs-tools/hooks", "etc/default"):
            (t / d).mkdir(parents=True)
        (t / "etc/default/grub").write_text(GRUB_IMAGE.replace("GRUB_DISTRIBUTOR='Q4OS_Andromeda'\n",
                                                               "GRUB_DISTRIBUTOR='Q4OS_Andromeda'\nGRUB_ENABLE_CRYPTODISK=y\n"))
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-6.12.118+deb13-amd64 root=/dev/mapper/{MAP} ro {CMDLINE}\n")
        r = subprocess.run([BASH, "-c", function("crypttab_line") + function("crypttab_text") +
                            f"crypttab_text {MAP} {UUID} {SMAP} {SUUID}"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = r.stdout
        (t / "crypttab").write_text(self.tab)
        (t / "boot/initrd.img-6.12.118+deb13-amd64").write_text("image\n")
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo crypto_keyfile.bin
            echo cryptroot/crypttab
            echo {rel}/etc/crypttab
            echo usr/lib/modules/6.12.118+deb13-amd64/kernel/drivers/usb/storage/usb-storage.ko.xz
            """))

    def adopt(self):
        t = self.t
        reason_fn = function("grub_luks_reason", (BS1 / "bs1-common").read_text())
        for a, b in (('for f in "$GRUB_DEFAULTS" "$GRUB_DEFAULTS".d/*.cfg; do', f'for f in "{t}$GRUB_DEFAULTS"; do'),
                     ("in $f)", "in ${f#" + str(t) + "})")):
            self.assertIn(a, reason_fn)
            reason_fn = reason_fn.replace(a, b)
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOQ4OTEST
            GRUB_DEFAULTS=/etc/default/grub
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ printf '%s\\n' "/dev/nvme0n1p2 {UUID} {MAP}" "/dev/nvme0n1p3 {SUUID} {SMAP}"; }}
            lk_early() {{ true; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; }}
            # bs1-common's: GRUB's /boot is on the root's volume; the reason
            # read from the fake root's /etc/default/grub.
            grub_luks_boot() {{ local n; for n; do [[ $n != {MAP} ]] || echo "$n"; done; }}
            {reason_fn}
            luks_adopt
            """)
        r = subprocess.run([BASH4, "-c", script], capture_output=True, text=True, timeout=60,
                           env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def test_adopt_records_family_a(self):
        t = self.t
        out = self.adopt()
        self.assertIn("A: " + GRUB_REASON, out)
        self.assertEqual((t / "crypttab").read_text(), self.tab, "family A leaves crypttab alone")
        self.assertFalse((t / "remakes").exists(), "nor remakes the initramfs")
        self.assertFalse((t / "etc/initramfs-tools/hooks/backshot1").exists())
        rec = (t / "etc/backshot1/luks-unlock").read_text()
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        r2 = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + f"want_family_a {UUID} {SUUID}"],
                            capture_output=True, text=True, timeout=30)
        self.assertRegex(r.stdout.strip(), r2.stdout.strip(), rec)
        # Again: the same record, nothing else.
        self.adopt()
        self.assertEqual((t / "etc/backshot1/luks-unlock").read_text(), rec)
        self.assertEqual((t / "crypttab").read_text(), self.tab)


if __name__ == "__main__":
    unittest.main()
