"""BackShot1 on ZimaOS, offline only (docs/design/zimaos.md, "BackShot1,
offline only"): bs1-zimaos's checks, run from the script's own text with
fakes (the live gate's sshd_config and key reads, grubenv's keys, the live
record, the dump's layout, the exact manifest comparison, the NVRAM entry),
and the driver's ZimaOS words against a fake ssh and scp (push_run,
phase1-offline, verify-disk, boot-check and its pending logs,
cycle-offline's refusals, stage --rescue on the Linux stick).  No root, no
ZimaOS, no stick."""

import json
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_bs1_mageia as M  # noqa: E402  (skips the module as root)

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
        for w in ("live)", "backup)", "verify-disk)", "boot-check)"):
            self.assertIn("\n" + w, text)
        r = subprocess.run([BASH, "-n", str(Z)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_staged_on_the_drive(self):
        drv = DRIVER.read_text()
        self.assertIn("to-stick,efi,zimaos,tools,tools-check}", drv)
        self.assertIn("unlock-key,list,to-stick,efi,zimaos} \"root@$HOST:$d/backshot1/\"", drv)

    def test_driver_words(self):
        drv = DRIVER.read_text()
        tail = drv.split("\n*)\n", 1)[0]
        for w in ("phase1-offline)", "verify-disk)", "boot-check)", "cycle-offline)"):
            self.assertIn("\n" + w, tail)
        # cycle, phase1 and verify don't run ZimaOS's words.
        for word in ("cycle)", "phase1)", "verify)"):
            body = drv.split("\n" + word, 1)[1].split("\n    ;;", 1)[0]
            self.assertNotIn("zimaos", body, word)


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

    def seed(self, text):
        f = self.t / "sshd_config"
        f.write_text(text)
        r = self.bash(zfuncs("seed_missing") + f"seed_missing {f}")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_seed(self):
        ok = "# seed\nPermitRootLogin prohibit-password\nPerSourceMaxStartups none\nPerSourcePenalties no\n"
        self.assertEqual(self.seed(ok + "PermitRootLogin yes\n"), [])
        self.assertEqual(self.seed("  permitrootlogin=prohibit-password\n" + ok), [])
        # sshd keeps the first: an earlier value wins.
        self.assertEqual(self.seed("PermitRootLogin yes\n" + ok), ["PermitRootLogin prohibit-password"])
        # After a Match block it is no global value.
        self.assertEqual(self.seed("PermitRootLogin prohibit-password\nMatch User x\nPerSourceMaxStartups none\nPerSourcePenalties no\n"),
                         ["PerSourceMaxStartups none", "PerSourcePenalties no"])
        r = self.bash(zfuncs("seed_missing") + f"seed_missing {self.t}/none")
        self.assertEqual(len(r.stdout.splitlines()), 3)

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


# The fake ssh: logs "WHO COMMAND" (short forms for the long ones) and plays
# ZimaOS (host) and the stick (rescue).
SSH = r"""#!/bin/sh
for a; do l=$a; done
w=; for a; do case $a in root@*) w=host ;; backotter@*) w=rescue ;; esac; done
case $l in
true|*"test ! -e"*) [ ! -e "$T/$w-down" ] || exit 255; exit 0 ;;
*mktemp*) echo "$w mktemp" >>"$T/log"; echo /run/bs1-nodrive.Ab12Cd; exit 0 ;;
*"bs1-zimaos' live"*) echo "$w live" >>"$T/log"; cat "$T/live-out" 2>/dev/null; exit "${FAKE_LIVE_RC:-0}" ;;
*"bs1-zimaos' boot-check"*) echo "$w $l" >>"$T/log"; echo "BOOT: ${FAKE_BOOT:-PASS}"; [ "${FAKE_BOOT:-PASS}" = PASS ] ;;
*bs1-to-stick*) echo "$w to-stick" >>"$T/log"; exit "${FAKE_RC:-0}" ;;
*bs1-list*) echo "$w bs1-list" >>"$T/log"; echo zimaos-1.8.1-20261213-010203 ;;
*"bs1-zimaos\" verify-disk"*) echo "$w verify-disk" >>"$T/log"; echo "ATTEMPT=20261213-020000"; echo "ENTRY=0003"; exit "${FAKE_VD_RC:-0}" ;;
*"bs1-zimaos\" backup"*) echo "$w backup | $(head -n 1)" >>"$T/log"; echo "RUN=zimaos-1.8.1-20261213-010203" ;;
*baseline/zimaos.txt*) echo "$w cat zimaos.txt" >>"$T/log"; echo "format 1" ;;
*baseline/live.txt*) echo "$w cat live.txt" >>"$T/log"; echo "LIVE format 1" ;;
*restores/*) f=$(echo "$l" | sed 's/.*cat >"\$a\/\([^"]*\)".*/\1/'); echo "$w flush $f" >>"$T/log"; cat >"$T/flushed-$f" ;;
*systemctl\ reboot*) echo "$w reboot" >>"$T/log" ;;
*"sh -c"*tar\ -xpf*) echo "$w stage ${l%% sh -c*}" >>"$T/log"; cat >"$T/stage.tar" ;;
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
class Driver(unittest.TestCase):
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
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t),
                                "TMPDIR": str(self.t), "BS1_PREFIX": "192.0.2", **env})
        log = self.t / "log"
        return r, [x for x in (log.read_text().splitlines() if log.exists() else []) if x != "host other"]

    def kept(self):
        k = self.z / "runs" / RUN
        k.mkdir(parents=True)
        for f, v in (("zimaos.txt", "format 1"), ("live.txt", "LIVE format 1"), ("entry", "0003"), ("attempt", "20261213-020000")):
            (k / f).write_text(v + "\n")
        return k

    def test_usage(self):
        r, _ = self.run_it()
        self.assertEqual(r.returncode, 2)
        for want in ("backshot1 phase1-offline", "backshot1 verify-disk NAME", "backshot1 boot-check NAME",
                     "backshot1 cycle-offline NAME COUNT --erase-serial SERIAL", "BS1_CONF=thinkpad-bsd.conf is the FreeBSD lane"):
            self.assertIn(want, r.stdout + r.stderr)

    def test_boot_check_pass(self):
        self.kept()
        r, log = self.run_it("boot-check", "zimaos-1.8.1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log, ["host mktemp", "scp bs1-common bs1-zimaos bs1.conf keys in root@thinkpad.local:/run/bs1-nodrive.Ab12Cd/",
                               "host chmod 700 '/run/bs1-nodrive.Ab12Cd'; bash '/run/bs1-nodrive.Ab12Cd/bs1-zimaos' boot-check; "
                               "rc=$?; rm -rf '/run/bs1-nodrive.Ab12Cd'; exit $rc"])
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
        self.assertEqual(log, ["rescue bs1-list", "rescue flush RESULT", "rescue flush boot-check-x.log", "rescue verify-disk",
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
        self.conf.write_text("LANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        for args in (("phase1-offline",), ("verify-disk", "x"), ("boot-check", "x"), ("cycle-offline", "x", "1", "--erase-serial", "S")):
            r, log = self.run_it(*args)
            self.assertEqual(r.returncode, 1, args)
            self.assertIn("is the Linux lane's (ZimaOS)", r.stdout + r.stderr, args)
            self.assertEqual(log, [], args)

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


if __name__ == "__main__":
    unittest.main()
