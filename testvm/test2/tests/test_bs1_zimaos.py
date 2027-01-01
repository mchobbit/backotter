"""BackShot1 on ZimaOS, offline only (docs/design/zimaos.md, "BackShot1,
offline only"): bs1-zimaos's checks, run from the script's own text with
fakes (the live gate's sshd_config and key reads, grubenv's keys, the live
record, the dump's layout, the exact manifest comparison, the NVRAM entry,
the guard that the drive is hidden from ZimaOS, the network repository),
zimaos-bootstrap.sh's seed that hides it, has_disk's SATA fallback, and the driver's ZimaOS words against a fake ssh and scp (push_run,
phase1-offline, verify-disk, boot-check and its pending logs,
cycle-offline's refusals, stage --rescue on the Linux stick).  No root, no
ZimaOS, no stick."""

import fcntl
import json
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import unittest
import hashlib
import http.server
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402
import test_bs1_mageia as M  # noqa: E402  (skips the module as root)
import test_bs1_netrepo as N  # noqa: E402  (its fake REST server)

BS1 = M.BS1
Z = BS1 / "bs1-zimaos"
COMMON = BS1 / "bs1-common"
DRIVER = BS1 / "backshot1"
BASH = M.BASH
BSDTAR = shutil.which("bsdtar")
GUID0 = "8d3d53e3-6d49-4c38-8349-aff6859e82fd"
RUN = "zimaos-1.8.1-20261213-010203"


def zfuncs(*names, path=Z):
    return "".join(M.function(path, n) for n in names)


class Static(unittest.TestCase):
    def test_script_and_words(self):
        self.assertTrue(os.stat(Z).st_mode & stat.S_IXUSR)
        text = Z.read_text()
        self.assertIn('. "$(dirname "$(readlink -f "$0")")/bs1-common"', text)
        for w in ("drive-guard)", "live)", "backup)", "verify-disk)", "boot-check)"):
            self.assertIn("\n" + w, text)
        r = subprocess.run([BASH, "-n", str(Z)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_staged_on_the_drive(self):
        drv = DRIVER.read_text()
        self.assertIn("to-stick,efi,hold,xcheck,zimaos,tools,tools-check}", drv)
        self.assertIn("unlock-key,list,to-stick,efi,hold,xcheck,zimaos} \"root@$HOST:$d/backshot1/\"", drv)

    def test_driver_words(self):
        drv = DRIVER.read_text()
        tail = drv.split("\n*)\n", 1)[0]
        for w in ("drive-guard)", "phase1-offline)", "verify-disk)", "boot-check)", "cycle-offline)"):
            self.assertIn("\n" + w, tail)
        # The other systems' words don't run ZimaOS's.
        for word in ("cycle)", "phase1)", "verify)", "reboot)", "wait-host)", "to-stick)", "plan)", "phase2)"):
            body = drv.split("\n" + word, 1)[1].split("\n    ;;\n", 1)[0]
            self.assertNotIn("zimaos", body.replace("bs1-zimaos,", ""), word)
            self.assertNotIn("drive-guard", body, word)


@unittest.skipUnless(BASH, "needs bash")
class Gate(M.Base):
    """The live gate's pieces."""

    def test_version(self):
        r = self.bash(zfuncs("version_ok") + """
for v in 1.8 1.8.1 1.8.10; do version_ok $v || echo "no $v"; done
for v in 1.9 1.80 2.0 1.8.x ''; do ! version_ok "$v" || echo "yes $v"; done""")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    def test_slot_a(self):
        c = self.t / "cmdline"
        r = self.bash(f"ZIMAOS_CMDLINE={c} ZIMAOS_SYSTEM0={GUID0}\n" + zfuncs("cmdline_arg", "slot_a_booted") + f"""
echo 'BOOT_IMAGE=/A/vmlinuz root=PARTUUID={GUID0.upper()} rauc.slot=A quiet' >{c}
slot_a_booted && echo a
echo 'root=PARTUUID={GUID0} rauc.slot=B' >{c}
slot_a_booted || echo b
echo 'root=PARTUUID=00000000-6d49-4c38-8349-aff6859e82fd rauc.slot=A' >{c}
slot_a_booted || echo c""")
        self.assertEqual(r.stdout.split(), ["a", "b", "c"], r.stderr)

    def test_grubenv_keys_and_mark_good(self):
        g = self.t / "grubenv"
        g.write_bytes(b"# GRUB Environment Block\nMACHINE_ID=abc\nORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nB_TRY=0\n" + b"#" * 900)
        pre = f"ZIMAOS_KEYS='ORDER A_OK A_TRY B_OK B_TRY MACHINE_ID' ZIMAOS_WAIT=0\n" + zfuncs("grubenv_keys", "env_of", "mark_good_wait")
        r = self.bash(pre + f"grubenv_keys {g}; mark_good_wait {g} A && echo good")
        self.assertEqual(r.stdout.splitlines(), ["ORDER=A B", "A_OK=1", "A_TRY=0", "B_OK=0", "B_TRY=0", "MACHINE_ID=abc", "good"],
                         r.stderr)
        g.write_bytes(b"ORDER=A B\nA_OK=1\nA_TRY=1\n")
        r = self.bash(pre + f"mark_good_wait {g} A || echo rc=$?")
        self.assertIn("slot A isn't marked good after 0 s", r.stdout)
        self.assertIn("rc=1", r.stdout)

    def seed(self, text, sshd="/nonexistent/sshd"):
        f = self.t / "sshd_config"
        f.write_text(text)
        r = self.bash(f"ZIMAOS_SSHD={sshd}\n" + zfuncs("seed_missing") + f"seed_missing {f}")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_seed_effective(self):
        """sshd -T's values win over the file; the file only where sshd -T
        fails or says nothing."""
        sshd = self.bin / "sshd"
        good = "port 22\npermitrootlogin without-password\npersourcemaxstartups none\npersourcepenalties no\n"
        bad_file = "PermitRootLogin yes\n"
        M.exe(sshd, f"#!/bin/sh\n[ \"$1\" = -T ] || exit 9\ncat <<'EOF'\n{good}EOF\n")
        self.assertEqual(self.seed(bad_file, sshd), [])
        # An sshd without PerSourcePenalties has none.
        M.exe(sshd, "#!/bin/sh\nprintf 'PermitRootLogin prohibit-password\\nPerSourceMaxStartups none\\n'\n")
        self.assertEqual(self.seed(bad_file, sshd), [])
        # The effective values a file's first lines would hide: a Match-less
        # Include, a later default.
        M.exe(sshd, "#!/bin/sh\nprintf 'permitrootlogin yes\\npersourcemaxstartups 10:30\\npersourcepenalties crash:90s authfail:5s\\n'\n")
        ok = "PermitRootLogin prohibit-password\nPerSourceMaxStartups none\nPerSourcePenalties no\n"
        self.assertEqual(self.seed(ok, sshd),
                         ["PermitRootLogin prohibit-password", "PerSourceMaxStartups none", "PerSourcePenalties no"])
        # sshd -T fails (a bad config, no host keys): the file.
        M.exe(sshd, "#!/bin/sh\necho 'sshd: no hostkeys available' >&2\nexit 1\n")
        self.assertEqual(self.seed(ok, sshd), [])
        self.assertEqual(self.seed(bad_file + ok, sshd), ["PermitRootLogin prohibit-password"])

    def test_seed(self):
        ok = "# seed\nPermitRootLogin prohibit-password\nPerSourceMaxStartups none\nPerSourcePenalties no\n"
        self.assertEqual(self.seed(ok + "PermitRootLogin yes\n"), [])
        self.assertEqual(self.seed("  permitrootlogin=prohibit-password\n" + ok), [])
        # sshd keeps the first: an earlier value wins.
        self.assertEqual(self.seed("PermitRootLogin yes\n" + ok), ["PermitRootLogin prohibit-password"])
        # After a Match block it is no global value.
        self.assertEqual(self.seed("PermitRootLogin prohibit-password\nMatch User x\nPerSourceMaxStartups none\nPerSourcePenalties no\n"),
                         ["PerSourceMaxStartups none", "PerSourcePenalties no"])
        r = self.bash("ZIMAOS_SSHD=/nonexistent/sshd\n" + zfuncs("seed_missing") + f"seed_missing {self.t}/none")
        self.assertEqual(len(r.stdout.splitlines()), 3)

    def test_rauc_status_stderr_dropped(self):
        text = Z.read_text()
        self.assertNotIn("rauc status 2>&1", text)
        # One place runs it, in the C locale: live's record and boot-check's.
        self.assertEqual(text.count("LC_ALL=C rauc status 2>/dev/null"), 1)
        self.assertEqual(text.count("$(rauc_status)"), 2)

    def test_root_key(self):
        want, have = self.t / "want", self.t / "have"
        want.write_text("ssh-ed25519 AAAAkey ctl@mac\n")
        pre = f"ZIMAOS_ROOT_KEYS={have}\n" + zfuncs("key_pairs", "root_has_key")
        have.write_text('from="10.0.0.0/8",no-pty ssh-ed25519 AAAAkey other\r\nssh-rsa BBBB x\n')
        self.assertEqual(self.bash(pre + f"root_has_key {want} && echo yes").stdout, "yes\n")
        have.write_text("ssh-ed25519 AAAAother x\n")
        self.assertEqual(self.bash(pre + f"root_has_key {want} || echo no").stdout, "no\n")
        want.write_text("# nothing\n")
        self.assertEqual(self.bash(pre + f"root_has_key {want} || echo no").stdout, "no\n")


# `rauc status` of ZimaOS 1.8.1 on g3 as the live record has it: the C
# locale's markers, and colours.
RAUC = """=== System Info ===
Compatible:  zimaos-zimacube
Variant:    \x20
Booted from: kernel.0 (A)

=== Bootloader ===
Activated: kernel.0 (A)

=== Slot States ===
  \x1b[1m[boot.0]\x1b[0m (/dev/disk/by-partlabel/casaos-boot, vfat, inactive\x1b[0m)

\x1b[1mx\x1b[0m \x1b[32m\x1b[32m\x1b[1m[kernel.0]\x1b[0m (/dev/disk/by-partlabel/casaos-kernel0, raw, \x1b[1mbooted\x1b[0m)
      bootname: \x1b[34mA\x1b[0m
      boot status: \x1b[32mgood\x1b[0m
    \x1b[32m\x1b[1m[rootfs.0]\x1b[0m (/dev/disk/by-partlabel/casaos-system0, raw, active\x1b[0m)

o \x1b[1m[kernel.1]\x1b[0m (/dev/disk/by-partlabel/casaos-kernel1, raw, inactive\x1b[0m)
      bootname: \x1b[34mB\x1b[0m
      boot status: \x1b[31mbad\x1b[0m
    \x1b[1m[rootfs.1]\x1b[0m (/dev/disk/by-partlabel/casaos-system1, raw, inactive\x1b[0m)
"""


@unittest.skipUnless(BASH, "needs bash")
class BootCheck(M.Base):
    """boot-check's compares with the live record and the baseline, on a PATH
    with ZimaOS's tools alone: no diff.  Each must fail where its command is
    missing or fails."""

    TOOLS = ("awk", "cat", "comm", "date", "grep", "head", "ls", "paste", "sed", "sort", "tee", "tr")
    OK = "ok    rauc's slots are as in the live record (rauc status)"
    BAD = "FAIL  rauc's slots are as in the live record (rauc status)"

    def setUp(self):
        super().setUp()
        for tool in self.TOOLS:
            (self.bin / tool).symlink_to(shutil.which(tool))
        self.gens = self.t / "generations"
        self.gens.mkdir()
        (self.gens / "b840").mkdir()
        (self.t / "cmdline").write_text("root=/dev/x rauc.slot=A\n")
        (self.t / "grubenv").write_text("ORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nB_TRY=0\nMACHINE_ID=m1\n")
        (self.t / "helper.log").write_text("BackShot1: hostname set\n")
        self.systemctl()

    def systemctl(self, failed="", rc=0, load="loaded", cond="no", at="10873912", show_rc=0):
        """at None: no ConditionTimestampMonotonic line; load None: no line at all."""
        show = "" if load is None else f"ConditionResult={cond}\\n" + (f"ConditionTimestampMonotonic={at}\\n" if at is not None else "") + f"LoadState={load}\\n"
        M.exe(self.bin / "systemctl", f"""#!/bin/sh
case $* in
"show -p LoadState -p ConditionResult -p ConditionTimestampMonotonic casaos-first-boot.service") printf '{show}'; exit {show_rc} ;;
is-enabled*) echo enabled ;;
is-active*) echo active ;;
--failed*) printf '{failed}'; exit {rc} ;;
esac
""")

    def drop(self, tool):
        (self.bin / tool).unlink()

    def boot(self, now=RAUC, was=RAUC, rc=0, failed="", baseline="", rauc=True):
        """word_boot_check itself; only what isn't compared here is made up."""
        d = self.t / "in"
        d.mkdir(exist_ok=True)
        (d / "entry").write_text("0002\n")
        (d / "zimaos.txt").write_text(baseline or "helper 1\nhostname g3\ngrubenv MACHINE_ID=m1\ngrubenv B_OK=0\ngeneration b840\n")
        (d / "live.txt").write_text("LIVE format 1\n" + "".join(f"LIVE failed {u}\n" for u in failed.split())
                                    + "".join(f"LIVE rauc {l}\n" for l in was.splitlines()) + "LIVE result OK\n", encoding="utf-8")
        (self.t / "rauc").write_text(now, encoding="utf-8")
        if rauc:
            M.exe(self.bin / "rauc", f'#!/bin/sh\n[ "$*" = status ] && [ "$LC_ALL" = C ] || exit 9\ncat {self.t}/rauc\necho noise >&2\nexit {rc}\n')
        # The script's own PATH only: no diff.
        r = self.bash(f"""set +e  # as bs1-common
PATH={self.bin} LOG={self.t}/boot.log HERE=/h SOURCE_HOST=g3 BACKUP_LABEL=bs1-g3 ZIMAOS_WAIT=0 ZIMAOS_SYSTEM0={GUID0}
ZIMAOS_KEYS='ORDER A_OK A_TRY B_OK B_TRY MACHINE_ID' ZIMAOS_HELPER_LINE='BackShot1: hostname set'
ZIMAOS_CMDLINE={self.t}/cmdline ZIMAOS_GRUBENV={self.t}/grubenv ZIMAOS_GENERATIONS={self.gens} ZIMAOS_HELPER_LOG={self.t}/helper.log
fails=0
! command -v diff >/dev/null || exit 99
say() {{ printf '%s\\n' "$*" | tee -a "$LOG"; }}
step() {{ :; }}
system_settled() {{ echo running; }}
slot_a_booted() {{ :; }}
drive_guard() {{ :; }}
this_host() {{ echo g3; }}
boot_current() {{ echo 0002; }}
is_puppy() {{ false; }}; is_easyos() {{ false; }}; is_dinit() {{ false; }}; is_systemd_booted() {{ true; }}
""" + M.function(COMMON, "failed_units")
                      + zfuncs("env_of", "grubenv_keys", "mark_good_wait", "helper_count", "live_get_all", "rauc_status", "rauc_plain", "check", "same", "host_is",
                               "no_first_boot_arg", "condition_false", "same_generations", "new_failed", "rauc_same", "word_boot_check")
                      + f"word_boot_check {d}; echo rc=$?")
        self.assertNotEqual(r.returncode, 99, "diff is on the PATH")
        return r.stdout

    def fails(self, out, *want):
        """OUT is a FAIL of WANT's checks (how each begins) and no others."""
        got = [l[6:] for l in out.splitlines() if l.startswith("FAIL  ")]
        self.assertEqual(len(got), len(want), out)
        for g, w in zip(got, want):
            self.assertTrue(g.startswith(w), out)
        self.assertIn(f"BOOT: FAIL: {len(want)} checks\nrc=1\n", out)

    def test_same_without_diff(self):
        out = self.boot()
        self.assertIn(self.OK, out)
        self.assertIn("BOOT: PASS\nrc=0\n", out)
        self.assertNotIn("noise", out)

    def test_colours_and_markers_apart(self):
        plain = RAUC
        for c in ("0", "1", "31", "32", "34"):
            plain = plain.replace(f"\x1b[{c}m", "")
        self.assertNotIn("\x1b", plain)
        symbols = RAUC.replace("\x1b[1mx\x1b[0m ", "\x1b[32m●\x1b[0m ").replace("\no ", "\n○ ")
        self.assertEqual(symbols.count("●") + symbols.count("○"), 2)
        for a in (RAUC, plain, symbols):
            for b in (RAUC, plain, symbols):
                self.assertIn(self.OK, self.boot(now=a, was=b))

    def test_differences_fail(self):
        for old, new, line in (
                ("\x1b[31mbad", "\x1b[32mgood", '  rauc status: "      boot status: good", the live record: "      boot status: bad"'),
                ("\x1b[32mgood", "\x1b[31mbad", '  rauc status: "      boot status: bad", the live record: "      boot status: good"'),
                ("casaos-system0, raw, active", "casaos-system0, raw, inactive", "casaos-system0, raw, inactive)"),
                ("casaos-kernel0, raw, \x1b[1mbooted", "casaos-kernel0, raw, \x1b[1minactive", "casaos-kernel0, raw, inactive)"),
                ("casaos-boot, vfat", "casaos-boot, ext4", "casaos-boot, ext4, inactive)"),
                ("by-partlabel/casaos-system1", "by-partlabel/other", "by-partlabel/other, raw"),
                ("[rootfs.1]", "[rootfs.2]", "[rootfs.2] ("),
                ("\x1b[34mB", "\x1b[34mC", "bootname: C"),
                ("zimaos-zimacube", "zimaos-other", "Compatible:  zimaos-other"),
                ("Booted from: kernel.0 (A)", "Booted from: kernel.1 (B)", "Booted from: kernel.1 (B)"),
                ("Activated: kernel.0 (A)", "Activated: kernel.1 (B)", "Activated: kernel.1 (B)"),
                # A marker where there was none says the slot has a bootname.
                ("    \x1b[1m[rootfs.1]", "o \x1b[1m[rootfs.1]", "* [rootfs.1]")):
            self.assertEqual(RAUC.count(old), 1, old)
            out = self.boot(now=RAUC.replace(old, new))
            self.assertIn(line, out)
            self.assertEqual(out.count("  rauc status: "), 1, out)
            self.fails(out, "rauc's slots")
        # A slot gone, or one more.
        short = RAUC[:RAUC.index("\no ")]
        for now, was in ((short, RAUC), (RAUC, short)):
            out = self.boot(now=now, was=was)
            self.assertIn("[kernel.1]", out)
            self.fails(out, "rauc's slots")

    def test_at_most_ten_lines(self):
        out = self.boot(now="".join(f"other {i}\n" for i in range(30)))
        self.assertEqual(out.count("  rauc status: "), 10)
        self.assertIn(self.BAD, out)

    def test_nothing_to_compare_fails(self):
        for was in ("", "\n\n"):
            for now in (RAUC, ""):
                out = self.boot(was=was, now=now)
                self.assertIn("the live record has no rauc status", out)
                self.fails(out, "rauc's slots")
        for now in ("", "\n \n"):
            out = self.boot(now=now)
            self.assertIn("rauc status said nothing", out)
            self.fails(out, "rauc's slots")

    def test_rauc_fails(self):
        # Also where it printed all of it first.
        out = self.boot(rc=1)
        self.assertIn("rauc status failed", out)
        self.fails(out, "rauc's slots")
        self.drop("rauc")
        self.fails(self.boot(rauc=False), "rauc's slots")

    def test_sed_missing_or_failing(self):
        self.drop("sed")
        self.assertIn(self.BAD, self.boot())
        self.assertIn("can't read the live record's rauc status (sed)", self.boot())
        M.exe(self.bin / "sed", f"#!/bin/sh\n{shutil.which('sed')} \"$@\"\nexit 4\n")
        self.assertIn(self.BAD, self.boot())

    def test_failed_units(self):
        self.systemctl("a.service loaded failed failed A\\n")
        self.assertIn("BOOT: PASS", self.boot(failed="b.service a.service"))
        out = self.boot(failed="b.service")
        self.assertIn("(now failed: a.service)", out)
        self.fails(out, "no failed unit")
        # Not known: systemctl fails, or a tool is missing.
        self.systemctl(rc=1)
        self.fails(self.boot(), "no failed unit")
        self.systemctl()
        for tool in ("comm", "awk"):
            self.drop(tool)
            self.fails(self.boot(), "no failed unit")
            (self.bin / tool).symlink_to(shutil.which(tool))
        self.drop("systemctl")
        self.assertIn("FAIL  no failed unit the live record hadn't (now failed: not known", self.boot())

    def test_command_line(self):
        c = self.t / "cmdline"
        c.write_text("rauc.slot=A systemd.condition-first-boot=true\n")
        self.fails(self.boot(), "no first boot: no systemd.condition-first-boot")
        c.unlink()
        self.fails(self.boot(), "no first boot: no systemd.condition-first-boot")

    def test_first_boot_condition(self):
        what = "no first boot: casaos-first-boot.service's condition was evaluated, and false "
        seen = "(ConditionResult={}, ConditionTimestampMonotonic={}, LoadState={})\n"
        out = self.boot()
        self.assertIn("ok    " + what + seen.format("no", "10873912", "loaded"), out)
        self.assertIn("BOOT: PASS\nrc=0\n", out)
        for load, cond, at in (
                ("not-found", "no", "0"),  # no such unit
                ("not-found", "no", "10873912"),
                ("masked", "no", "10873912"),
                ("loaded", "no", "0"),  # never evaluated
                ("loaded", "no", ""),
                ("loaded", "yes", "10873912"),  # a first boot
                ("loaded", "", "10873912")):
            with self.subTest(load=load, cond=cond, at=at):
                self.systemctl(load=load, cond=cond, at=at)
                out = self.boot()
                self.assertIn("FAIL  " + what + seen.format(cond, at, load), out)
                self.fails(out, what)
        for kw, why in ((dict(at=None), "(ConditionResult=no, LoadState=loaded)"),
                        (dict(load=None), "(systemctl show said nothing)"),
                        (dict(show_rc=1), "(systemctl show failed)")):
            with self.subTest(**kw):
                self.systemctl(**kw)
                out = self.boot()
                self.assertIn("FAIL  " + what + why + "\n", out)
                self.fails(out, what)

    def test_generations_and_helper(self):
        base = "helper 0\nhostname g3\ngrubenv MACHINE_ID=m1\ngrubenv B_OK=0\n"
        (self.t / "helper.log").unlink()
        (self.gens / "b840").rmdir()
        self.assertIn("BOOT: PASS", self.boot(baseline=base))
        self.gens.rmdir()
        self.assertIn("BOOT: PASS", self.boot(baseline=base))
        self.gens.mkdir()
        # Nothing in the baseline, and nothing that could be read here.
        self.drop("ls")
        self.fails(self.boot(baseline=base), "no /etc rebuild")
        (self.bin / "ls").symlink_to(shutil.which("ls"))
        (self.t / "helper.log").mkdir()  # grep's exit 2
        self.fails(self.boot(baseline=base), "the first-boot hostname helper")

    def test_b_ok_in_neither(self):
        (self.t / "grubenv").write_text("A_OK=1\nA_TRY=0\nMACHINE_ID=m1\n")
        self.fails(self.boot(baseline="helper 1\nhostname g3\ngrubenv MACHINE_ID=m1\ngeneration b840\n"), "B_OK is the baseline's")

    def live(self, now=RAUC, rc=0):
        """word_live's record of it."""
        (self.t / "rauc").write_text(now)
        M.exe(self.bin / "rauc", f"#!/bin/sh\ncat {self.t}/rauc\nexit {rc}\n")
        body = M.function(Z, "word_live")
        part = body[body.index("    if ! w=$(rauc_status)"):body.index("    # Again, at the end")]
        return self.bash(f"set +e\nPATH={self.bin}\ndie() {{ echo \"DIE $*\"; exit 1; }}\n" + zfuncs("rauc_status") + part)

    def test_live_records_it(self):
        r = self.live()
        self.assertEqual((r.returncode, r.stdout), (0, "".join(f"LIVE rauc {l}\n" for l in RAUC.splitlines())), r.stderr)
        for kw in (dict(now=""), dict(rc=1)):
            r = self.live(**kw)
            self.assertEqual(r.returncode, 1)
            self.assertTrue(r.stdout.startswith("DIE rauc status failed, or said nothing"), r.stdout)

    def test_live_gate_needs_its_tools(self):
        """The gate's "nothing found" answers, where the command is missing."""
        ota, keys = self.t / "ota", self.t / "keys"
        pre = f"set +e\nPATH={self.bin} ZIMAOS_OTA={ota} ZIMAOS_ROOT_KEYS={keys} ZIMAOS_SSHD=sshd\n" + zfuncs("ota_pending", "key_pairs", "root_has_key", "seed_missing")
        M.exe(self.bin / "sshd", "#!/bin/sh\nprintf 'permitrootlogin no\\n'\n")
        keys.write_text("ssh-ed25519 AAAAkey x\n")
        run = lambda what: self.bash(pre + what + "; echo rc=$?").stdout
        self.assertEqual(run("ota_pending"), "rc=1\n")
        ota.mkdir()
        self.assertEqual(run("ota_pending"), "rc=1\n")
        self.assertEqual(run(f"root_has_key {keys}"), "rc=0\n")
        self.assertIn("rc=0", run("seed_missing /none"))
        for tool, what, rc in (("ls", "ota_pending", 0), ("grep", f"root_has_key {keys}", 1), ("awk", "seed_missing /none", 127)):
            self.drop(tool)
            self.assertEqual(run(what), f"rc={rc}\n", tool)
            (self.bin / tool).symlink_to(shutil.which(tool))
        (ota / "x.raucb").write_text("")
        self.assertEqual(run("ota_pending"), "rc=0\n")


def live_record(host="thinkpad", age=60, os_="zimaos 1.8.1", slot="A", result=True):
    lines = ["LIVE format 1", f"LIVE time {int(time.time()) - age}", f"LIVE host {host}", f"LIVE os {os_}",
             f"LIVE slot {slot}", "LIVE grubenv ORDER=A B", "LIVE grubenv A_OK=1"]
    if result:
        lines.append("LIVE result OK")
    return "\n".join(lines)


@unittest.skipUnless(BASH, "needs bash")
class Record(M.Base):
    def check(self, live, **kw):
        f = self.t / "live"
        f.write_text(live)
        r = self.bash("SOURCE_HOST=thinkpad ZIMAOS_LIVE_AGE=7200\nLIVE=$(cat " + str(f) + ")\n"
                      + zfuncs("live_get", "live_get_all", "version_ok", "live_check", "live_env")
                      + 'live_check\nlive_env\nprintf "env %s\\n" "${ENV_ARGS[@]}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        return [l for l in r.stdout.splitlines() if not l.startswith("env ")], [l for l in r.stdout.splitlines() if l.startswith("env ")]

    def test_good(self):
        why, env = self.check(live_record())
        self.assertEqual(why, [])
        self.assertEqual(env, ["env ORDER=A B", "env A_OK=1"])

    def test_refused(self):
        self.assertIn("min old", self.check(live_record(age=3 * 3600))[0][0])
        self.assertIn("not thinkpad", self.check(live_record(host="other"))[0][0])
        self.assertIn("not ZimaOS 1.8", self.check(live_record(os_="zimaos 1.9.0"))[0][0])
        self.assertIn("not A", self.check(live_record(slot="B"))[0][0])
        self.assertIn("not a whole record", self.check(live_record(result=False))[0][0])


def layout(**over):
    v = {"ORDER": "A B", "A_OK": "1", "A_TRY": "0", "B_OK": "0", "B_TRY": "0", "MACHINE_ID": "m1"}
    v.update(over.pop("vars", {}))
    parts = [{"number": n, "raw_partition": {"image": f"p{n}.img", "size_bytes": n * 1024, "sha256": f"{n:064x}"}}
             for n in range(1, 8)] + [{"number": 8}]
    srcs = [{"path": f"/.bko-holt/rawpart/p{n}.img", "fstype": "raw"} for n in range(1, 8)]
    srcs.append({"path": "/var/lib/casaos_data", "fstype": "ext4", "from": None, "source": "/dev/nvme0n1p8"})
    d = {"os": {"id": "zimaos", "version_id": "1.8.1", "pretty_name": "ZimaOS 1.8.1"}, "firmware": {"mode": "uefi"},
         "boot": {"zimaos": {"live": False, "disk": "nvme0n1", "slot": "A", "refusals": [], "refusal_codes": [],
                             "warning_codes": [], "boot": {"grubenv": {"vars": v, "next_boot": {"slot": "A"}}}}},
         "storage": {"disks": [{"name": "nvme0n1", "partitions": parts}], "backup_sources": srcs}}
    for k, f in over.items():
        f(d)
    return d


LIVE_ENV = ["ORDER=A B", "A_OK=1", "A_TRY=0", "B_OK=0", "B_TRY=0", "MACHINE_ID=m1"]


@unittest.skipUnless(BASH, "needs bash")
class Layout(M.Base):
    def check(self, d, env=LIVE_ENV):
        f = self.t / "layout.json"
        f.write_text(json.dumps(d))
        args = " ".join("'%s'" % e for e in env)
        r = self.bash(zfuncs("layout_check") + f"layout_check {f} nvme0n1 sda A {args} || echo rc=$?")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_good(self):
        self.assertEqual(self.check(layout()), "")

    def test_problems(self):
        def refused(d):
            d["boot"]["zimaos"]["refusals"] = ["/dev/sda is another disk beside ZimaOS's"]
        out = self.check(layout(r=refused))
        self.assertIn("problem: bko-holt refuses: /dev/sda", out)
        self.assertIn("rc=1", out)

        def drive(d):
            d["storage"]["disks"].append({"name": "/dev/sda", "partitions": []})
        self.assertIn("problem: the layout names the backup drive sda", self.check(layout(d=drive)))

        out = self.check(layout(vars={"A_TRY": "1"}))
        self.assertIn("A_TRY is 1, not 0", out)
        self.assertIn("grubenv's A_TRY is 1 here and 0 in the live record", out)

        def live(d):
            d["boot"]["zimaos"]["live"] = True
        self.assertIn("isn't offline", self.check(layout(l=live)))

        def mounted(d):
            d["storage"]["backup_sources"][-1]["from"] = "/var/lib/casaos_data"
        self.assertIn("not p8 (/dev/nvme0n1p8) alone", self.check(layout(m=mounted)))

        def six(d):
            d["storage"]["disks"][0]["partitions"][6].pop("raw_partition")
            d["storage"]["backup_sources"].pop(6)
        self.assertIn("not p1-p7", self.check(layout(s=six)))

        def fallback(d):
            d["boot"]["zimaos"]["boot"]["grubenv"]["next_boot"]["fallback"] = True
        self.assertIn("is a fallback", self.check(layout(f=fallback)))

        def bios(d):
            d["firmware"]["mode"] = "bios"
        self.assertIn("not uefi", self.check(layout(b=bios)))
        self.assertIn("MACHINE_ID is m1 here and m2", self.check(layout(), LIVE_ENV[:-1] + ["MACHINE_ID=m2"]))

    def test_raw_sums_and_name(self):
        f = self.t / "layout.json"
        f.write_text(json.dumps(layout()))
        r = self.bash(zfuncs("raw_sums", "layout_name") + f"raw_sums {f}; layout_name {f}")
        lines = r.stdout.splitlines()
        self.assertEqual(lines[0], "raw p1 1024 " + "0" * 63 + "1")
        self.assertEqual(len([l for l in lines if l.startswith("raw ")]), 7)
        self.assertEqual(lines[-1], "zimaos-1.8.1")


def row(rel, mode="0o100644", size="5", mtime="1000", content="sha:a", xa="-"):
    extra = ["-", "-"] if mode.startswith("0o10") else []
    return "\t".join([rel, mode, "0", "0", size, mtime, content, xa] + extra)


@unittest.skipUnless(BASH, "needs bash")
class Exact(M.Base):
    BASE = [row("var", "0o40755", "60", "1"), row("var/lib", "0o40755", "60", "1"),
            row("var/lib/casaos_data", "0o40755", "4096", "50"), row("var/lib/casaos_data/a", size="5"),
            row("var/lib/casaos_data/d", "0o40700", "4096", "60")]

    def compare(self, new):
        a, b = self.t / "old.tsv", self.t / "new.tsv"
        a.write_text("\n".join(self.BASE) + "\n")
        b.write_text("\n".join(new) + "\n")
        r = self.bash(zfuncs("manifest_exact") + f"manifest_exact {a} {b} || echo rc=$?")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_same_but_the_log_and_the_scratch(self):
        new = [row("var", "0o40755", "80", "9"), row("var/lib", "0o40755", "80", "9"),
               row("var/lib/casaos_data", "0o40755", "4096", "99")] + self.BASE[3:] + [
            row("var/lib/casaos_data/.bko-holt", "0o40700", "60", "7"), row("var/lib/casaos_data/.bko-holt/load.log"),
            row("var/lib/casaos_data/s", "0o140777", "0", "1")]
        out = self.compare(new)
        self.assertNotIn("rc=1", out)
        self.assertIn("not compared: 2; differing: 0", out)

    def test_differences(self):
        new = self.BASE[:3] + [row("var/lib/casaos_data/a", mtime="1001"), row("var/lib/casaos_data/d", "0o40755", "4096", "60"),
                               row("var/lib/casaos_data/new")]
        out = self.compare(new)
        self.assertIn("rc=1", out)
        self.assertIn("changed var/lib/casaos_data/a: mtime 1000 -> 1001", out)
        self.assertIn("changed var/lib/casaos_data/d: mode 0o40700 -> 0o40755", out)
        self.assertIn("added var/lib/casaos_data/new", out)
        out = self.compare(self.BASE[:4])
        self.assertIn("gone var/lib/casaos_data/d", out)


@unittest.skipUnless(BASH, "needs bash")
class Entry(M.Base):
    def entry(self, nv):
        M.exe(self.bin / "efibootmgr", "#!/bin/sh\ncat <<'EOF'\n" + nv + "EOF\n")
        r = self.bash("ZIMAOS_LABEL=ZimaOS\ndisk_esps() { echo /dev/nvme0n1p1 1111aaaa-0000-0000-0000-000000000001; }\n"
                      + zfuncs("part", "zimaos_entry") + M.function(COMMON, "boot_entry_for")
                      + "zimaos_entry nvme0n1 || echo rc=$?")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_found(self):
        nv = ("BootCurrent: 0001\nBootOrder: 0003,0001\nBoot0001* debian\tHD(1,GPT,2222bbbb-0000-0000-0000-000000000002,0x800,0x1000)\n"
              "Boot0003* ZimaOS\tHD(1,GPT,1111AAAA-0000-0000-0000-000000000001,0x800,0x1000)/File(\\EFI\\BOOT\\BOOTX64.EFI)\n")
        self.assertEqual(self.entry(nv), "0003\n")

    def test_wrong_label(self):
        nv = "BootOrder: 0003\nBoot0003* casaos\tHD(1,GPT,1111aaaa-0000-0000-0000-000000000001,0x800,0x1000)\n"
        out = self.entry(nv)
        self.assertIn("isn't labelled ZimaOS", out)
        self.assertIn("rc=1", out)

    def test_none(self):
        self.assertIn("no boot entry names /dev/nvme0n1p1", self.entry("BootOrder: 0001\n"))

    def test_the_firmwares_own_entry_first(self):
        p1 = "\tHD(1,GPT,1111aaaa-0000-0000-0000-000000000001,0x800,0x1000)/File(\\EFI\\BOOT\\BOOTX64.EFI)\n"
        nv = "BootOrder: 0005,0003,0004\nBoot0003* ZimaOS" + p1 + "Boot0004* ZimaOS" + p1 + "Boot0005* UEFI OS" + p1
        self.assertEqual(self.entry(nv), "0003\n")
        # Out of BootOrder altogether, ZimaOS's is still the one.
        self.assertEqual(self.entry(nv.replace("0005,0003,0004", "0005")), "0003\n")
        # A ZimaOS entry of another disk's doesn't count.
        other = p1.replace("1111aaaa", "9999aaaa")
        out = self.entry("BootOrder: 0003,0005\nBoot0003* ZimaOS" + other + "Boot0005* UEFI OS" + p1)
        self.assertIn("Boot0005 names /dev/nvme0n1p1, but isn't labelled ZimaOS", out)
        self.assertIn("rc=1", out)


BOOTSTRAP = BS1.parent / "zimaos-bootstrap.sh"
USB = "devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host6/target6:0:0/6:0:0:0/block"
ATA = "devices/pci0000:00/0000:00:17.0/ata1/host0/target0:0:0/0:0:0:0/block"
SBIN = os.pathsep + "/usr/sbin" + os.pathsep + "/sbin"


def sbin(tool):
    return shutil.which(tool, path=os.environ["PATH"] + SBIN)


def bootstrap_text(call):
    """What CALL, one of zimaos-bootstrap.sh's functions, prints."""
    name = call.split()[0]
    r = subprocess.run([BASH, "-c", BOOTSTRAP_FUNCS[name] + call], capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
    return r.stdout


def bootstrap_function(name):
    # M.function ends at the first "}" line, which the helper's text has too.
    text = BOOTSTRAP.read_text()
    at = text.index(f"\n{name}() {{\n") + 1
    end = text.index("\nEOF\n", at) + 5 if name in ("hide_drive_rule", "hide_drive_dropin", "hide_drive_helper") else at
    return text[at:text.index("\n}\n", end - 1) + 3]


BOOTSTRAP_FUNCS = {n: bootstrap_function(n) for n in ("hide_drive_rule", "hide_drive_dropin", "hide_drive_helper", "hide_drive_lacks")} if BASH else {}


def sys_tree(root, disks):
    """/sys in ROOT: DISKS, {"sdb": (USB, [1, 2, 4])}, as sysfs has them."""
    (root / "class/block").mkdir(parents=True, exist_ok=True)
    (root / "block").mkdir(exist_ok=True)
    for disk, (where, parts) in disks.items():
        d = root / where / disk
        d.mkdir(parents=True)
        (root / "block" / disk).symlink_to(d)
        (root / "class/block" / disk).symlink_to(d)
        for n in parts:
            add_part(root, where, disk, n)


def add_part(root, where, disk, n):
    e = root / where / disk / f"{disk}{n}"
    e.mkdir()
    (e / "partition").write_text(f"{n}\n")
    (e / "start").write_text(f"{n * 1000}\n")
    (root / "class/block" / f"{disk}{n}").symlink_to(e)


@unittest.skipUnless(BASH, "needs bash")
class HideDrive(M.Base):
    """zimaos-bootstrap.sh's seed that hides the drive: the udev rule, the
    drop-ins and the helper both run."""

    def helper(self, *args, labels=None, busy=0, uptime="100.25 1.0", add_after=None, settle=0, bad_reads=0):
        """The helper's text over a fake /sys.  LABELS: node: its blkid
        answer (a label, or (exit, text)); BUSY: partx fails that often;
        BAD_READS: so does blkid on sdb4."""
        t = self.t
        if not (t / "sys").exists():
            sys_tree(t / "sys", {"sda": (ATA, [1, 8]), "sdb": (USB, [1, 2, 3, 4])})
        text = bootstrap_text("hide_drive_helper")
        for a, b in (("PATH=/usr/sbin:/usr/bin\n", f"PATH={self.bin}:{os.environ['PATH']}\n"), ("SYS=/sys ", f"SYS={t}/sys "),
                     ("UPTIME=/proc/uptime\n", f"UPTIME={t}/uptime\n"), ("SEEN=/run/bs1-drive-hidden ", f"SEEN={t}/hidden ")):
            self.assertEqual(text.count(a), 1, a)
            text = text.replace(a, b)
        (t / "uptime").write_text(uptime + "\n")
        (t / "busy").write_text(str(busy))
        (t / "bad").write_text(str(bad_reads))
        labels = {"sda8": "casaos-data", "sdb4": "bs1-g3", **(labels or {})}
        cases = "".join(f"/dev/{n}) " + (f"echo '{v[1]}' >&2; exit {v[0]}" if isinstance(v, tuple) else f"echo '{v}'") + " ;;\n"
                        for n, v in labels.items())
        # blkid -p as the real one: exit 2 and no word where it finds neither type.
        M.exe(self.bin / "blkid", f"""#!/bin/sh
echo "blkid $*" >>{t}/log
[ "$1 $2 $3 $4 $5 $6 $7" = "-p -n ext4,xfs -o value -s LABEL" ] || exit 4
b=$(cat {t}/bad)
if [ "$8" = /dev/sdb4 ] && [ "$b" -gt 0 ]; then echo $((b - 1)) >{t}/bad; echo "blkid: error: /dev/sdb4: Input/output error" >&2; exit 2; fi
case $8 in
{cases}*) exit 2 ;;
esac
""")
        M.exe(self.bin / "partx", f"""#!/bin/sh
echo "partx $*" >>{t}/log
[ "$1 $2" = "-d --nr" ] || exit 64
b=$(cat {t}/busy)
if [ "$b" -gt 0 ]; then echo $((b - 1)) >{t}/busy; echo "partx: $4: error deleting partition $3" >&2; exit 1; fi
d=${{4#/dev/}}
rm -rf "$(readlink -f {t}/sys/class/block/$d$3)" {t}/sys/class/block/$d$3
""")
        M.exe(self.bin / "udevadm", f'#!/bin/sh\necho "udevadm $*" >>{t}/log\nexit {settle}\n')
        M.exe(self.bin / "logger", f'#!/bin/sh\necho "logger $*" >>{t}/log\n')
        late = ""
        if add_after:
            e = t / "sys" / USB / "sdb/sdb4"
            late = (f'[ "$(grep -c "^sleep 1$" {t}/log)" != {add_after} ] || {{ mkdir {e}; echo 4 >{e}/partition; ln -s {e} {t}/sys/class/block/sdb4; }}\n')
        M.exe(self.bin / "sleep", f"""#!/bin/sh
echo "sleep $*" >>{t}/log
read -r u _ <{t}/uptime
echo "$((${{u%%.*}} + ${{1%%.*}})).5 1.0" >{t}/uptime
{late}""")
        (t / "log").write_text("")
        (t / "helper").write_text(text)
        return subprocess.run([BASH, str(t / "helper"), *args], capture_output=True, text=True, timeout=60)

    def did(self, word=""):
        return [l for l in (self.t / "log").read_text().splitlines() if l.startswith(word)]

    def there(self):
        return sorted(p.name for p in (self.t / "sys/class/block").iterdir())

    def test_event(self):
        r = self.helper("event", "sdb4")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.did("partx"), ["partx -d --nr 4 /dev/sdb"])
        self.assertEqual(self.there(), ["sda", "sda1", "sda8", "sdb", "sdb1", "sdb2", "sdb3"])
        self.assertEqual((self.t / "hidden").read_text(), "sdb4 partition 4 of sdb\n")
        self.assertIn("the kernel has forgotten sdb4", self.did("logger -t bs1-hide-drive")[0])
        # Gone already (the other way was first): nothing to do.
        r = self.helper("event", "sdb4")
        self.assertEqual((r.returncode, self.did("partx")), (0, []))
        self.assertEqual((self.t / "hidden").read_text().count("\n"), 1)

    def test_event_busy(self):
        # Open for a moment: tried again.
        r = self.helper("event", "sdb4", busy=3)
        self.assertEqual((r.returncode, len(self.did("partx")), self.did("sleep")), (0, 4, ["sleep 0.2"] * 3))
        add_part(self.t / "sys", USB, "sdb", 4)
        # Mounted: it gives up, says so, and leaves no mark of a removal.
        (self.t / "hidden").unlink()
        r = self.helper("event", "sdb4", busy=99)
        self.assertEqual((r.returncode, len(self.did("partx"))), (1, 25))
        self.assertIn("can't take sdb4, the backup drive, out of the kernel: it is open or mounted (partx: /dev/sdb: error deleting partition 4)", r.stdout)
        self.assertFalse((self.t / "hidden").exists())
        self.assertIn("sdb4", self.there())

    def test_start(self):
        r = self.helper("start")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.did()[0], "udevadm settle --timeout=20")
        self.assertEqual(self.did("partx"), ["partx -d --nr 4 /dev/sdb"])
        # The internal disk isn't even read; no wait, the drive being seen to.
        self.assertFalse([l for l in self.did("blkid") if "/dev/sda" in l])
        self.assertEqual(self.did("sleep"), [])
        # The rule had done it, and settle timed out: a pass even so.
        r = self.helper("start", uptime="9.0 1.0", settle=1)
        self.assertEqual((r.returncode, self.did("partx"), self.did("sleep")), (0, [], []))
        self.assertIn("settle timed out", r.stdout)

    def test_start_fails_closed(self):
        r = self.helper("start", busy=999)
        self.assertEqual(r.returncode, 1)
        self.assertIn("zimaos-local-storage doesn't start", r.stdout)
        # A USB partition that can't be read might be the drive.  blkid's
        # exit for a read error is "nothing found"'s, 2, but it says why.
        for bad in ((2, "blkid: error: /dev/sdb4: Input/output error"), (8, ""), (4, "usage")):
            r = self.helper("start", labels={"sdb4": bad})
            self.assertEqual(r.returncode, 1, bad)
            self.assertEqual((r.stdout.count("can't read sdb4"), self.did("sleep")), (5, ["sleep 1"] * 4))
            self.assertIn("zimaos-local-storage doesn't start", r.stdout)

    def test_start_survives_a_hiccup(self):
        # A failed start costs slot A its mark-good: a bad read or two, or a
        # partition busy for more than hide's own 5 s, is tried again.
        r = self.helper("start", bad_reads=4)
        self.assertEqual((r.returncode, r.stdout.count("can't read sdb4"), self.did("partx")), (0, 4, ["partx -d --nr 4 /dev/sdb"]), r.stdout)
        self.assertNotIn("doesn't start", r.stdout)
        self.assertNotIn("sdb4", self.there())
        add_part(self.t / "sys", USB, "sdb", 4)
        r = self.helper("start", busy=30)
        self.assertEqual((r.returncode, len(self.did("partx"))), (0, 31), r.stdout)
        self.assertNotIn("sdb4", self.there())

    def test_start_waits_for_a_late_stick(self):
        sys_tree(self.t / "sys", {"sda": (ATA, [1, 8]), "sdb": (USB, [1, 2, 3])})
        r = self.helper("start", uptime="8.0 1.0", add_after=3)
        self.assertEqual((r.returncode, self.did("partx"), self.did("sleep")), (0, ["partx -d --nr 4 /dev/sdb"], ["sleep 1"] * 3), r.stdout)
        # None at all: it goes on once the machine is up 30 s, at once later.
        (self.t / "hidden").unlink()
        r = self.helper("start", uptime="8.0 1.0")
        self.assertEqual((r.returncode, len(self.did("sleep"))), (0, 22))
        r = self.helper("start")
        self.assertEqual((r.returncode, self.did("sleep"), self.did("partx")), (0, [], []))

    def test_only_the_drive(self):
        # The stick's others, another label, and the label off USB stay.
        r = self.helper("start", labels={"sdb4": "mydata", "sdb3": "xbs1-g3", "sda8": "bs1-g3"})
        self.assertEqual((r.returncode, self.did("partx")), (0, []))

    def test_usage(self):
        for args in ((), ("stop",)):
            self.assertEqual(self.helper(*args).returncode, 2)

    def test_rule(self):
        text = bootstrap_text("hide_drive_rule")
        rules = [l for l in text.splitlines() if l and not l.startswith("#")]
        self.assertEqual(len(rules), 1)
        for want in ('ACTION!="remove"', 'SUBSYSTEM=="block"', 'ENV{DEVTYPE}=="partition"', 'SUBSYSTEMS=="usb"', 'ENV{ID_FS_LABEL}=="bs1-*"',
                     'OPTIONS+="nowatch"', 'ENV{UDISKS_IGNORE}="1"', 'ENV{SYSTEMD_READY}="0"', 'RUN+="/etc/backshot1/zimaos-hide-drive event %k"'):
            self.assertIn(want, rules[0].split(", "))
        # After the rule file that reads the label, before udisks's and systemd's.
        self.assertTrue("60-persistent-storage.rules" < "61-bs1-hide-drive.rules" < "80-udisks2.rules" < "99-systemd.rules")
        # Every testbed's drive that is the stick's own has such a label.
        for c in sorted(BS1.glob("*.conf")):
            conf = dict(l.split("=", 1) for l in c.read_text().splitlines() if l[:1].isupper() and "=" in l)
            if conf.get("BACKUP_FSTYPE") == "ext4":
                self.assertTrue(conf["BACKUP_LABEL"].startswith("bs1-"), c.name)
        udevadm = sbin("udevadm")
        if udevadm and "verify" in subprocess.run([udevadm, "--help"], capture_output=True, text=True).stdout:
            f = self.t / "61-bs1-hide-drive.rules"
            f.write_text(text)
            r = subprocess.run([udevadm, "verify", str(f)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_dropins(self):
        main = bootstrap_text("hide_drive_dropin zimaos-local-storage.service")
        first = bootstrap_text("hide_drive_dropin zimaos-local-storage-first.service")
        # direct: a failed start that is tried again doesn't fail zimaos.target.
        self.assertEqual(main, first + "TimeoutStartSec=120\nRestartMode=direct\n")
        self.assertTrue(first.endswith("[Service]\nExecStartPre=/etc/backshot1/zimaos-hide-drive start\n"))   # no "-": a failure counts

    def image(self):
        """An image with what the seed needs."""
        r = self.t / "lower"
        for f in ("usr/bin/bash", "usr/bin/cat", "usr/bin/readlink", "usr/bin/sleep", "usr/bin/logger", "usr/bin/udevadm", "usr/sbin/partx", "usr/sbin/blkid"):
            (r / f).parent.mkdir(parents=True, exist_ok=True)
            M.exe(r / f, "#!/bin/sh\n")
        for d in ("etc/udev/rules.d", "usr/lib/udev/rules.d", "etc/systemd/system", "usr/lib/systemd/system"):
            (r / d).mkdir(parents=True)
        (r / "usr/lib/udev/rules.d/60-persistent-storage.rules").write_text('KERNEL!="sr*", IMPORT{builtin}="blkid"\n')
        for u, a in (("", "-c /etc/casaos/local-storage.conf"), ("-first", "-init")):
            (r / f"usr/lib/systemd/system/zimaos-local-storage{u}.service").write_text(f"[Service]\nExecStart=/usr/bin/zimaos-local-storage {a}\n")
        return r

    def test_refused_images(self):
        def lacks(r):
            p = self.bash("set -euo pipefail\n" + BOOTSTRAP_FUNCS["hide_drive_lacks"] + f"x=$(hide_drive_lacks {r}); printf %s \"$x\"")
            self.assertEqual(p.returncode, 0, p.stderr)
            return p.stdout
        r = self.image()
        self.assertEqual(lacks(r), "")
        unit = "usr/lib/systemd/system/zimaos-local-storage.service"
        for change, why in ((lambda: (r / "usr/sbin/partx").unlink(), "no /usr/sbin/partx"),
                            (lambda: (r / "usr/sbin/blkid").chmod(0o644), "no /usr/sbin/blkid"),
                            (lambda: (r / "usr/lib/udev/rules.d/60-persistent-storage.rules").write_text("#\n"), "no 60-persistent-storage.rules that runs blkid"),
                            (lambda: (r / "etc/udev/rules.d/61-bs1-hide-drive.rules").write_text("#\n"), "a /etc/udev/rules.d/61-bs1-hide-drive.rules of its own"),
                            (lambda: (r / unit).write_text("[Service]\nExecStart=/usr/bin/other\n"), "another zimaos-local-storage.service than 1.8.1's"),
                            (lambda: (r / "usr/lib/systemd/system/zimaos-local-storage-first.service").unlink(), "another zimaos-local-storage-first.service"),
                            (lambda: (r / "etc/systemd/system/zimaos-local-storage.service.d").mkdir(), "a drop-in of its own for zimaos-local-storage.service"),
                            (lambda: (r / "etc/systemd/system/zimaos-local-storage.service").symlink_to("/bin/bash"), "a zimaos-local-storage.service in /etc")):
            shutil.rmtree(r)
            self.image()
            change()
            out = lacks(r)
            self.assertIn(why, out)
            self.assertEqual(out.count("\n"), 0, out)

    def test_in_the_bootstrap(self):
        text = BOOTSTRAP.read_text()
        self.assertIn('lacks=$(hide_drive_lacks "$W/lower")\n[[ -z $lacks ]] || die ', text)
        # The seeding itself, run: the four files, their modes, nothing empty.
        block = text[text.index('hide_drive_helper >"$W/hide-drive"'):text.index("bad=$(find ")]
        t = self.t
        for d in ("W", "U/backshot1", "U/systemd/system", "L/udev/rules.d"):
            (t / d).mkdir(parents=True)
        r = self.bash(f"set -euo pipefail\numask 022\nW={t}/W U={t}/U L={t}/L HOST=g3\ninstall() {{ local a=(); while (($#)); do case $1 in -o|-g) shift 2 ;; *) a+=(\"$1\"); shift ;; esac; done; command install \"${{a[@]}}\"; }}\n"
                      "mode() { echo 755; }\nhostname_dropin() { echo x; }\n" + "".join(BOOTSTRAP_FUNCS.values()) + block)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = {str(f.relative_to(t / "U")): (stat.S_IMODE(f.stat().st_mode), f.read_text()) for f in (t / "U").rglob("*") if f.is_file()}
        d = "systemd/system/zimaos-local-storage"
        for f, mode, fn in (("backshot1/zimaos-hide-drive", 0o755, "hide_drive_helper"), ("udev/rules.d/61-bs1-hide-drive.rules", 0o644, "hide_drive_rule"),
                            (f"{d}.service.d/50-bs1-hide-drive.conf", 0o644, "hide_drive_dropin zimaos-local-storage.service"),
                            (f"{d}-first.service.d/50-bs1-hide-drive.conf", 0o644, "hide_drive_dropin zimaos-local-storage-first.service")):
            self.assertEqual(got[f], (mode, bootstrap_text(fn)), f)
        # The setting that did nothing is gone.
        self.assertNotIn("local_storage_seed", text)
        self.assertNotIn('"$U/casaos', text)
        # What the runbook counts in the install's log.
        self.assertIn("grep -c hide-drive /run/bko-zimaos-run/install.log\"   # 5:", (BS1.parents[2] / "docs/design/zimaos.md").read_text())


@unittest.skipUnless(BASH, "needs bash")
class Guard(M.Base):
    """drive_guard: the drive is hidden from ZimaOS and not mounted, once its
    automounter has had its time.  T/mounts: findmnt's lines; T/age: the
    service's age, a line for each poll.  klog, dmesg: the kernel's log by
    each.  DEVS: the nodes the kernel has for the drive's label.  The stick is
    sdb, its own table's partition 4 the drive."""

    UUID = "275ad422-e7df-4e8c-a8f7-54ebd4523eae"
    OWN = "EXT4-fs (nvme0n1p8): mounted filesystem 1f r/w with ordered data mode. Quota mode: none."
    WAS = OWN + f"\nEXT4-fs (sdb4): mounted filesystem {UUID} r/w with ordered data mode. Quota mode: none.\nEXT4-fs (sdb4): unmounting filesystem {UUID}."
    HIDDEN = "the drive bs1-g3 is hidden: /dev/sdb4 is on the stick, not in the kernel; nothing has it mounted"
    TABLE = """label: gpt
label-id: 110E2F09-BA70-4CD8-820F-2573DB7327E0
device: /dev/sdb
unit: sectors
first-lba: 64
last-lba: 83886016
table-length: 248
sector-size: 512

/dev/sdb1 : start=          64, size=     1964056, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="ISO9660", attrs="RequiredPartition GUID:60"
/dev/sdb2 : start=     1964120, size=       10296, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="Appended2"
/dev/sdb3 : start=     1974416, size=      524288, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Appended3"
/dev/sdb4 : start=     2500608, size=    81383424, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="bs1"
"""

    def guard(self, mounts="", ages="90", busy="", devs="", live=False, wait=300, appear="", klog=OWN, dmesg="", switch="yes", stick="sdb",
              table=TABLE, label="bs1-g3", parts=(1, 2, 3), start4=None, mountinfo="22 1 8:3 / / ro - squashfs /dev/sda3 ro\n", devs_after=None,
              backup="bs1-g3", why="", internal="nvme0n1"):
        t = self.t
        (t / "mounts").write_text(mounts)
        (t / "ages").write_text(ages)
        (t / "uptime").write_text("1000.25 1.0\n")
        (t / "devs").write_text(devs + "\n" if devs else "")
        shutil.rmtree(t / "sys", ignore_errors=True)
        shutil.rmtree(t / "proc", ignore_errors=True)
        sys_tree(t / "sys", {"sdb": (USB, parts)})
        if start4:
            (t / "sys/block/sdb/sdb3/start").write_text(f"{start4}\n")
        if live:
            (t / "sys/fs/ext4" / Path(devs).name).mkdir(parents=True)
        for pid in ("1", "77"):
            (t / "proc" / pid).mkdir(parents=True)
            if mountinfo is not None:
                (t / "proc" / pid / "mountinfo").write_text(mountinfo)
        (t / "table").write_text(table)
        M.exe(self.bin / "sfdisk", f'#!/bin/sh\n[ "$*" = "--dump /dev/sdb" ] && [ -s {t}/table ] || exit 1\ncat {t}/table\n')
        # As the real one: the label at the drive's place on the disk, and
        # exit 2 elsewhere; LABEL= by what the kernel has.
        M.exe(self.bin / "blkid", f"""#!/bin/sh
case "$*" in
'-c /dev/null -o device -t LABEL={backup}') cat {t}/devs ;;
'-c /dev/null -o device -t LABEL=BACKOTTER') [ -z "{stick}{why}" ] || echo /dev/sdb3 ;;
"-p -n ext4,xfs -O $((2500608 * 512)) -S $((81383424 * 512)) -o export /dev/sdb")
    printf 'DEVNAME=/dev/sdb\\nLABEL={label}\\nUUID={self.UUID}\\nTYPE=ext4\\n' ;;
'-p -n ext4,xfs -O '*' -o export /dev/sdb') exit 2 ;;
*) exit 9 ;;
esac
""")
        M.exe(self.bin / "findmnt", f"#!/bin/sh\nfor a; do d=$a; done\ngrep \"^$d[ []\" {t}/mounts\n")
        M.exe(self.bin / "lsblk", "#!/bin/sh\nexit 9\n")
        M.exe(self.bin / "umount", f"""#!/bin/sh
echo "umount $*" >>{t}/umounts
[ "$1" != "{busy}" ] || exit 32
esc=$(printf '%s' "$1" | sed 's/ /\\\\\\\\x20/g')
grep -q " $esc " {t}/mounts || exit 32
sed -i.b "\\| $esc |d" {t}/mounts
""")
        M.exe(self.bin / "systemctl", f"""#!/bin/sh
a=$(head -n 1 {t}/ages)
case $1 in
is-active) [ "$a" != - ] && echo active || echo activating; [ "$a" != - ] ;;
show) echo $(( (1000 - a) * 1000000 )) ;;
esac
""")
        for tool, text in (("journalctl", klog), ("dmesg", dmesg)):
            (t / tool).write_text(text + "\n" if text else "")
            M.exe(self.bin / tool, f"#!/bin/sh\ncat {t}/{tool}\n")
        # Each wait: the next age, and perhaps a mount, or the nodes gone.
        M.exe(self.bin / "sleep", f"""#!/bin/sh
echo "sleep $*" >>{t}/sleeps
[ "$(wc -l <{t}/ages)" -lt 1 ] || sed -i.b 1d {t}/ages
[ -z "{appear}" ] || {{ printf '%s\\n' "{appear}" >>{t}/mounts; echo "{appear.split(' ')[0]}" >{t}/devs; }}
[ "{devs_after}" != "$(($(wc -l <{t}/sleeps)))" ] || : >{t}/devs    # BSD wc pads the count
""")
        # WHY: find_stick's word where there is a stick, and it stops.
        find = (f"disk={stick}" if stick and not why else f'die "{why or "no stick here: nothing is labelled BACKOTTER"}"')
        r = self.bash(f"set +e  # as bs1-common\nLOG=/dev/null STEP='the drive, on ZimaOS' BACKUP_LABEL={backup} DISK_SYS={t}/sys ZIMAOS_UPTIME={t}/uptime ZIMAOS_PROC={t}/proc "
                      f"ZIMAOS_STORAGE=zimaos-local-storage.service GUARD_AGE=60 GUARD_WAIT={wait} GUARD_SEEN={t}/seen STICK_SWITCH={switch}\n"
                      "say() { echo \"$*\"; }\ndie() { say \"01:02:03 STOPPED during \\\"$STEP\\\": $*\"; exit 1; }\n"
                      f"find_stick() {{ config=/dev/sdb3; {find}; }}\n"
                      + f"internal_disk() {{ echo {internal}; }}\n"
                      + zfuncs("drive_devs", "drive_mounts", "drive_live", "drive_is_sticks", "drive_on_disk", "drive_hidden", "drive_was_mounted", "storage_age", "drive_guard")
                      + "drive_guard; echo \"rc=$? state=$GUARD_STATE\"")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stderr, "")
        return r.stdout

    def lines(self, name):
        f = self.t / name
        return f.read_text().splitlines() if f.exists() else []

    def test_hidden(self):
        out = self.guard()
        self.assertIn(self.HIDDEN + " (2 mounts read), and this boot's log has no mount of it; zimaos-local-storage.service active for 90 s", out)
        self.assertIn("rc=0 state=hidden", out)
        self.assertEqual(self.lines("sleeps") + self.lines("umounts"), [])
        # Another partition's mount isn't the drive's, nor one named alike.
        self.assertIn("rc=0", self.guard(mountinfo="22 1 8:18 / /media/ESP rw - vfat /dev/sdb2 rw\n23 1 8:50 / /media/bs1-g30 rw - ext4 /dev/sdb40 rw\n"))
        # A testbed without the switch says the same.
        self.assertIn("rc=0 state=hidden", self.guard(switch=""))

    def test_not_shown_to_be_hidden(self):
        # Each piece of the evidence missing is a failure on g3 (and not the
        # kernel's word alone, which it has in all of these).
        for kw, why in ((dict(stick=""), "the stick: no stick here: nothing is labelled BACKOTTER"),
                        (dict(table=""), "can't read the partition table of the stick (/dev/sdb)"),
                        (dict(label="other"), "has no partition labelled bs1-g3 in its own table"),
                        (dict(table=self.TABLE.replace("/dev/sdb4 :", "#")), "has no partition labelled bs1-g3 in its own table"),
                        (dict(parts=(1, 2, 3, 4)), "the kernel has it, as /dev/sdb4"),
                        (dict(start4=2500608), "the kernel has it, as /dev/sdb3"),
                        (dict(mountinfo=None), "no process's mounts could be read"),
                        (dict(mountinfo=""), "no process's mounts could be read"),
                        (dict(mountinfo="30 1 8:20 / /DATA/.media/bs1-g3 rw - ext4 /dev/x rw\n"), "a mount of it is left: 30 1 8:20"),
                        (dict(mountinfo="30 1 8:20 / /mnt/a rw shared:1 - ext4 /dev/sdb4 rw\n"), "a mount of it is left: 30 1 8:20")):
            out = self.guard(wait=-60, **kw)
            self.assertIn("isn't shown to be hidden: ", out, kw)
            self.assertIn(why, out, kw)
            self.assertIn("rc=1 state=\n", out)
            self.assertNotIn("is hidden", out)

    def test_a_table_of_4k_sectors(self):
        table = self.TABLE.replace("sector-size: 512", "sector-size: 4096").replace("start=     2500608, size=    81383424", "start=      312576, size=    10172928")
        self.assertIn("rc=0 state=hidden", self.guard(table=table))

    def test_in_the_kernel(self):
        # g3: a failure, mounted or not, once the rule had its time.
        out = self.guard(devs="/dev/sdb4", parts=(1, 2, 3, 4))
        self.assertIn("isn't mounted, but ZimaOS's kernel has it (/dev/sdb4) and could mount it", out)
        self.assertIn("rc=1", out)
        self.assertEqual(len(self.lines("sleeps")), 3)
        # Not yet away when looked at, then hidden.
        (self.t / "sleeps").unlink()
        self.assertIn("rc=0 state=hidden", self.guard(devs="/dev/sdb4", devs_after=2))
        # The same on a100 and x13, whose drive is the stick's own too.
        out = self.guard(devs="/dev/sdb4", parts=(1, 2, 3, 4), switch="")
        self.assertIn("ZimaOS's kernel has it (/dev/sdb4) and could mount it", out)
        self.assertIn("rc=1 state=\n", out)
        # A separate drive, as mybig512 was: not mounted is enough.
        out = self.guard(devs="/dev/sdc1", switch="", backup="mybig512")
        self.assertIn("nothing has the drive (/dev/sdc1) mounted, zimaos-local-storage.service active for 90 s", out)
        self.assertIn("rc=0 state=visible", out)

    def test_the_automounter_gets_its_time(self):
        out = self.guard(ages="-\n-\n5\n59\n60\n")
        self.assertIn("rc=0", out)
        self.assertEqual(len(self.lines("sleeps")), 4)

    def test_a_late_mount(self):
        out = self.guard(ages="5\n7\n9\n", appear="/dev/sdb4 /media/bs1-g3 rw,relatime")
        self.assertIn("ZimaOS HAS THE DRIVE bs1-g3 MOUNTED", out)
        self.assertIn("rc=1", out)

    def test_mounted_is_a_failure_once_unmounted_too(self):
        for switch in ("yes", ""):
            (self.t / "seen").unlink(missing_ok=True)
            out = self.guard(devs="/dev/sdb4", switch=switch, mounts="/dev/sdb4 /DATA/.media/bs1-g3 rw\n/dev/sdb4 /media/bs1-g3 rw\n"
                                                                     "/dev/sdb4[/backshot1] /media/a\\x20b rw\n")
            for want in ("!!!!   /dev/sdb4 /media/bs1-g3 rw", "!!!!   /dev/sdb4 /DATA/.media/bs1-g3 rw", "!!!! unmounted /media/bs1-g3",
                         "!!!! unmounted /DATA/.media/bs1-g3", "!!!! unmounted /media/a b", "it is unmounted now", "rc=1"):
                self.assertIn(want, out)
            self.assertEqual(self.lines("mounts"), [])

    def test_still_mounted(self):
        out = self.guard(devs="/dev/sdb4", mounts="/dev/sdb4 /media/bs1-g3 rw\n", busy="/media/bs1-g3")
        self.assertIn("IT IS STILL MOUNTED, unmounting failed: /dev/sdb4 /media/bs1-g3 rw", out)
        self.assertIn("rc=1", out)
        # Plain umount alone: a lazy one would only hide it.
        self.assertEqual(set(self.lines("umounts")), {"umount /media/bs1-g3"})

    def test_mounted_in_another_namespace(self):
        out = self.guard(devs="/dev/sdb4", live=True)
        self.assertIn("in a mount namespace of its own", out)
        self.assertIn("rc=1", out)

    def test_no_automounter_is_no_answer(self):
        out = self.guard(ages="-", wait=-60)
        self.assertIn("whether ZimaOS mounts the drive isn't known", out)
        self.assertIn("journalctl -t bs1-hide-drive", out)
        self.assertIn("rc=1", out)

    def test_no_drive_here(self):
        out = self.guard(switch="", stick="")
        self.assertIn("the drive bs1-g3 isn't plugged in (the stick: no stick here: nothing is labelled BACKOTTER); no mount of it is left (2 mounts read)", out)
        self.assertIn("rc=0 state=absent", out)
        # A drive of its own may be away while the stick is there.
        self.assertIn("rc=0 state=absent", self.guard(switch="", backup="mybig512"))
        # But not once it was mounted in this boot.
        (self.t / "seen").write_text("")
        out = self.guard(switch="", stick="")
        self.assertIn("isn't here now, but: this boot has failed the guard already", out)
        self.assertIn("rc=1", out)

    def test_not_absent(self):
        # Without the switch: what can't be told isn't "not plugged in".
        for kw, why in ((dict(why="2 BackOtter sticks are plugged in"), "the stick: 2 BackOtter sticks"),
                        (dict(table=""), "can't read the partition table of the stick (/dev/sdb)"),
                        (dict(table="", backup="mybig512"), "can't read the partition table of the stick (/dev/sdb)"),
                        (dict(label="other"), "has no partition labelled bs1-g3 in its own table"),
                        (dict(parts=(1, 2, 3, 4)), "the kernel has it, as /dev/sdb4"),
                        (dict(stick="", mountinfo=""), "no process's mounts could be read")):
            out = self.guard(wait=-60, switch="", **kw)
            self.assertIn("isn't shown to be hidden: ", out, kw)
            self.assertIn(why, out, kw)
            self.assertIn("rc=1 state=\n", out, kw)

    def test_mounted_and_pulled(self):
        # ZimaOS mounted it, then the stick was pulled: the mount is left, in
        # whatever namespace, or only the kernel's log has it.
        for at in ("/media/bs1-g3", "/media/bs1-g3//deleted"):
            out = self.guard(switch="", stick="", mountinfo=f"30 1 8:20 / {at} rw - ext4 /dev/sdb4 rw\n")
            self.assertIn("ZimaOS had the drive bs1-g3 mounted: ", out)
            self.assertIn("a mount of it is left: 30 1 8:20", out)
            self.assertIn("rc=1 state=\n", out)
            # At once, and for the rest of the boot.
            self.assertEqual(self.lines("sleeps"), [])
            self.assertIn("rc=1", self.guard(switch="", stick=""))
            (self.t / "seen").unlink()
        for backup in ("bs1-g3", "mybig512"):
            out = self.guard(switch="", stick="", klog=self.WAS, backup=backup)
            self.assertIn("isn't here now, but: this boot's kernel had a USB drive's file system mounted, which may have been it: EXT4-fs (sdb4): mounted", out)
            self.assertIn("rc=1", out)
        # The internal SATA disk's own mounts are none of it; no log is no answer.
        sata = self.OWN.replace("nvme0n1p8", "sda8")
        self.assertIn("rc=0 state=absent", self.guard(switch="", stick="", klog=sata, internal="sda"))
        out = self.guard(switch="", stick="", klog="")
        self.assertIn("whether the drive was mounted isn't known", out)
        self.assertIn("rc=1", out)

    def test_the_boot_stays_failed(self):
        self.assertIn("rc=1", self.guard(devs="/dev/sdb4", mounts="/dev/sdb4 /media/bs1-g3 rw\n"))
        self.assertEqual(self.lines("mounts"), [])
        # Still in the kernel, or hidden since.
        for devs in ("/dev/sdb4", ""):
            out = self.guard(devs=devs)
            self.assertIn("isn't mounted now, but: this boot has failed the guard already", out)
            self.assertIn("rc=1", out)

    def test_a_mount_gone_before_the_first_look(self):
        for kw in (dict(klog=self.WAS), dict(dmesg="\n".join("[   12.3] " + l for l in self.WAS.splitlines())), dict(klog="", dmesg=self.WAS)):
            for devs in ("", "/dev/sdb4"):
                out = self.guard(devs=devs, **kw)
                self.assertIn("this boot's kernel had it mounted: ", out, kw)
                self.assertIn("rc=1", out)
        # Under another name (the stick was sdc then): by its UUID.
        self.assertIn("this boot's kernel had it mounted: EXT4-fs (sdc4)", self.guard(klog=self.WAS.replace("sdb4", "sdc4")))
        # Another partition's is none of it.
        self.assertIn("rc=0", self.guard(klog=self.WAS.replace("sdb4", "sdb40").replace(self.UUID, "2e")))

    def test_a_missing_tool_is_no_answer(self):
        # Without blkid no stick is found, which passed as "not plugged in".
        for tool in ("blkid", "lsblk", "sfdisk"):
            r = self.bash(f"""set +e
PATH={self.bin} LOG=/dev/null BACKUP_LABEL=bs1-x13 GUARD_AGE=60 GUARD_WAIT=0
blkid() {{ :; }}; lsblk() {{ :; }}; sfdisk() {{ :; }}; unset -f {tool}
say() {{ echo "$*"; }}
""" + zfuncs("drive_guard") + "drive_guard; echo rc=$?")
            self.assertEqual(r.stdout, f"!!!! no {tool} here: whether ZimaOS has the drive bs1-x13 isn't known\nrc=1\n", r.stderr)

    def test_no_kernel_log_is_no_answer(self):
        for klog in ("", "Linux version 6.12"):
            out = self.guard(klog=klog)
            self.assertIn("whether the drive was mounted isn't known", out)
            self.assertIn("rc=1", out)

    def test_in_the_words(self):
        text = Z.read_text()
        live = text.split("\nword_live() {", 1)[1].split("\n}\n", 1)[0]
        # Before the long wait, and again just before the record is whole.
        self.assertLess(live.index("drive_guard || die"), live.index("mark_good_wait"))
        self.assertLess(live.index('echo "LIVE drive $GUARD_STATE"'), live.rindex("drive_guard || die"))
        self.assertLess(live.rindex("drive_guard || die"), live.index('echo "LIVE result OK"'))
        boot = text.split("\nword_boot_check() {", 1)[1].split("\n}\n", 1)[0]
        self.assertIn("mounted\" drive_guard\n", boot)
        self.assertNotIn("USBAutoMount", text)

    @unittest.skipUnless(sbin("sfdisk") and sbin("blkid") and sbin("mkfs.ext4"), "no sfdisk, blkid or mkfs.ext4")
    def test_on_disk_by_the_real_tools(self):
        # A disk image, its partition 4 the drive, by the real sfdisk and
        # blkid: only the disk's name is changed on the way.
        img = self.t / "d.raw"
        for label, good in (("bs1-g3", True), ("bs1-g3x", False)):
            img.unlink(missing_ok=True)
            with open(img, "wb") as f:
                f.truncate(64 << 20)
            subprocess.run([sbin("sfdisk"), "-q", str(img)], input="label: gpt\nsize=8M\nsize=8M\nsize=8M\nname=bs1\n", text=True, check=True, timeout=60)
            subprocess.run([sbin("mkfs.ext4"), "-q", "-F", "-L", label, "-U", self.UUID, "-E", f"offset={25 << 20}", str(img), "30M"], check=True, timeout=60,
                           capture_output=True)
            before = hashlib.sha256(img.read_bytes()).hexdigest()
            M.exe(self.bin / "sfdisk", f"""#!/bin/sh
[ "$*" = "--dump /dev/sdb" ] || exit 9
{sbin('sfdisk')} --dump {img} | sed 's|^{img}|/dev/sdb|'
""")
            M.exe(self.bin / "blkid", f"""#!{BASH}
[ "${{@: -1}}" = /dev/sdb ] || exit 9
exec {sbin('blkid')} "${{@:1:$#-1}}" {img}
""")
            r = self.bash("set +e\nBACKUP_LABEL=bs1-g3\n" + zfuncs("drive_on_disk") + "drive_on_disk sdb; echo rc=$?")
            self.assertEqual(r.stdout, (f"4 {(25 << 20) // 512} {self.UUID}\n" if good else "") + "rc=0\n", r.stderr)
            self.assertEqual(hashlib.sha256(img.read_bytes()).hexdigest(), before)


@unittest.skipUnless(BASH, "needs bash")
class NetRepo(M.Base):
    """backup with bs1.conf's BACKUP_REPO, against test_bs1_netrepo's fake
    REST server (which has a repository at /bs1/have)."""

    def setUp(self):
        super().setUp()
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), N.Handler)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.server_close)
        self.addCleanup(srv.shutdown)
        self.url = f"rest:http://bs1@127.0.0.1:{srv.server_address[1]}/bs1"
        self.pw = self.t / "rest-password"
        self.pw.write_text(N.PW)

    def repo(self, body, repo, run=RUN):
        (self.t / run).mkdir(exist_ok=True)
        return self.bash(f"set +e  # as bs1-common\nBACKUP_REPO={repo} REST_PASSWORD={self.pw} RUN={self.t}/{run} HERE=/h BIN=/h/bin\n"
                         'say() { echo "say $*"; }\ndie() { echo "DIE $*"; exit 1; }\n' + N.var(N.COMMON, "REST_CHECK_PY")
                         + N.bash_functions(N.COMMON, "py_out", "repo_of", "repo_new", "archiver_for", "backup_repo_check", "rest_check", "rustic_in")
                         + zfuncs("zimaos_need", "zimaos_server", "zimaos_repo_url") + body)

    def test_the_url_is_written(self):
        r = self.repo('zimaos_server; zimaos_repo_url; rustic_in "$RUN"; echo "${RUSTIC[*]}"', self.url)
        self.assertEqual((self.t / RUN / "repo-url").read_text(), f"{self.url}/{RUN}\n", r.stdout + r.stderr)
        self.assertIn("the REST server answers and takes the login", r.stdout)
        self.assertIn(f"/h/bs1-rustic -r {self.url}/{RUN} --password-file", r.stdout)
        self.assertNotIn(N.PW, r.stdout + r.stderr)

    def test_a_repository_there_already(self):
        r = self.repo("zimaos_repo_url; echo init", self.url, run="have")
        self.assertEqual((r.returncode, r.stdout), (1, f"DIE the REST server has a repository at {self.url}/have already\n"))
        self.assertFalse((self.t / "have" / "repo-url").exists())

    def test_a_refused_login(self):
        self.pw.write_text("wrong")
        for f in ("zimaos_server", "zimaos_repo_url"):
            r = self.repo(f"{f}; echo init", self.url)
            self.assertEqual(r.returncode, 1)
            self.assertRegex(r.stdout, r"^DIE the REST server at .* refused the login of bs1")
            self.assertNotIn("init", r.stdout)
        self.assertFalse((self.t / RUN / "repo-url").exists())

    def test_on_the_drive_as_before(self):
        r = self.repo('zimaos_server; zimaos_repo_url; rustic_in "$RUN"; echo "${RUSTIC[*]}"; zimaos_need 100 7', "")
        self.assertEqual(r.stdout.splitlines(),
                         [f"/h/bin/rustic-bko -r {self.t}/{RUN}/repo --password-file {self.t}/{RUN}/repo-password --no-progress --no-cache",
                          "207 p8's files, and p1-p7 twice: staged, then in the repository"], r.stderr)
        self.assertFalse((self.t / RUN / "repo-url").exists())

    def test_the_room(self):
        self.assertEqual(self.repo("zimaos_need 100 7", self.url).stdout, "100 p1-p7, staged; the repository is on the network\n")

    def test_order(self):
        backup = Z.read_text().split("\nword_backup() {", 1)[1].split("\n}\n", 1)[0]
        # The server first, for --preflight too, before anything is made.
        self.assertLess(backup.index("zimaos_server"), backup.index("if [[ $pre == --preflight ]]"))
        self.assertLess(backup.index("zimaos_server"), backup.index("mktemp"))
        order = [backup.index(x) for x in ("zimaos_repo_url\n", 'rustic_in "$RUN"\n', "BK_RUN=$RUN\n", '"${RUSTIC[@]}" init')]
        self.assertEqual(order, sorted(order))
        self.assertNotIn("bs1-zimaos has no network repositories", Z.read_text() + DRIVER.read_text())


@unittest.skipUnless(BASH, "needs bash")
class HasDisk(M.Base):
    """has_disk's command, run here on a made-up /sys: a SATA disk lsblk has
    no serial for is known by its own (SCSI page 0x80), and nothing else is."""

    SERIAL = "TTSMA259LX00914"

    def disk(self, name, page=None, vendor="ATA     ", lsblk=""):
        d = self.t / "sys/block" / name / "device"
        d.mkdir(parents=True)
        (d / "vendor").write_text(vendor + "\n")
        if page is not None:
            (d / "vpd_pg80").write_bytes(b"\0\x80\0" + bytes([len(page)]) + page)
        with open(self.t / "serials", "a") as f:
            f.write(f"/dev/{name} {lsblk}\n")

    def has(self, shell=None):
        M.exe(self.bin / "lsblk", f"""#!/bin/sh
[ "$1 $2" = "-dno SERIAL" ] || exit 9
if [ -n "$3" ]; then sed -n "s|^$3 ||p" {self.t}/serials; else sed 's|^[^ ]* ||' {self.t}/serials; fi
""")
        sh = shutil.which("dash") or "sh"
        fn = M.function(DRIVER, "has_disk").replace("/sys/block", f"{self.t}/sys/block")
        r = self.bash(f"BSD='' INTERNAL_SERIAL={self.SERIAL}\non_host() {{ {sh} -c \"$1\"; }}\n" + fn + "has_disk host && echo rc=0 || echo rc=$?")
        self.assertEqual(r.stderr, "")
        shutil.rmtree(self.t / "sys")
        (self.t / "serials").unlink()
        return r.stdout

    def test_lsblk_has_it(self):
        self.disk("sda", lsblk=self.SERIAL)
        self.assertEqual(self.has(), "rc=0\n")

    def test_the_fallback(self):
        for page in (self.SERIAL.encode().rjust(20), self.SERIAL.encode().ljust(20)):
            self.disk("sdb", b"FC012A3B5455B", "SanDisk ", "FC012A3B5455B")
            self.disk("sda", page)
            self.assertEqual(self.has(), "rc=0\n", page)

    def test_never_another_disk(self):
        s = self.SERIAL.encode()
        for kw in (dict(page=s + b"1"), dict(page=b"X" + s), dict(page=s[:-1]), dict(page=s.lower()), dict(page=s + b"\0"),
                   dict(page=b"X\n" + s), dict(page=b""), dict(page=None),
                   # A USB bridge's number isn't the disk's; nor is the page
                   # asked where lsblk has a serial.
                   dict(page=s, vendor="JMicron "), dict(page=s, lsblk="OTHER")):
            self.disk("sda", **kw)
            self.assertEqual(self.has(), "rc=96\n", kw)

    def internal(self, body="internal_disk"):
        """bs1-common's, on the same made-up /sys."""
        M.exe(self.bin / "lsblk", f"""#!/bin/sh
case "$1 $2" in
"-dnro NAME,SERIAL") sed 's|^/dev/||' {self.t}/serials ;;
"-dno SERIAL") sed -n "s|^$3 ||p" {self.t}/serials ;;
*) exit 9 ;;
esac
""")
        fn = M.function(COMMON, "internal_disk").replace("/sys/block", f"{self.t}/sys/block")
        r = self.bash(f"set +e  # as bs1-common\nINTERNAL_SERIAL={self.SERIAL}\n" + fn + body + "; echo rc=$?")
        self.assertEqual(r.stderr, "")
        shutil.rmtree(self.t / "sys")
        (self.t / "serials").unlink()
        return r.stdout

    def test_internal_disk(self):
        s = self.SERIAL.encode()
        self.disk("sda", s.rjust(20), lsblk=self.SERIAL)
        self.assertEqual(self.internal(), "sda\nrc=0\n")
        for page in (s.rjust(20), s.ljust(20)):
            self.disk("sda", b"FC012A3B5455B", "SanDisk ")
            self.disk("sdb", page)
            self.disk("sdc", b"OTHER")
            self.assertEqual(self.internal(), "sdb\nrc=0\n", page)
        for kw in (dict(page=s + b"1"), dict(page=s[:-1]), dict(page=s + b"\0"), dict(page=b"X\n" + s), dict(page=b""), dict(page=None),
                   dict(page=s, vendor="JMicron "), dict(page=s, lsblk="OTHER")):
            self.disk("sda", **kw)
            self.assertEqual(self.internal(), "rc=1\n", kw)
        # Two of them: no single disk.
        self.disk("sda", s)
        self.disk("sdb", s)
        self.assertEqual(self.internal(), "rc=1\n")


GPT_FIELDS = ("Partition GUID code", "Partition unique GUID", "First sector", "Last sector", "Partition name")
DISK_GUID = "8D0C1E2F-0000-4000-8000-00000000AB12"


def whole_facts(**drop):
    """A whole zimaos.txt's disk lines (as disk_facts and raw_sums write
    them); each KEY=PREFIX of DROP drops the lines starting with PREFIX,
    KEY=(PREFIX, LINE) puts LINE in their place."""
    lines = ["format 1", "disk nvme0n1"]
    for i in range(1, 9):
        lines += [f"gpt p{i} Partition GUID code: 0FC63DAF-8483-4772-8E79-3D69D8477DE4",
                  f"gpt p{i} Partition unique GUID: {i:08X}-0000-4000-8000-000000000000",
                  f"gpt p{i} First sector: {i * 2048}", f"gpt p{i} Last sector: {i * 2048 + 2047}",
                  f"gpt p{i} Partition name: 'casaos-{i}'"]
    lines += [f"diskguid {DISK_GUID}", "fat uuid 5A49-4D41", "fat label casaos-boot",
              "fs p7 UUID=7777", "fs p7 TYPE=ext4", "fs p8 UUID=8888", "fs p8 LABEL=casaos-data", "fs p8 TYPE=ext4",
              "ext4 p8 features dir_index extent has_journal",
              "grubenv ORDER=A B", "grubenv A_OK=1", "grubenv A_TRY=0", "grubenv B_OK=0", "grubenv B_TRY=0",
              "grubenv MACHINE_ID=abc"]
    lines += [f"raw p{n} {n * 1024} {n:064x}" for n in range(1, 8)]
    for v in drop.values():
        pre, new = (v, None) if isinstance(v, str) else v
        at = [i for i, l in enumerate(lines) if l.startswith(pre)]
        assert at, pre
        lines = [l for l in lines if not l.startswith(pre)]
        if new is not None:
            lines.insert(at[0], new)
    return "\n".join(lines) + "\n"


@unittest.skipUnless(BASH, "needs bash")
class Facts(M.Base):
    """disk_facts' lines, and zimaos_facts_missing: the vacuous compares
    (an unread grubenv, empty FAT values) now fail."""

    PRE = "ZIMAOS_KEYS='ORDER A_OK A_TRY B_OK B_TRY MACHINE_ID'\nZIMAOS_GPT_FIELDS=('Partition GUID code' 'Partition unique GUID' 'First sector' 'Last sector' 'Partition name')\n"

    def missing(self, text):
        f = self.t / "zimaos.txt"
        f.write_text(text)
        r = self.bash(self.PRE + zfuncs("zimaos_facts_missing") + f"zimaos_facts_missing {f}")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def same(self, prefix, a, b):
        fa, fb = self.t / "a.txt", self.t / "b.txt"
        fa.write_text(a)
        fb.write_text(b)
        r = self.bash(f"LOG={self.t}/log\n" + zfuncs("same_lines") + f"same_lines {prefix} {fa} {fb} && echo same || echo differ")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()[-1]

    def test_whole(self):
        self.assertEqual(self.missing(whole_facts()), [])

    def test_missing_each(self):
        for drop, want in ((dict(a="gpt p8 Partition name"), "39 gpt lines, not 40"),
                           (dict(a="gpt p3 First sector"), 'no gpt p3 "First sector"'),
                           (dict(a="diskguid"), "no GPT disk GUID"),
                           (dict(a=("diskguid", "diskguid ")), "no GPT disk GUID"),
                           (dict(a="grubenv B_TRY"), "grubenv has no B_TRY"),
                           (dict(a=("grubenv MACHINE_ID", "grubenv MACHINE_ID=")), "grubenv's MACHINE_ID is empty"),
                           (dict(a="fs p7 UUID"), "no UUID of p7"),
                           (dict(a="fs p8 TYPE"), "no TYPE of p8"),
                           (dict(a=("ext4 p8", "ext4 p8 features ")), "no ext4 features of p8"),
                           (dict(a="raw p7"), "no raw p7 with a size and a SHA-256"),
                           (dict(a=("raw p2", "raw p2 2048 -")), "no raw p2 with a size and a SHA-256"),
                           (dict(a=("raw p2", "raw p2 None " + "0" * 64)), "no raw p2 with a size and a SHA-256")):
            out = self.missing(whole_facts(**drop))
            self.assertTrue(any(want in l for l in out), (drop, out))

    def test_vacuous_grubenv_now_fails(self):
        # Both sides unread: the compare had passed on "grubenv unread".
        unread = whole_facts(a=("grubenv ORDER", "nogrubenv: p1 didn't mount"), b="grubenv A_OK", c="grubenv A_TRY",
                             d="grubenv B_OK", e="grubenv B_TRY", f="grubenv MACHINE_ID")
        self.assertEqual(self.same("grubenv", unread, unread), "differ")
        out = self.missing(unread)
        self.assertIn("grubenv unread: p1 didn't mount", out)
        self.assertIn("grubenv has no MACHINE_ID", out)
        # One side unread.
        self.assertEqual(self.same("grubenv", whole_facts(), unread), "differ")
        self.assertEqual(self.same("grubenv", whole_facts(), whole_facts()), "same")

    def test_vacuous_fat_now_fails(self):
        empty = whole_facts(a=("fat uuid", "fat uuid "), b=("fat label", "fat label "))
        out = self.missing(empty)
        self.assertIn("p1's FAT uuid is empty", out)
        self.assertIn("p1's FAT label is empty", out)

    def test_identity_compares(self):
        other = whole_facts(a=("fs p8 UUID", "fs p8 UUID=9999"))
        self.assertEqual(self.same("fs", whole_facts(), other), "differ")
        self.assertEqual(self.same("diskguid", whole_facts(), whole_facts(a=("diskguid", "diskguid " + DISK_GUID.replace("AB12", "AB13")))), "differ")
        self.assertEqual(self.same("ext4", whole_facts(), whole_facts(a=("ext4 p8", "ext4 p8 features dir_index extent")), ), "differ")
        self.assertEqual(self.same("gpt", whole_facts(), whole_facts()), "same")

    def disk_facts(self, mount_ok=True):
        M.exe(self.bin / "sgdisk", r"""#!/bin/sh
case $1 in
-p) echo "Disk /dev/nvme0n1: 1000 sectors"; echo "Disk identifier (GUID): 8D0C1E2F-0000-4000-8000-00000000AB12" ;;
-i) n=$2
cat <<EOF
Partition GUID code: 0FC63DAF-8483-4772-8E79-3D69D8477DE4 (Linux filesystem)
Partition unique GUID: 0000000$n-0000-4000-8000-000000000000
First sector: $((n * 2048)) (at 1.0 MiB)
Last sector: $((n * 2048 + 2047)) (at 2.0 MiB)
Partition size: 2048 sectors (1.0 MiB)
Attribute flags: 0000000000000000
Partition name: 'casaos-$n'
EOF
;;
esac
""")
        M.exe(self.bin / "blkid", r"""#!/bin/sh
for a; do d=$a; done
case "$*" in
*"-s UUID"*) echo 5A49-4D41 ;;
*"-s LABEL"*) echo casaos-boot ;;
*export*) printf 'DEVNAME=%s\nUUID=%s-uuid\nBLOCK_SIZE=4096\nTYPE=ext4\nPART_ENTRY_NAME=x\n' "$d" "${d##*p}"; [ "${d##*p}" != 8 ] || echo LABEL=casaos-data ;;
esac
""")
        M.exe(self.bin / "dumpe2fs", "#!/bin/sh\necho 'dumpe2fs 1.47'\necho 'Filesystem features:      has_journal ext_attr needs_recovery extent orphan_present dir_index'\n")
        M.exe(self.bin / "mount", "#!/bin/sh\n" + ("for a; do d=$a; done\nmkdir -p \"$d/EFI/BOOT\"\nprintf 'MACHINE_ID=abc\\nORDER=A B\\nA_OK=1\\nA_TRY=0\\nB_OK=0\\nB_TRY=0\\n' >\"$d/EFI/BOOT/grubenv\"\n" if mount_ok else "exit 32\n"))
        M.exe(self.bin / "umount", "#!/bin/sh\nfor a; do d=$a; done\nrm -rf \"$d/EFI\"\n")
        out = self.t / "facts.txt"
        r = self.bash(f"SYS_RUN={self.t}\n" + self.PRE + zfuncs("part", "grubenv_keys", "disk_facts") + f"disk_facts nvme0n1 {out}")
        self.assertEqual(r.returncode, 0, r.stderr)
        return out.read_text()

    def test_disk_facts(self):
        text = self.disk_facts()
        lines = text.splitlines()
        self.assertEqual(len([l for l in lines if l.startswith("gpt ")]), 40)
        self.assertIn("gpt p3 First sector: 6144", lines)
        self.assertIn("gpt p8 Partition name: 'casaos-8'", lines)
        self.assertIn(f"diskguid {DISK_GUID}", lines)
        self.assertIn("fat uuid 5A49-4D41", lines)
        self.assertIn("fat label casaos-boot", lines)
        self.assertEqual([l for l in lines if l.startswith("fs ")],
                         ["fs p7 UUID=7-uuid", "fs p7 TYPE=ext4", "fs p8 UUID=8-uuid", "fs p8 TYPE=ext4", "fs p8 LABEL=casaos-data"])
        self.assertIn("ext4 p8 features dir_index ext_attr extent has_journal", lines)
        self.assertIn("grubenv MACHINE_ID=abc", lines)
        # With raw_sums' lines it is whole.
        self.assertEqual(self.missing(text + "".join(f"raw p{n} {n} {n:064x}\n" for n in range(1, 8))), [])

    def test_disk_facts_p1_unmountable(self):
        text = self.disk_facts(mount_ok=False)
        self.assertIn("nogrubenv: p1 didn't mount", text.splitlines())
        self.assertNotIn("grubenv ", text)


@unittest.skipUnless(BASH, "needs bash")
class Stops(M.Base):
    """backup's half-made repo, verify-disk's RESULT on a stop."""

    def backup_exit(self, run, phase1=False, link=False):
        runs = self.t / "runs"
        (runs / RUN).mkdir(parents=True, exist_ok=True)
        d = Path(run)
        if link:
            (self.t / "elsewhere").mkdir()
            (d / "repo").symlink_to(self.t / "elsewhere")
        else:
            (d / "repo" / "data").mkdir(parents=True)
        if phase1:
            (d / "PHASE1_OK").write_text("x\n")
        r = self.bash(f"RUNS={runs} BK_RUN={run}\nrawpart_unstage() {{ echo unstage; }}\ndrop_tree() {{ echo drop; }}\nsay() {{ echo \"say $*\"; }}\n"
                      + zfuncs("backup_exit") + "backup_exit")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_repo_removed_before_phase1_ok(self):
        run = self.t / "runs" / RUN
        out = self.backup_exit(str(run))
        self.assertIn("removed", out)
        self.assertFalse((run / "repo").exists())
        self.assertTrue(run.is_dir())

    def test_repo_kept(self):
        run = self.t / "runs" / RUN
        self.backup_exit(str(run), phase1=True)
        self.assertTrue((run / "repo" / "data").is_dir())
        # Not under RUNS, or not a zimaos run: never removed.
        other = self.t / "other" / RUN
        other.mkdir(parents=True)
        self.backup_exit(str(other))
        self.assertTrue((other / "repo").is_dir())
        deb = self.t / "runs" / "debian-13-20261213-010203"
        deb.mkdir(parents=True)
        self.backup_exit(str(deb))
        self.assertTrue((deb / "repo").is_dir())

    def test_repo_symlink_kept(self):
        run = self.t / "runs" / RUN
        run.mkdir(parents=True)
        self.backup_exit(str(run), link=True)
        self.assertTrue((run / "repo").is_symlink())

    def test_network_repo_is_only_named(self):
        run = self.t / "runs" / RUN
        run.mkdir(parents=True)
        (run / "repo-url").write_text(f"rest:http://bs1@h/bs1/{RUN}\n")
        out = self.backup_exit(str(run))
        self.assertIn(f"stays there: rest:http://bs1@h/bs1/{RUN}", out)
        self.assertTrue((run / "repo" / "data").is_dir(), "nothing deleted")
        fn = M.function(Z, "backup_exit")
        self.assertNotRegex(fn, "RUSTIC|curl|DELETE")

    def test_no_run_yet(self):
        r = self.bash("RUNS=/nonexistent BK_RUN=\nrawpart_unstage() { :; }\ndrop_tree() { :; }\n" + zfuncs("backup_exit") + "backup_exit && echo ok")
        self.assertEqual(r.stdout, "ok\n", r.stderr)

    def stop(self, body):
        att = self.t / "attempt"
        att.mkdir()
        r = subprocess.run([BASH, "-c", f"STEP=starting LOG=/dev/null VD_ATTEMPT='' VD_DONE='' DIE_WHY=''\nsay() {{ echo \"$*\"; }}\ndrop_tree() {{ :; }}\n"
                            + zfuncs("die", "verify_disk_exit") + f"VD_ATTEMPT={att}\ntrap 'verify_disk_exit $?' EXIT\n" + body],
                           capture_output=True, text=True, timeout=30)
        res = att / "RESULT"
        return r, (res.read_text() if res.exists() else None)

    def test_die_writes_result(self):
        r, res = self.stop('STEP="p8\'s files against the baseline\'s manifest"\ndie "this failed: bs1-manifest"\n')
        self.assertEqual(r.returncode, 1)
        self.assertEqual(res, "FAIL: verify-disk stopped during \"p8's files against the baseline's manifest\": this failed: bs1-manifest\n")

    def test_other_exit_writes_result(self):
        _, res = self.stop("STEP=x\nexit 3\n")
        self.assertEqual(res, 'FAIL: verify-disk stopped during "x": exit 3\n')

    def test_verdict_keeps_result(self):
        _, res = self.stop("VD_DONE=1\nexit 0\n")
        self.assertIsNone(res)

    def test_order_in_the_words(self):
        text = Z.read_text()
        backup = text.split("\nword_backup() {", 1)[1].split("\n}\n", 1)[0]
        after_pre = backup.split("PREFLIGHT OK", 1)[1]
        # The dump is checked before the run dir is made.
        self.assertLess(after_pre.index("layout_check"), after_pre.index('mkdir "$RUN"'))
        # zimaos.txt whole before anything is staged; BK_RUN before init.
        self.assertLess(after_pre.index('zimaos_facts_missing "$B/zimaos.txt"'), after_pre.index("rawpart_stage"))
        self.assertLess(after_pre.index("BK_RUN=$RUN"), after_pre.index("init"))
        vd = text.split("\nword_verify_disk() {", 1)[1].split("\n}\n", 1)[0]
        self.assertLess(vd.index("VD_ATTEMPT=$ATTEMPT"), vd.index("disk=$(internal_disk)"))
        for want in ('zimaos_facts_missing "$F"', "same_lines diskguid", "same_lines fs", "same_lines ext4", "same_lines fat",
                     "same_lines grubenv", "same_lines gpt", "same_lines raw"):
            self.assertIn(want, vd)
        self.assertLess(vd.index("VD_DONE=1"), vd.index('echo "FAIL: verify-disk, $fails checks"'))


# The fake ssh: logs "WHO COMMAND" (short forms for the long ones) and plays
# ZimaOS (host) and the stick (rescue).  With T/restarts (Restarts below) each
# restart takes one side down and brings the other up.
SSH = r"""#!/bin/sh
for a; do l=$a; done
printf '%s\n' "$l" >>"$T/cmds"
w=; for a; do case $a in root@*) w=host ;; backotter@*) w=rescue ;; esac; done
if [ -e "$T/restarts" ]; then
    [ ! -e "$T/$w-down" ] || exit 255
    # The stick's sshd dropping this controller for a while.
    if [ "$w" = rescue ] && [ -s "$T/drops" ]; then sed -i.b 1d "$T/drops"; echo "rescue dropped" >>"$T/log"; exit 255; fi
    case $l in
    *'bs1-zimaos" '*|*"bs1-zimaos' "*) ! (: >&9) 2>/dev/null || echo "$w has the lock's fd 9" >>"$T/log" ;;
    esac
    case $l in
    *'lsblk -dno SERIAL | grep -qx'*) [ ! -e "$T/penalty" ] || mv "$T/penalty" "$T/drops" ;;
    *bs1-to-stick*) touch "$T/host-down"; rm -f "$T/rescue-down" ;;
    *'bs1-stick-switch" internal'*) cat >/dev/null; echo "$w switch internal" >>"$T/log"; exit "${FAKE_SWITCH_RC:-0}" ;;
    *'bash -s') cat >/dev/null; echo "$w info" >>"$T/log"; printf 'zimaos yes\noffline True\nfirmware uefi\n'; exit 0 ;;
    *bs1-restore*--plan-only*) echo "$w plan" >>"$T/log"; exit 0 ;;
    *bs1-restore*--detach*) echo "$w phase2" >>"$T/log"; exit 0 ;;
    'echo "BOOT='*) echo BOOT=b1; case $l in *restore.exit*) echo 0 ;; esac; exit 0 ;;
    *'systemctl reboot'*) touch "$T/rescue-down"; rm -f "$T/host-down" ;;
    *'ls $v'*) echo 7; exit 0 ;;
    esac
fi
case $l in
# has_disk's: whose disk WHO has (T/WHO-disk: another machine's).
*'|| exit 96') [ ! -e "$T/$w-down" ] || exit 255; [ ! -e "$T/$w-disk" ] || exit 96; exit 0 ;;
true|*"test ! -e"*) [ ! -e "$T/$w-down" ] || exit 255; exit 0 ;;
# reboot's rescue_entry on a stick without the switch (bs1-rescue-entry).
*'bs1-rescue-entry"'*) cat >/dev/null; echo "$w entry" >>"$T/log"; exit "${FAKE_ENTRY_RC:-0}" ;;
*mktemp*) echo "$w mktemp" >>"$T/log"; echo /run/bs1-nodrive.Ab12Cd; exit 0 ;;
*"bs1-zimaos' live"*) echo "$w live" >>"$T/log"; cat "$T/live-out" 2>/dev/null; exit "${FAKE_LIVE_RC:-0}" ;;
*"bs1-zimaos' drive-guard"*) echo "$w drive-guard" >>"$T/log"; exit "${FAKE_GUARD_RC:-0}" ;;
*"repo-url ] || exit 95"*) echo "$w save-run" >>"$T/log"; [ -d "$T/record" ] || exit 95; tar -cf - -C "$T/record" . ;;
*"bs1-zimaos' boot-check"*) echo "$w $l" >>"$T/log"; [ -z "$FAKE_SLOW" ] || { /bin/sleep "$FAKE_SLOW"; exit 124; }; echo "BOOT: ${FAKE_BOOT:-PASS}"; [ "${FAKE_BOOT:-PASS}" = PASS ] ;;
*bs1-to-stick*) echo "$w to-stick" >>"$T/log"; exit "${FAKE_RC:-0}" ;;
*bs1-list*) echo "$w bs1-list" >>"$T/log"; echo zimaos-1.8.1-20261213-010203 ;;
*"bs1-zimaos\" verify-disk"*) echo "$w verify-disk" >>"$T/log"; [ -z "$FAKE_SLOW" ] || /bin/sleep "$FAKE_SLOW"; echo "ATTEMPT=20261213-020000"; echo "ENTRY=0003"; exit "${FAKE_VD_RC:-0}" ;;
*"bs1-zimaos\" backup"*) echo "$w backup | $(head -n 1)" >>"$T/log"; echo "RUN=zimaos-1.8.1-20261213-010203" ;;
*baseline/zimaos.txt*) echo "$w cat zimaos.txt" >>"$T/log"; echo "format 1" ;;
*baseline/live.txt*) echo "$w cat live.txt" >>"$T/log"; echo "LIVE format 1" ;;
*restores/*) f=$(echo "$l" | sed 's/.*cat >"\$a\/\([^"]*\)".*/\1/'); echo "$w flush $f" >>"$T/log"; cat >"$T/flushed-$f" ;;
*systemctl\ reboot*) echo "$w reboot" >>"$T/log" ;;
*"sh -c"*tar\ -xpf*) echo "$w stage ${l%% sh -c*}" >>"$T/log"; cat >"$T/stage.tar" ;;
*'sh -s -- drive-check') cat >/dev/null; echo "DRIVE-CHECK OK 1"; exit 0 ;;     # backshot1's drive check: the drive matches
*) echo "$w other" >>"$T/log" ;;
esac
"""

SCP = r"""#!/bin/sh
o=
while [ $# -gt 0 ]; do
    case $1 in
    -o|-i) shift 2; continue ;;
    -*) ;;
    *@*) o="$o $1" ;;
    *) [ -e "$1" ] || { echo "scp: no $1" >&2; exit 1; }; o="$o ${1##*/}"; [ ! -d "$1" ] || cp -R "$1" "$T/pushed-${1##*/}" ;;
    esac
    shift
done
echo "scp$o" >>"$T/log"
"""


@unittest.skipUnless(BASH, "needs bash")
class Faked(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-zim-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for d in ("bin", "keys", "state"):
            (self.t / d).mkdir()
        for f in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            (self.t / "keys" / f).write_text(f + "\n")
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=thinkpad\nINTERNAL_SERIAL=S\nBACKUP_LABEL=mybig512\n")
        M.exe(self.t / "bin/ssh", SSH)
        M.exe(self.t / "bin/scp", SCP)
        # The waits: wait-host's and to-stick's first sleep stop the run.
        M.exe(self.t / "bin/sleep", '#!/bin/sh\necho "sleep $*" >>"$T/log"\nexit 1\n')
        self.z = self.t / "state/zimaos"

    def run_it(self, *args, **env):
        r = subprocess.run([BASH, str(DRIVER), *args], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t),
                                "TMPDIR": str(self.t), "BS1_PREFIX": "192.0.2",
                                # Byte order for the driver's globs (zimaos_flush's files): with no
                                # locale set, Homebrew's bash 5.3 on macOS sorts boot-check-*.log first.
                                "LC_ALL": "C", **env})
        log = self.t / "log"
        return r, [x for x in (log.read_text().splitlines() if log.exists() else []) if x != "host other"]


class Driver(Faked):
    def kept(self):
        k = self.z / "runs" / RUN
        k.mkdir(parents=True)
        for f, v in (("zimaos.txt", "format 1"), ("live.txt", "LIVE format 1"), ("entry", "0003"), ("attempt", "20261213-020000")):
            (k / f).write_text(v + "\n")
        return k

    def test_usage(self):
        r, _ = self.run_it()
        self.assertEqual(r.returncode, 2)
        for want in ("backshot1 drive-guard", "backshot1 phase1-offline", "backshot1 verify-disk NAME", "backshot1 boot-check NAME",
                     "backshot1 cycle-offline NAME COUNT --erase-serial SERIAL", "--on a100-bsd is the FreeBSD lane"):
            self.assertIn(want, r.stdout + r.stderr)

    def test_boot_check_pass(self):
        self.kept()
        r, log = self.run_it("boot-check", "zimaos-1.8.1")
        self.assertEqual(r.returncode, 0, r.stderr)
        d = "/run/bs1-nodrive.Ab12Cd"
        self.assertEqual(log, ["host mktemp", f"scp bs1-common bs1-zimaos bs1.conf keys in root@thinkpad.local:{d}/",
                               f"host chmod 700 '{d}'; if command -v timeout >/dev/null 2>&1; then "
                               f"timeout 1800 bash '{d}/bs1-zimaos' boot-check; rc=$?; "
                               f"else bash '{d}/bs1-zimaos' boot-check & p=$!; (sleep 1800; kill $p) >/dev/null 2>&1 & w=$!; "
                               f"wait $p; rc=$?; kill $w 2>/dev/null; fi; rm -rf '{d}'; exit $rc"])
        self.assertEqual(sorted(p.name for p in (self.t / "pushed-in").iterdir()), ["entry", "live.txt", "zimaos.txt"])
        self.assertEqual(sorted(p.name for p in (self.t / "pushed-keys").iterdir()), ["authorized_keys", "ssh_host_ed25519_key.pub"])
        p = self.z / "pending" / RUN / "20261213-020000"
        self.assertEqual((p / "RESULT").read_text(), "PASS\n")
        logs = list(p.glob("boot-check-*.log"))
        self.assertEqual(len(logs), 1)
        self.assertIn("BOOT: PASS", logs[0].read_text())
        self.assertFalse(list(self.t.glob("bs1-nodrive.*")), "push_run's local copy is gone")

    def test_boot_check_fail(self):
        self.kept()
        r, _ = self.run_it("boot-check", RUN, FAKE_BOOT="FAIL: 2 checks")
        self.assertEqual(r.returncode, 1)
        self.assertEqual((self.z / "pending" / RUN / "20261213-020000" / "RESULT").read_text(), "FAIL: 2 checks\n")

    def test_boot_check_needs_verify_disk(self):
        r, log = self.run_it("boot-check", "zimaos-1.8.1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("verify-disk keeps one there", r.stderr)
        self.assertEqual(log, [])
        k = self.kept()
        (k / "entry").unlink()
        r, log = self.run_it("boot-check", RUN)
        self.assertIn("run verify-disk", r.stdout + r.stderr)
        self.assertEqual(log, [])

    def test_verify_disk_keeps_the_run_and_flushes(self):
        (self.t / "host-down").touch()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        p = self.z / "pending" / RUN / "20261212-230000"
        p.mkdir(parents=True)
        (p / "RESULT").write_text("PASS\n")
        (p / "boot-check-x.log").write_text("BOOT: PASS\n")
        r, log = self.run_it("verify-disk", "zimaos-1.8.1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log, ["rescue other",    # its marker
                               "rescue bs1-list", "rescue flush RESULT", "rescue flush boot-check-x.log", "rescue verify-disk",
                               "rescue cat zimaos.txt", "rescue cat live.txt"])
        self.assertEqual((self.t / "flushed-RESULT").read_text(), "PASS\n")
        self.assertFalse((self.z / "pending" / RUN).exists())
        k = self.z / "runs" / RUN
        self.assertEqual((k / "entry").read_text(), "0003\n")
        self.assertEqual((k / "attempt").read_text(), "20261213-020000\n")
        self.assertEqual((k / "zimaos.txt").read_text(), "format 1\n")

    def test_verify_disk_fail_keeps_nothing(self):
        (self.t / "host-down").touch()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        r, log = self.run_it("verify-disk", RUN, FAKE_VD_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertNotIn("rescue cat zimaos.txt", log)
        self.assertFalse((self.z / "runs" / RUN / "entry").exists())

    def test_phase1_offline_order(self):
        (self.t / "live-out").write_text("LIVE format 1\nLIVE result OK\n")
        r, log = self.run_it("phase1-offline")
        # to-stick's first wait (the fake sleep) stops it.
        self.assertEqual(r.returncode, 1)
        self.assertIn("to-stick --no-drive failed", r.stderr)
        self.assertEqual(log[:3], ["host mktemp", "scp bs1-common bs1-zimaos bs1.conf keys root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/",
                                   "host live"])
        self.assertEqual(log[3:6], ["host mktemp", "scp bs1-common bs1-efi bs1-to-stick bs1.conf keys root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/",
                                    "host to-stick"])
        self.assertEqual((self.z / "live.txt").read_text(), "LIVE format 1\nLIVE result OK\n")

    def test_phase1_offline_refused_live(self):
        r, log = self.run_it("phase1-offline", FAKE_LIVE_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("nothing changed", r.stdout + r.stderr)
        self.assertNotIn("host to-stick", log)
        self.assertFalse((self.z / "live.txt").exists())

    def test_cycle_offline_refusals(self):
        for args, want in ((("zimaos-1.8.1", "2"), "--erase-serial S"),
                           (("zimaos-1.8.1", "2", "--erase-serial", "X"), "--erase-serial S"),
                           (("zimaos-1.8.1", "x", "--erase-serial", "S"), "COUNT must be a positive integer"),
                           (("zimaos-1.8.1", "2", "--yes"), "usage: backshot1 cycle-offline")):
            r, log = self.run_it("cycle-offline", *args)
            self.assertEqual(r.returncode, 1, args)
            self.assertIn(want, r.stdout + r.stderr, args)
            self.assertEqual(log, [], args)

    def test_freebsd_lane_refused(self):
        self.conf.write_text("LANE_OS=freebsd\nSOURCE_HOST=thinkpad\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        for args in (("phase1-offline",), ("verify-disk", "x"), ("boot-check", "x"), ("cycle-offline", "x", "1", "--erase-serial", "S")):
            r, log = self.run_it(*args)
            self.assertEqual(r.returncode, 1, args)
            self.assertIn("is the Linux lane's (ZimaOS)", r.stdout + r.stderr, args)
            self.assertEqual(log, [], args)

    def test_another_machine_is_refused(self):
        """Each word by the disk, as main's steps of its kind: nothing runs on a
        machine without it."""
        self.kept()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        for who, argss in (("host", (("phase1-offline",), ("boot-check", RUN), ("cycle-offline", RUN, "1", "--erase-serial", "S"))),
                           ("rescue", (("verify-disk", RUN), ("stage", "--rescue", str(self.t / "tools"))))):
            (self.t / f"{who}-disk").touch()
            (self.t / "tools").mkdir(exist_ok=True)
            for b in ("bko-holt", "rustic-bko"):
                M.exe(self.t / "tools" / b, "#!/bin/sh\n")
            for args in argss:
                with self.subTest(args=args):
                    r, log = self.run_it(*args)
                    self.assertEqual((r.returncode, log), (1, []), r.stderr)
                    self.assertIn("has no disk S, so it isn't thinkpad (c.conf): nothing done", r.stderr)
            (self.t / f"{who}-disk").unlink()

    def test_a_testbed_that_isnt_ready(self):
        self.kept()
        self.conf.write_text(self.conf.read_text() + "TESTBED_READY=no\n")
        for args in (("phase1-offline",), ("verify-disk", RUN), ("boot-check", RUN), ("cycle-offline", RUN, "1", "--erase-serial", "S")):
            with self.subTest(args=args):
                r, log = self.run_it(*args)
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn("isn't ready (TESTBED_READY=no", r.stderr)

    def test_the_lock(self):
        """Every word takes the testbed's lock, as phase1 and cycle do."""
        self.kept()
        d = self.t / "backotter-work/backshot1-locks"
        d.mkdir(parents=True)
        with open(d / "S.lock", "w") as f:
            f.write("pid 1, another")
            f.flush()
            fcntl.flock(f, fcntl.LOCK_EX)
            for args in (("phase1-offline",), ("verify-disk", RUN), ("boot-check", RUN), ("cycle-offline", RUN, "1", "--erase-serial", "S")):
                with self.subTest(args=args):
                    r, log = self.run_it(*args)
                    self.assertEqual((r.returncode, log), (1, []))
                    self.assertIn("is driving thinkpad: pid 1, another: nothing done", r.stderr)

    def test_network_repository_needs_its_password(self):
        """Said on ZimaOS, before anything; with it, phase1-offline goes on."""
        self.conf.write_text(self.conf.read_text() + "BACKUP_REPO=rest:http://bs1@192.0.2.1:8432/bs1\n")
        r, log = self.run_it("phase1-offline")
        self.assertEqual((r.returncode, log), (1, []))
        self.assertIn("the REST login's password isn't in", r.stderr)
        (self.t / "keys/rest-password").write_text("pw")
        r, log = self.run_it("phase1-offline")
        self.assertIn("host to-stick", log)

    def test_drive_guard(self):
        r, log = self.run_it("drive-guard")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log, ["host mktemp", "scp bs1-common bs1-zimaos bs1.conf keys root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/",
                               "host drive-guard"])
        self.assertIn("timeout 480 bash '/run/bs1-nodrive.Ab12Cd/bs1-zimaos' drive-guard", (self.t / "cmds").read_text())
        r, _ = self.run_it("drive-guard", FAKE_GUARD_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("Stop here", r.stderr)

    def test_to_stick_no_drive_takes_the_switch(self):
        self.conf.write_text(self.conf.read_text() + "STICK_SWITCH=yes\n")
        _, log = self.run_it("to-stick", "--no-drive")
        self.assertEqual(log[:3], ["host mktemp", "scp bs1-common bs1-efi bs1-stick-switch bs1-to-stick bs1.conf keys "
                                   "root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/", "host to-stick"])

    @unittest.skipUnless(BSDTAR, "stage needs bsdtar")
    def test_stage_rescue_takes_the_switch(self):
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        (self.t / "tools").mkdir()
        for b in ("bko-holt", "rustic-bko"):
            M.exe(self.t / "tools" / b, "#!/bin/sh\n")
        conf = self.conf.read_text()
        for switch in ("", "yes"):
            self.conf.write_text(conf + f"STICK_SWITCH={switch}\n")
            r, _ = self.run_it("stage", "--rescue", str(self.t / "tools"))
            self.assertEqual(r.returncode, 0, r.stderr)
            with tarfile.open(self.t / "stage.tar") as tf:
                names = {m.name.lstrip("./") for m in tf.getmembers()}
            self.assertEqual("bs1-stick-switch" in names, bool(switch))
            self.assertIn("bs1-rustic", names)

    @unittest.skipUnless(BSDTAR, "stage needs bsdtar")
    def test_stage_rescue_on_linux(self):
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        tools = self.t / "tools"
        tools.mkdir()
        for b in ("bko-holt", "rustic-bko"):
            M.exe(tools / b, "#!/bin/sh\n")
        r, log = self.run_it("stage", "--rescue", str(tools))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log, ["rescue stage sudo -n"])
        with tarfile.open(self.t / "stage.tar") as tf:
            names = {m.name.lstrip("./") for m in tf.getmembers()}
        for n in ("bs1-zimaos", "bs1-common", "bin/bko-holt", "bin/rustic-bko"):
            self.assertIn(n, names)

    def test_push_run_timeouts(self):
        self.kept()
        (self.t / "host-down").touch()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        self.run_it("verify-disk", RUN)
        cmds = (self.t / "cmds").read_text()
        self.assertIn("sudo -n timeout -k 60 7200 bash -c", cmds)
        (self.t / "host-down").unlink()
        self.run_it("boot-check", RUN, BS1_ZIMAOS_BOOT_TIMEOUT="99")
        line = [l for l in (self.t / "cmds").read_text().splitlines() if "boot-check" in l][-1]
        self.assertIn("timeout 99 bash '/run/bs1-nodrive.Ab12Cd/bs1-zimaos' boot-check;", line)
        self.assertIn("(sleep 99; kill $p)", line)

    def test_push_run_timed_out(self):
        self.kept()
        r, _ = self.run_it("boot-check", RUN, BS1_ZIMAOS_BOOT_TIMEOUT="1", FAKE_SLOW="2")
        self.assertEqual(r.returncode, 124)
        self.assertIn("bs1-zimaos on thinkpad.local timed out after 1 s (exit 124)", r.stderr)
        self.assertIn("FAIL: boot-check stopped (exit 124)", (self.z / "pending" / RUN / "20261213-020000" / "RESULT").read_text())

    def test_on_stick_drive_timed_out(self):
        (self.t / "host-down").touch()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        r, _ = self.run_it("verify-disk", RUN, BS1_ZIMAOS_VERIFY_TIMEOUT="1", FAKE_SLOW="2", FAKE_VD_RC="124")
        self.assertEqual(r.returncode, 1)
        self.assertIn("bs1-zimaos on the stick timed out after 1 s (exit 124)", r.stderr)

    def push_fn(self, body):
        """push_run alone, in a bash with the driver's globals faked, after
        BODY's setup."""
        text = DRIVER.read_text()
        fn = "push_run() (" + text.split("\npush_run() (", 1)[1].split("\n)\n", 1)[0] + "\n)\n"
        here = self.t / "here"
        here.mkdir(exist_ok=True)
        for f in ("bs1-common", "bs1-zimaos", "bs1-efi"):
            (here / f).write_text("#\n")
        pre = (f"set -euo pipefail\nBSD='' here={here} conf={self.conf} KEYS={self.t}/keys HOST=thinkpad.local OPTS=()\n"
               "PUSH_ALSO=() PUSH_IN=()\n"
               'die() { echo "backshot1: $*" >&2; exit 1; }\non_host() { ssh "${OPTS[@]}" "root@$HOST" "$@"; }\n')
        return subprocess.run([BASH, "-c", pre + fn + body], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "TMPDIR": str(self.t)})

    def test_push_run_refuses_names(self):
        for args, want in (("bs1-zimaos/../x live", "isn't a bs1- script"), ("../bs1-zimaos live", "isn't a bs1- script"),
                           ("bs1-nothere live", "isn't a bs1- script"), ("BS1-ZIMAOS live", "isn't a bs1- script"),
                           ("bs1-zimaos 'a b'", "isn't a plain word"), ("bs1-zimaos 'x;y'", "isn't a plain word")):
            r = self.push_fn(f"push_run 60 {args} || echo rc=$?")
            self.assertIn("rc=1", r.stdout, args)
            self.assertIn(want, r.stderr, args)
        r = self.push_fn("PUSH_ALSO=(../bs1-efi)\npush_run 60 bs1-zimaos live || echo rc=$?")
        self.assertIn("isn't a bs1- script", r.stderr)
        r = self.push_fn("push_run 0 bs1-zimaos live || echo rc=$?")
        self.assertIn("isn't a number of seconds", r.stderr)
        r = self.push_fn("push_run 1x bs1-zimaos live || echo rc=$?")
        self.assertIn("isn't a number of seconds", r.stderr)
        self.assertFalse((self.t / "log").exists(), "nothing reached ssh or scp")

    def test_push_run_keeps_the_callers_trap(self):
        r = self.push_fn("trap 'echo caller-trap' EXIT\nPUSH_ALSO=(bs1-efi)\nPUSH_IN=(" + str(self.conf) + ")\n"
                         "push_run 60 bs1-zimaos live; echo rc=$?\n")
        self.assertEqual(r.stdout.splitlines()[-2:], ["rc=0", "caller-trap"], r.stderr)
        self.assertFalse(list(self.t.glob("bs1-nodrive.*")), "push_run's local copy is gone")
        self.assertIn("scp bs1-common bs1-efi bs1-zimaos bs1.conf keys in root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/",
                      (self.t / "log").read_text())

    def test_push_run_unbounded(self):
        r = self.push_fn("push_run none bs1-zimaos live; echo rc=$?\n")
        self.assertIn("rc=0", r.stdout, r.stderr)
        line = [l for l in (self.t / "cmds").read_text().splitlines() if "live" in l][-1]
        self.assertEqual(line, "chmod 700 '/run/bs1-nodrive.Ab12Cd'; bash '/run/bs1-nodrive.Ab12Cd/bs1-zimaos' live; rc=$?; "
                               "rm -rf '/run/bs1-nodrive.Ab12Cd'; exit $rc")

    def test_push_run_spaced_tmpdir(self):
        d = self.t / "a dir"
        d.mkdir()
        text = DRIVER.read_text()
        fn = "push_run() (" + text.split("\npush_run() (", 1)[1].split("\n)\n", 1)[0] + "\n)\n"
        here = self.t / "here"
        here.mkdir()
        for f in ("bs1-common", "bs1-zimaos"):
            (here / f).write_text("#\n")
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nBSD='' here={here} conf={self.conf} KEYS={self.t}/keys HOST=thinkpad.local OPTS=()\n"
                            "PUSH_ALSO=() PUSH_IN=(" + str(self.conf) + ")\n"
                            'die() { echo "backshot1: $*" >&2; exit 1; }\non_host() { ssh "${OPTS[@]}" "root@$HOST" "$@"; }\n'
                            + fn + "push_run 60 bs1-zimaos live; echo rc=$?"],
                           capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "TMPDIR": str(d)})
        self.assertIn("rc=0", r.stdout, r.stderr)
        self.assertIn("keys in root@", (self.t / "log").read_text())

    def test_push_run_sends_nothing_short_of_a_file(self):
        """Its callers have it before `||`, where set -e is off."""
        cp = shutil.which("cp")
        M.exe(self.t / "bin/cp", f"""#!/bin/sh
for a; do case "$a" in */"$CP_FAILS") echo "cp: $a: no" >&2; exit 1 ;; esac; done
exec {cp} "$@"
""")
        for f in ("bs1-common", "bs1-zimaos", "bs1-efi", "c.conf", "id_ed25519.pub", "ssh_host_ed25519_key.pub", "live.txt"):
            with self.subTest(f=f):
                (self.t / "live.txt").write_text("x\n")
                r = self.push_fn(f"export CP_FAILS={f}\nPUSH_ALSO=(bs1-efi)\nPUSH_IN=({self.t}/live.txt)\n"
                                 "push_run 60 bs1-zimaos live || echo rc=$?\n")
                self.assertEqual(r.stdout, "rc=1\n", r.stderr)
                self.assertRegex(r.stderr, f"push_run: can't copy .*/{f}\n")
                self.assertFalse((self.t / "log").exists(), "nothing reached ssh or scp")
                self.assertFalse(list(self.t.glob("bs1-nodrive.*")), "push_run's local copy is gone")


class Restarts(Faked):
    """phase1-offline and cycle-offline to their ends: the fake machine goes
    from ZimaOS to the stick and back, with g3's switch and without."""

    def setUp(self):
        super().setUp()
        for f in ("restarts", "rescue-down"):
            (self.t / f).touch()
        M.exe(self.t / "bin/sleep", '#!/bin/sh\necho "sleep $*" >>"$T/log"\n')
        M.exe(self.t / "bin/ping", "#!/bin/sh\nexit 1\n")
        shtools.short_sweep(self.t / "bin")
        M.exe(self.t / "bin/arp", '#!/bin/sh\necho "? (192.0.2.9) at 84:a9:38:9f:66:52 [ether] on eth0"\n')
        (self.t / "live-out").write_text("LIVE format 1\nLIVE result OK\n")
        # Saved already: phase2 copies no record from the drive.
        (self.t / "backotter-work/backshot1-runs/S" / RUN).mkdir(parents=True)

    def switch(self, value):
        self.conf.write_text("SOURCE_HOST=thinkpad\nINTERNAL_SERIAL=S\nBACKUP_LABEL=mybig512\nBACKUP_FSTYPE=ext4\n"
                             f"STICK_SWITCH={value}\n")
        (self.t / "log").unlink(missing_ok=True)

    D = "root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/"

    def to_stick(self, switch):
        return ["host mktemp", f"scp bs1-common bs1-efi {'bs1-stick-switch ' if switch else ''}bs1-to-stick bs1.conf keys {self.D}",
                "host to-stick", "sleep 30"]

    GUARD = ["host mktemp", f"scp bs1-common bs1-zimaos bs1.conf keys {D}", "host drive-guard"]

    @staticmethod
    def steps(log):
        return [x for x in log if x not in ("rescue other", "sleep 20")]

    def test_phase1_offline_whole(self):
        for switch in ("", "yes"):
            with self.subTest(STICK_SWITCH=switch):
                self.switch(switch)
                p = self.z / "pending" / RUN / "20261212-230000"
                p.mkdir(parents=True)
                (p / "RESULT").write_text("PASS\n")
                r, log = self.run_it("phase1-offline")
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertEqual(self.steps(log),
                                 ["host mktemp", f"scp bs1-common bs1-zimaos bs1.conf keys {self.D}", "host live", *self.to_stick(switch),
                                  "rescue flush RESULT", "rescue backup | LIVE format 1", "rescue save-run",
                                  *(["rescue switch internal"] if switch else ["rescue entry"]), "rescue reboot", "sleep 30", *self.GUARD])
                # The repository on the drive: no copy, and no word of it.
                self.assertNotIn("record", r.stderr)
                self.assertEqual(r.stdout.splitlines()[-1], f"RUN={RUN}")
                self.assertFalse(p.exists())

    def test_phase1_offline_saves_a_network_run_first(self):
        """Its password is on the drive alone: the copy comes before the
        restart into ZimaOS."""
        self.switch("yes")
        self.conf.write_text(self.conf.read_text() + "BACKUP_REPO=rest:http://bs1@192.0.2.1:8432/bs1\n")
        (self.t / "keys/rest-password").write_text("pw")
        saved = self.t / "backotter-work/backshot1-runs/S" / RUN
        saved.rmdir()
        rec = self.t / "record"
        (rec / "baseline").mkdir(parents=True)
        for f, v in (("repo-password", "x"), ("repo-url", f"rest:http://bs1@192.0.2.1:8432/bs1/{RUN}\n"), ("layout.json", "{}"), ("baseline/manifest.tsv", "m\n"),
                     ("baseline/unlock.txt", "none\n"), ("PHASE1_OK", hashlib.sha256(b"{}").hexdigest() + "\n")):
            (rec / f).write_text(v)
        r, log = self.run_it("phase1-offline")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.steps(log)[-7:], ["rescue save-run", "rescue switch internal", "rescue reboot", "sleep 30", *self.GUARD])
        self.assertEqual((saved / "repo-password").read_text(), "x")
        # No whole copy here, no restart: one refused, one of another
        # repository, and none made (the drive, staged before BACKUP_REPO,
        # has the repository: save-run's 95).

        def wrong():
            (rec / "PHASE1_OK").write_text("0\n")

        def elsewhere():
            (rec / "PHASE1_OK").write_text(hashlib.sha256(b"{}").hexdigest() + "\n")
            (rec / "repo-url").write_text(f"rest:http://bs1@192.0.2.1:8432/other/{RUN}\n")
        for change in (wrong, elsewhere, lambda: shutil.rmtree(rec)):
            shutil.rmtree(saved, ignore_errors=True)
            change()
            for f in ("log", "host-down"):
                (self.t / f).unlink(missing_ok=True)
            (self.t / "rescue-down").touch()
            r, log = self.run_it("phase1-offline")
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertEqual(self.steps(log)[-1], "rescue save-run")
            self.assertIn(f"the backup {RUN} passed, but this controller has no whole copy", r.stderr)
            self.assertNotIn("back to ZimaOS", r.stdout)

    def test_phase1_offline_the_drive_mounted_afterwards(self):
        self.switch("")
        r, log = self.run_it("phase1-offline", FAKE_GUARD_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(log[-1], "host drive-guard")
        self.assertIn(f"the backup {RUN} passed, but ZimaOS didn't come back, or has the drive mounted", r.stderr)

    def test_cycle_offline_stops_at_the_guard(self):
        self.switch("")
        r, log = self.run_it("cycle-offline", "zimaos-1.8.1", "2", "--erase-serial", "S", FAKE_GUARD_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("round 1 of 2 failed at drive-guard", r.stderr)
        self.assertFalse([x for x in log if "boot-check" in x])

    def test_phase1_offline_while_the_stick_refuses(self):
        """sshd's penalty right after find-rescue: waited out before the flush
        and the backup, neither lost (machine_check rescue)."""
        self.switch("yes")
        (self.t / "penalty").write_text("x\nx\n")
        p = self.z / "pending" / RUN / "20261212-230000"
        p.mkdir(parents=True)
        (p / "RESULT").write_text("PASS\n")
        r, log = self.run_it("phase1-offline")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual([x for x in log if x != "rescue other"][7:13],
                         ["rescue dropped", "sleep 20", "rescue dropped", "sleep 20", "rescue flush RESULT", "rescue backup | LIVE format 1"])
        self.assertFalse(p.exists())

    def test_phase1_offline_not_restarted_without_the_switch(self):
        self.switch("yes")
        r, log = self.run_it("phase1-offline", FAKE_SWITCH_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"the backup {RUN} passed, but the stick wasn't restarted", r.stderr)
        self.assertEqual(log[-1], "rescue switch internal")

    def test_phase1_offline_restarted_whatever_the_entry_says(self):
        """Without the switch, a "BKO rescue" entry that isn't deleted is a
        warning: ZimaOS comes back all the same."""
        self.switch("")
        r, log = self.run_it("phase1-offline", FAKE_ENTRY_RC="1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.steps(log)[-7:], ["rescue save-run", "rescue entry", "rescue reboot", "sleep 30", *self.GUARD])
        self.assertIn("warning: to-stick's \"BKO rescue\" boot entry may still be in thinkpad's firmware", r.stderr)

    def lose_the_claim(self, at):
        """The testbed's claim is another controller's from the first ssh command that has AT in it."""
        (self.t / "theirs").write_text(json.dumps({"owner": "mac-main", "machine": "macbook", "machine_id": "mac", "purpose": "p",
                                                   "expires": "SOON", "expires_epoch": int(time.time()) + 3600}))
        M.exe(self.t / "bin/ssh", SSH.replace("\n", f'\ncase "$*" in *{at}*) cp "$T/theirs" "$T/claims/S/claim.json" ;; esac\n', 1))

    def test_phase1_offline_asks_for_the_claim_before_the_backup(self):
        self.switch("")
        self.lose_the_claim("bs1-to-stick")
        r, log = self.run_it("phase1-offline")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("the backup not started", r.stderr)
        self.assertIn("mac-main", r.stderr)
        self.assertIn("host to-stick", log)
        self.assertFalse([x for x in log if x.startswith("rescue backup")], log)

    def test_cycle_offline_asks_for_the_claim_before_each_round(self):
        """Lost in round 1's last step: round 2's to-stick isn't started."""
        self.switch("")
        self.lose_the_claim("boot-check")
        r, log = self.run_it("cycle-offline", "zimaos-1.8.1", "2", "--erase-serial", "S")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("round 2's to-stick not started", r.stderr)
        self.assertEqual(log.count("host to-stick"), 1, log)
        self.assertEqual(log.count("rescue phase2"), 1, log)

    def test_cycle_offline_rounds(self):
        for switch in ("", "yes"):
            with self.subTest(STICK_SWITCH=switch):
                self.switch(switch)
                r, log = self.run_it("cycle-offline", "zimaos-1.8.1", "2", "--erase-serial", "S")
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertIn(f"=== 2 of 2 rounds passed: {RUN}", r.stdout)
                # boot-check's command in full is test_boot_check_pass's; the
                # flush is its log and RESULT, in the locale's order.
                got = ["host boot-check" if x.startswith("host chmod") else "rescue flush" if "flush" in x else x for x in self.steps(log)]
                want = []
                for first, flush in ((["rescue bs1-list", "rescue info"], []), ([], ["rescue flush"] * 2)):
                    want += [*self.to_stick(switch), *first, "rescue bs1-list", "rescue plan", "rescue bs1-list", "rescue phase2",
                             "rescue bs1-list", *flush, "rescue verify-disk", "rescue cat zimaos.txt", "rescue cat live.txt",
                             *(["rescue switch internal"] if switch else ["rescue entry"]), "rescue reboot", "sleep 30",
                             *self.GUARD, "host mktemp", f"scp bs1-common bs1-zimaos bs1.conf keys in {self.D}", "host boot-check"]
                self.assertEqual(got, want)
                shutil.rmtree(self.z)


if __name__ == "__main__":
    unittest.main()
