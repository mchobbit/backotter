"""zimaos-restore-qemu.sh (testvm/realworld: ZimaOS 1.8.1's backup and restore
with this branch's bko-holt, rehearsed in QEMU from the bootstrap
rehearsal's disk; docs/design/zimaos.md, plan "Tests") and its judges
(zimaos-judge.py): the arguments, the phases and boots in order, the expected load
refusal with the source attached and the restore with it detached, what each
restored boot is held to; zr.sh, its guest side, extracted from the script
and run here on hand-made layouts (no root, no disk: only its pure helpers);
and zimaos-judge.py's `fs` (with --churn) and `etc` forms on hand-made
fsmeta records; judge.py, a HoltTest key input, carries no ZimaOS rule."""

import copy
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
QEMU = TESTVM / "realworld" / "zimaos-restore-qemu.sh"
BOOTSTRAP = TESTVM / "realworld" / "zimaos-bootstrap-qemu.sh"
JUDGE = TESTVM / "realworld" / "zimaos-judge.py"
HOLT_JUDGE = TESTVM / "holttest1d" / "judge.py"
FSMETA = TESTVM / "compare" / "fsmeta.py"
BASH = shutil.which("bash")
QTEXT = QEMU.read_text()


def zr_text():
    """zr.sh as the script puts it on the drive: the ZR heredoc's body."""
    m = re.search(r"^ZR=\$\(cat <<'EOS'\n(.*?)\nEOS\n\)$", QTEXT, re.M | re.S)
    assert m, "no ZR=$(cat <<'EOS' ... EOS) in the script"
    return m.group(1)


ZR = zr_text()
# zr.sh's functions without its step dispatch (from STEP=... on).
ZR_FUNCS = ZR[:ZR.index("\nSTEP=")]


def zr_fn(body, env=None):
    """BODY run in bash after zr.sh's functions, with ZR_DRIVE set."""
    e = dict(os.environ, ZR_DRIVE="/nonexistent", **(env or {}))
    return subprocess.run([BASH, "-c", ZR_FUNCS + "\n" + body], capture_output=True, text=True, timeout=30, env=e)


class Script(unittest.TestCase):
    def test_syntax_and_mode(self):
        r = subprocess.run([BASH, "-n", str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(QEMU.stat().st_mode & stat.S_IXUSR)
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "zr.sh")
            p.write_text(ZR + "\n")
            r = subprocess.run([BASH, "-n", str(p)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-x", str(QEMU)], capture_output=True, text=True, timeout=120,
                           cwd=str(QEMU.parent))
        self.assertEqual(r.returncode, 0, r.stdout)
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "zr.sh")
            p.write_text(ZR + "\n")
            r = subprocess.run(["shellcheck", "-s", "bash", str(p)], capture_output=True, text=True, timeout=120)
            self.assertEqual(r.returncode, 0, r.stdout)

    def test_zr_is_what_bash_makes_of_the_heredoc(self):
        # The heredoc sits in a command substitution: bash must hand it over
        # byte for byte (its case patterns' parentheses included).
        m = re.search(r"^ZR=\$\(cat <<'EOS'\n.*?\nEOS\n\)$", QTEXT, re.M | re.S)
        r = subprocess.run([BASH, "-c", m.group(0) + '\nprintf "%s" "$ZR"'], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, ZR)

    def test_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: zimaos-restore-qemu.sh TEST_IMG IMAGE HOLT WORK_DIR [PORT]", r.stderr)

    def test_bad_phase(self):
        with tempfile.TemporaryDirectory() as d:
            r = subprocess.run([BASH, str(QEMU), "a", "b", "c", d], capture_output=True, text=True, timeout=30,
                               env=dict(os.environ, PHASES="offline restore"))
        self.assertEqual(r.returncode, 2)
        self.assertIn("PHASES: bootstrap, offline, live and bs1, not restore", r.stderr)

    def test_no_holt_is_a_harness_stop(self):
        with tempfile.TemporaryDirectory() as d:
            img = Path(d, "img")
            img.write_text("x")
            r = subprocess.run([BASH, str(QEMU), str(img), "-", str(Path(d, "none")), str(Path(d, "w"))],
                               capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 2)
        self.assertIn("HARNESS: no bko-holt at", r.stderr)

    def test_header(self):
        head = QTEXT.split("\nset -euo pipefail\n", 1)[0]
        # How the branch's bko-holt is built, and the reserve the run needs.
        self.assertIn("build-holt.sh linux", head)
        self.assertIn("HOLT_SRC=", head)
        self.assertIn("--reserve 20 10", head)
        self.assertNotIn("--reserve 32", QTEXT)
        # The estimate's breakdown, by phase, as the early check adds it up.
        for want in ("internal.qcow2 3072", "target.qcow2\n#              3072", "the raw stage 2048", "the repository\n#              2048",
                     "about 17.9 GiB", "no discard\n#              reaches it through USB"):
            self.assertIn(want, head)
        self.assertIn("--reserve 8 10", BOOTSTRAP.read_text().split("\nset -euo pipefail\n", 1)[0])
        self.assertIn("WEAR_TAG=zimaos:", head)
        self.assertIn("PORT defaults to 2973", head)
        self.assertNotIn("NOT YET", head)
        self.assertIn("First\n# run 2026-12-12 (chopin)", head)

    def test_constants(self):
        self.assertIn("PORT=${5:-2973}", QTEXT)
        self.assertIn("SERIAL=BKOZIMATEST TSERIAL=BKOZIMARESTORE SIZE=32G", QTEXT)
        # live only when named (ZimaOS's kernel has no XFS: BackShot1 is
        # offline only); BackShot1's own lane (bs1) by default.
        self.assertIn("PHASES=${PHASES:-bootstrap offline bs1}\n", QTEXT)
        self.assertIn('PHASES, default "bootstrap offline bs1"; live only when named', QTEXT)
        # The bootstrap's own serial and host key alias: one machine.
        b = BOOTSTRAP.read_text()
        self.assertIn("SERIAL=BKOZIMATEST", b)
        self.assertIn("HostKeyAlias=zimaos-bootstrap-qemu", QTEXT)
        self.assertNotIn("2973", b)

    def test_bootstrap_reused_unchanged(self):
        self.assertIn('DISK_DIR=$D bash "$HERE/zimaos-bootstrap-qemu.sh" "$IMG" "$IMAGE" "$W" "$PORT"', QTEXT)
        self.assertIn('$(tail -n 1 "$W/bootstrap-qemu.log") == PASS', QTEXT)
        self.assertIn("INTERNAL=$D/internal.qcow2", QTEXT)
        # The bootstrap rehearsal keeps its disk and NVRAM: nothing there deletes them.
        b = BOOTSTRAP.read_text()
        self.assertNotRegex(b, r"rm -f[^\n]*internal")
        self.assertNotRegex(b, r"rm -f[^\n]*vars\.fd")

    def test_boots_in_order(self):
        boots = re.findall(r"^\s*(?:vm|rescue) (\S+)((?: (?:stick|src|tgt|drive))+)$", QTEXT, re.M)
        self.assertEqual([(n, a.split()) for n, a in boots], [
            ("rescue-offline", ["src", "tgt", "drive"]),
            ("rescue-restore-offline", ["tgt", "drive"]),
            ("restored-offline", ["tgt"]),
            ("source-live", ["src", "drive"]),
            ("rescue-restore-live", ["tgt", "drive"]),
            ("restored-live", ["tgt"]),
        ])
        # The rescue boots add the stick, first to boot.
        self.assertIn('vm "$n" stick "$@"', QTEXT)
        self.assertIn("bootindex=1", QTEXT)
        # Every disk with discard and zeroes detected: zeroes allocate nothing.
        self.assertIn("z=discard=unmap,detect-zeroes=unmap", QTEXT)
        for f in ("$STICK", "$INTERNAL", "$TARGET", "$W/$BIG.raw"):
            self.assertIn(f"file={f},$z\"", QTEXT)
        self.assertEqual(len(re.findall(r'-drive "if=none,[^"]*"', QTEXT)), 6)
        self.assertEqual(len(re.findall(r'-drive "if=none,[^"]*,\$z"', QTEXT)), 6)
        # bs1's one machine: the source's overlay, the stick (not first to
        # boot: BootNext takes it there), the drive.
        self.assertRegex(QTEXT, r"(?m)^    vm bs1 bs1src bs1stick drive$")

    def test_refusal_then_restore(self):
        off = QTEXT[QTEXT.index("# --- offline"):QTEXT.index("# --- live")]
        refused = off.index("plan refused")
        detached = off.index("rescue rescue-restore-offline tgt drive")
        commit = off.index("commit commit")
        self.assertLess(refused, detached)
        self.assertLess(detached, commit)
        self.assertIn("'^ZR-LOAD plan 4 '", off)
        self.assertIn("isn't a target, and it carries ZimaOS's fixed PARTUUIDs too", off)
        self.assertIn("ZR-BLANK", off)
        self.assertIn("'^ZR-LOAD plan 0 '", off)
        # load's own wording for that problem.
        z = (TESTVM.parent / "holt" / "src" / "load" / "zimaos.rs").read_text()
        self.assertIn("isn't a target, and it carries ZimaOS's fixed PARTUUIDs too", z)

    def test_load_command(self):
        for want in ('--map "$1=/dev/$2" --erase "/dev/$2" --only-disk "$2"', '--snapshot "$id:$SNAP"', '--repo "$X/repo" --password-file "$X/repo-password"',
                     '--archiver "$BIN/rustic-bko"', "--through close --commit", "--only status"):
            self.assertIn(want, ZR)

    def test_backup_as_backshot1(self):
        for want in ('"$BIN/bko-holt" dump --disk "/dev/$src"', '"$BIN/bko-holt" dump --only-disk "$d"',
                     '"$BIN/bko-holt" rawpart-stage "$1" "$RUN/stage"', "backup --json --set-atime yes --as-path \"$SNAP\" \"$TREE\"",
                     "check --read-data", "mount -o remount,ro /mnt/boot", "mount -o remount,rw /mnt/boot",
                     '"$TREE/.bko-holt/rawpart"', "SNAP=/mnt/bko-zr-src"):
            self.assertIn(want, ZR)
        # Every bko-holt the guest runs is the staged one ($BIN's): never a
        # bare bko-holt (the stick's, on its PATH) as a command.
        self.assertNotRegex(ZR, r"(?m)(^|[;&|(]|\bmust|\$\()\s*bko-holt\b")
        self.assertGreaterEqual(ZR.count('"$BIN/bko-holt"'), 8)

    def test_restored_checks(self):
        rc = QTEXT[QTEXT.index("restored_checks() {"):QTEXT.index("# --- offline")]
        for want in ("rauc.slot=A", "systemd.condition-first-boot", "ConditionResult", "first-boot-hostname.log",
                     "MACHINE_ID=$mid", "marked_good", "efi_words BootCurrent", "ssh_host_ed25519_key.pub", "B_OK"):
            self.assertIn(want, rc)
        self.assertIn("no /etc rebuild (.etc-state's generations the source's)", QTEXT)
        self.assertIn("/etc rebuilt once: .etc-state has a generation the source's hadn't", QTEXT)
        self.assertIn("p1-p7 byte for byte the source's", QTEXT)
        self.assertIn("p1-p6 byte for byte the source's", QTEXT)

    def test_judges(self):
        self.assertIn('ZJUDGE=$HERE/zimaos-judge.py', QTEXT)
        self.assertIn('python3 -I "$ZJUDGE" fs "$FSMETA"', QTEXT)
        self.assertRegex(QTEXT, r"(?m)judge_fs offline fs$")
        self.assertIn('judge_fs live fs --churn "$W/live/src-fsmeta-after.json"', QTEXT)
        self.assertIn('"$ZJUDGE" etc "$FSMETA" "$W/live/src-etc.json" "$W/live/restored-etc.json"', QTEXT)
        self.assertIn('--churn "$W/offline/restored-etc.json" "$W/live/src-etc.json"', QTEXT)
        # judge.py, a HoltTest key input, is neither called nor changed for ZimaOS.
        self.assertNotRegex(QTEXT, r"\$JUDGE\b|--zimaos")
        self.assertNotRegex(HOLT_JUDGE.read_text(), r"(?i)zimaos")

    def test_ssh_under_timeout(self):
        for line in QTEXT.splitlines():
            if re.search(r"\bssh \"\$\{OPTS", line):
                self.assertIn("timeout --foreground", line)
        # QEMU waited on by its own PID; nothing by name.
        self.assertNotRegex(QTEXT, r"\bp(kill|grep)\b|\bkillall\b")

    def test_pass_deletes_the_disks(self):
        tail = QTEXT[QTEXT.rindex('if ((${#fails[@]})); then'):]
        self.assertIn('if [[ ${KEEP_DISKS:-} != 1 ]]; then', tail)
        for f in ('"$INTERNAL"', '"$TARGET"', '"$W/$BIG.raw"', '"$W/stick-key.qcow2"', '"$W/stick.qcow2"', '"$STICK"', '"$W/decoy.raw"'):
            self.assertIn(f, tail)
        self.assertLess(tail.index("exit 1"), tail.index("rm -f"))
        self.assertEqual(QTEXT.rstrip().splitlines()[-1], "echo PASS")


class ZrHelpers(unittest.TestCase):
    def test_part(self):
        r = zr_fn("part nvme0n1 3; part sda 7; part mmcblk0 1")
        self.assertEqual(r.stdout.split(), ["/dev/nvme0n1p3", "/dev/sda7", "/dev/mmcblk0p1"])

    @staticmethod
    def layout(live):
        srcs = [{"path": "/var/lib/casaos_data", "from": "/var/lib/casaos_data" if live else None, "fstype": "ext4",
                 "source": "/dev/nvme0n1p8", "mount": None if live else {
                     "device": "/dev/nvme0n1p8", "fstype": "ext4", "options": "ro,noload",
                     "command": ["bko-holt", "ro-mount", "/dev/nvme0n1p8", "/var/lib/casaos_data"]}}]
        if live:
            srcs.insert(0, {"path": "/mnt/overlay", "from": "/mnt/overlay", "fstype": "ext4", "source": "/dev/nvme0n1p7", "mount": None})
        for i in range(1, 7 if live else 8):
            srcs.append({"path": f"/.bko-holt/rawpart/{i}.img", "from": None, "fstype": "raw", "source": f"/dev/nvme0n1p{i}"})
        return {"storage": {"backup_sources": srcs},
                "boot": {"zimaos": {"live": live, "refusals": [], "warning_codes": [], "disk": "nvme0n1", "slot": "A",
                                    "partitions": [{"number": i} for i in range(1, 9)]}}}

    def run_on(self, fn, layout):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "layout.json")
            p.write_text(json.dumps(layout))
            return zr_fn(f'{fn} "$L"', {"L": str(p)})

    def test_summary(self):
        r = self.run_on("summary", self.layout(False))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), "ZR-DUMP live=false refusals=0 warnings=- disk=nvme0n1 slot=A parts=8 raw=7 sources=/var/lib/casaos_data")
        self.assertRegex(r.stdout, r"^ZR-DUMP live=false refusals=0 .* slot=A parts=8 raw=7 ")
        r = self.run_on("summary", self.layout(True))
        self.assertEqual(r.stdout.strip(), "ZR-DUMP live=true refusals=0 warnings=- disk=nvme0n1 slot=A parts=8 raw=6 sources=/mnt/overlay,/var/lib/casaos_data")
        self.assertRegex(r.stdout, r"^ZR-DUMP .* sources=/mnt/overlay,/var/lib/casaos_data$")
        lay = self.layout(False)
        lay["boot"]["zimaos"]["refusals"] = ["ZimaOS: two disks"]
        r = self.run_on("summary", lay)
        self.assertIn("refusals=1", r.stdout)
        self.assertIn("ZR-REFUSAL ZimaOS: two disks", r.stdout)

    def test_sources(self):
        r = self.run_on("sources", self.layout(False))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(),
                         ["/var/lib/casaos_data\t-\t/dev/nvme0n1p8\text4\tro,noload\tro-mount\x1f/dev/nvme0n1p8"])
        r = self.run_on("sources", self.layout(True))
        self.assertEqual(r.stdout.splitlines(),
                         ["/mnt/overlay\t/mnt/overlay\t/dev/nvme0n1p7\text4\tro\t-",
                          "/var/lib/casaos_data\t/var/lib/casaos_data\t/dev/nvme0n1p8\text4\tro\t-"])
        lay = self.layout(False)
        lay["storage"]["backup_sources"][0]["mount"]["command"] = ["sh", "-c", "x", "/var/lib/casaos_data"]
        r = self.run_on("sources", lay)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("a mount command this rehearsal can't run", r.stderr)

    def test_one_repository(self):
        # The offline run makes the drive's repository; the live run adds to
        # it (p1-p6 stored once); each run's snapshot by its ID.
        off = ZR[ZR.index("offline)    # offline RUN SERIAL"):ZR.index("live)       # live RUN DISK")]
        live = ZR[ZR.index("live)       # live RUN DISK"):ZR.index("record)     # record RUN NAME SERIAL")]
        self.assertRegex(off, r"(?m)^    backup new$")
        self.assertRegex(live, r"(?m)^    backup add$")
        self.assertIn('-r "$X/repo" --password-file "$X/repo-password"', ZR)
        self.assertNotIn("$RUN/repo", ZR)

    FAKE_RUSTIC = """#!/bin/bash
# rustic-bko for the tests: -r REPO ... init|backup|snapshots|check
while (($#)); do
    case $1 in
    -r) repo=$2; shift 2 ;;
    --password-file) shift 2 ;;
    init) mkdir -p "$repo"; echo init >>"$repo/log"; exit 0 ;;
    backup) n=$(grep -c . "$repo/log"); echo backup >>"$repo/log"
            printf '{\\n  "time": "x",\\n  "id": "%s"\\n}\\n' "$(printf '%064d' 0 | tr 0 "$n")"; exit "${FAIL:-0}" ;;
    snapshots) cat "$repo/log"; exit 0 ;;
    *) shift ;;
    esac
done
"""

    def backup_env(self, d):
        bin_ = Path(d, "backshot1", "zimaos-restore", "bin")
        bin_.mkdir(parents=True)
        r = bin_ / "rustic-bko"
        r.write_text(self.FAKE_RUSTIC)
        r.chmod(0o755)
        return Path(d, "backshot1", "zimaos-restore")

    def zr_backup(self, d, run, mode, env=None):
        body = f'RUN=$X/{run}; mkdir -p "$RUN"; backup {mode}; echo "rc=$?"'
        e = dict(os.environ, ZR_DRIVE=d, **(env or {}))
        return subprocess.run([BASH, "-c", ZR_FUNCS + "\n" + body], capture_output=True, text=True, timeout=30, env=e)

    def test_backup_shares_the_repository(self):
        with tempfile.TemporaryDirectory() as d:
            x = self.backup_env(d)
            r = self.zr_backup(d, "offline", "new")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertRegex(r.stdout, r"(?m)^ZR-BACKUP 11111111 ")
            self.assertEqual((x / "offline" / "snapshot-id").read_text().strip(), "1" * 64)
            pw = (x / "repo-password").read_text()
            self.assertRegex(pw, r"^[0-9a-f]{64}$")
            # live: the same repository, its password, a snapshot of its own.
            r = self.zr_backup(d, "live", "add")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((x / "live" / "snapshot-id").read_text().strip(), "2" * 64)
            self.assertEqual((x / "repo-password").read_text(), pw)
            self.assertEqual((x / "repo" / "log").read_text().split(), ["init", "backup", "backup"])
            # offline again: a new repository.
            r = self.zr_backup(d, "offline", "new")
            self.assertEqual((x / "repo" / "log").read_text().split(), ["init", "backup"])
            self.assertNotEqual((x / "repo-password").read_text(), pw)
            # live with no repository makes one.
            shutil.rmtree(x / "repo")
            r = self.zr_backup(d, "live", "add")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((x / "repo" / "log").read_text().split(), ["init", "backup"])
            # A failed backup leaves no snapshot ID behind.
            r = self.zr_backup(d, "live", "add", {"FAIL": "1"})
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("rustic-bko backup", r.stderr)
            self.assertFalse((x / "live" / "snapshot-id").exists())

    def test_loadcmd_pins_the_runs_snapshot(self):
        with tempfile.TemporaryDirectory() as d:
            run = Path(d, "backshot1", "zimaos-restore", "live")
            run.mkdir(parents=True)
            body = 'RUN=$X/live; loadcmd nvme0n1 nvme1n1; printf "%s\\n" "${LOAD[@]}"'
            e = dict(os.environ, ZR_DRIVE=d)
            r = subprocess.run([BASH, "-c", ZR_FUNCS + "\n" + body], capture_output=True, text=True, timeout=30, env=e)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("no snapshot ID in", r.stderr)
            (run / "snapshot-id").write_text("ab" * 32 + "\n")
            r = subprocess.run([BASH, "-c", ZR_FUNCS + "\n" + body], capture_output=True, text=True, timeout=30, env=e)
            self.assertEqual(r.returncode, 0, r.stderr)
            argv = r.stdout.splitlines()
            self.assertEqual(argv[argv.index("--snapshot") + 1], "ab" * 32 + ":/mnt/bko-zr-src")
            self.assertEqual(argv[argv.index("--repo") + 1], f"{d}/backshot1/zimaos-restore/repo")

    def test_steps(self):
        r = subprocess.run([BASH, "-c", ZR, "zr.sh", "nothing", "run"], capture_output=True, text=True, timeout=30,
                           env=dict(os.environ, ZR_DRIVE="/nonexistent"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("zr: no step nothing", r.stderr)
        r = subprocess.run([BASH, "-c", ZR, "zr.sh", "disks", "run"], capture_output=True, text=True, timeout=30,
                           env={k: v for k, v in os.environ.items() if k != "ZR_DRIVE"})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("ZR_DRIVE", r.stderr)
        for step in ("disks", "offline", "live", "record", "blank", "load"):
            self.assertRegex(ZR, rf"(?m)^{step}\)\s")


FAKE_DF = """#!/bin/sh
# df -Pk for the tests: FREE_KIB available.
echo "Filesystem 1024-blocks Used Available Capacity Mounted on"
echo "fake 99999999 0 ${FREE_KIB:-1024} 1% /"
"""


def fake_df(d):
    b = Path(d, "fakebin")
    b.mkdir()
    (b / "df").write_text(FAKE_DF)
    (b / "df").chmod(0o755)
    return str(b) + os.pathsep + os.environ["PATH"]


class Space(unittest.TestCase):
    """The early check: less free than the header's estimate is a harness stop."""

    def run_restore(self, d, phases, free_kib, image_mib=1):
        img, image, holt = Path(d, "test.img"), Path(d, "inst.img"), Path(d, "bko-holt")
        img.write_text("x")
        with open(image, "wb") as f:
            f.truncate(image_mib * 1048576)
        holt.write_text("#!/bin/sh\n")
        holt.chmod(0o755)
        env = dict(os.environ, PATH=fake_df(d), PHASES=phases, FREE_KIB=str(free_kib))
        return subprocess.run([BASH, str(QEMU), str(img), str(image), str(holt), str(Path(d, "w"))],
                              capture_output=True, text=True, timeout=30, env=env)

    def test_restore_estimate(self):
        # 256 records; bootstrap 512 + IMAGE + 512 and 3072; the stick's
        # overlay and the staged tools 512 + 512; offline 2048 + 2048 + 128 and 3072; live 2048 + 512 +
        # 128 and 1024 (MiB).
        for phases, need in (("bootstrap offline live", 256 + 512 + 1 + 512 + 3072 + 1024 + 4224 + 3072 + 2688 + 1024),
                             ("offline live", 256 + 1024 + 4224 + 3072 + 2688 + 1024), ("live", 256 + 1024 + 2688 + 1024),
                             ("bootstrap", 256 + 512 + 1 + 512 + 3072)):
            with tempfile.TemporaryDirectory() as d:
                r = self.run_restore(d, phases, 1024)
                self.assertEqual(r.returncode, 2, r.stderr)
                self.assertIn(f"needs {need} MiB (the header's estimate)", r.stderr)
                self.assertIn("HARNESS:", r.stderr)
        self.assertLess(256 + 512 + 1946 + 512 + 3072 + 1024 + 4224 + 3072 + 2688 + 1024, 20 * 1024)
        # Enough free: past the check (to the next missing thing).
        with tempfile.TemporaryDirectory() as d:
            r = self.run_restore(d, "offline live", 20 * 1048576)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertNotIn("the header's estimate", r.stderr)
            self.assertIn("run the bootstrap phase first", r.stderr)

    def test_bootstrap_estimate(self):
        with tempfile.TemporaryDirectory() as d:
            img, image = Path(d, "test.img"), Path(d, "inst.img")
            img.write_text("x")
            with open(image, "wb") as f:
                f.truncate(3 * 1048576)
            r = subprocess.run([BASH, str(BOOTSTRAP), str(img), str(image), str(Path(d, "w"))], capture_output=True, text=True,
                               timeout=30, env=dict(os.environ, PATH=fake_df(d), FREE_KIB="1024"))
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("HARNESS:", r.stderr)
            self.assertIn(f"needs {512 + 3 + 512 + 256 + 3072} MiB (the header's estimate)", r.stderr)

    def test_old_files_count_as_free(self):
        # room DIR MIB WHAT FILE...: an earlier run's files, replaced, are free.
        fn = re.search(r"(?ms)^room\(\) \{.*?^\}$", QTEXT).group(0)
        self.assertEqual(fn, re.search(r"(?ms)^room\(\) \{.*?^\}$", BOOTSTRAP.read_text()).group(0)
                         .replace('harness "', 'die "'))
        with tempfile.TemporaryDirectory() as d:
            old = Path(d, "old.qcow2")
            old.write_bytes(os.urandom(3 * 1048576))
            env = dict(os.environ, PATH=fake_df(d), FREE_KIB=str(2 * 1024))
            body = 'die() { echo "HARNESS: $*" >&2; exit 2; }\n' + fn + '\nroom "$1" 4 test "$2" "$1/none"; echo ok'
            r = subprocess.run([BASH, "-c", body, "x", d, str(old)], capture_output=True, text=True, timeout=30, env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(r.stdout.strip(), "ok")
            r = subprocess.run([BASH, "-c", body.replace("room \"$1\" 4", "room \"$1\" 6"), "x", d, str(old)],
                               capture_output=True, text=True, timeout=30, env=env)
            self.assertEqual(r.returncode, 2)
            self.assertIn("2 MiB free (+3 of an earlier run's), and test needs 6 MiB", r.stderr)

    def test_stick_is_the_bootstraps_over_test_img(self):
        self.assertIn('qemu-img create -q -f qcow2 -F qcow2 -b "$W/stick-key.qcow2" "$STICK" 16G', QTEXT)
        self.assertIn('"full-backing-filename"', QTEXT)
        self.assertIn("give the TEST_IMG the bootstrap phase had", QTEXT)
        self.assertNotIn("stick.img\" \"$STICK\"", QTEXT)


def meta(kind, **kw):
    """One path's fsmeta.py record (judge-test.py's)."""
    e = {"type": kind, "mode": 0o755 if kind == "dir" else 0o644, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "xattrs": {}}
    if kind == "file":
        e.update(size=3, sha256="ab", holes=False)
    if kind == "chardev":
        e["rdev"] = [0, 0]
    e.update(kw)
    return e


def zimaos_tree():
    """p7 and p8 as zimaos-restore-qemu.sh records them, under its scratch root."""
    return {".": meta("dir", mtime=100), "mnt": meta("dir", mtime=100), "var": meta("dir", mtime=100), "var/lib": meta("dir", mtime=100),
            "mnt/overlay": meta("dir"), "mnt/overlay/lost+found": meta("dir", mode=0o700),
            "mnt/overlay/upper_etc": meta("dir"), "mnt/overlay/upper_etc/hostname": meta("file"),
            "mnt/overlay/upper_etc/gone": meta("chardev", mode=0),
            "mnt/overlay/upper_etc/ssh": meta("dir"), "mnt/overlay/upper_etc/ssh/sshd_config": meta("file", sha256="cd"),
            "mnt/overlay/work_etc": meta("dir"), "mnt/overlay/work_etc/work": meta("dir", mode=0),
            "mnt/overlay/.etc-state": meta("dir"), "mnt/overlay/.etc-state/state.json": meta("file", sha256="ef"),
            "var/lib/casaos_data": meta("dir"), "var/lib/casaos_data/lost+found": meta("dir", mode=0o700),
            "var/lib/casaos_data/.ssh": meta("dir", mode=0o700), "var/lib/casaos_data/.ssh/authorized_keys": meta("file", mode=0o600),
            "var/lib/casaos_data/.log": meta("dir"), "var/lib/casaos_data/.log/journal": meta("file", sha256="01")}


def restored(src, live=True):
    """What the restore leaves: work_etc empty (live), load's log on p8, and a
    scratch root of the recording's own."""
    a = copy.deepcopy(src)
    for p in ("mnt", "var", "var/lib", "."):
        a[p] = dict(a[p], mtime=200, atime=200)
    if live:
        del a["mnt/overlay/work_etc/work"]
    a["var/lib/casaos_data/.bko-holt"] = meta("dir")
    a["var/lib/casaos_data/.bko-holt/load.log"] = meta("file")
    a["var/lib/casaos_data"] = dict(a["var/lib/casaos_data"], mtime=300)
    return a


class JudgeFs(unittest.TestCase):
    def judge(self, before, after, *extra, after_src=None):
        with tempfile.TemporaryDirectory() as tmp:
            s, t, a = (os.path.join(tmp, n) for n in ("src.json", "dst.json", "after.json"))
            for path, d in ((s, before), (t, after), (a, after_src)):
                if d is not None:
                    Path(path).write_text(json.dumps(d))
            args = list(extra) + (["--churn", a] if after_src is not None else [])
            r = subprocess.run([sys.executable, "-I", str(JUDGE), "fs", str(FSMETA), s, t, *args],
                               capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def test_a_restore_passes(self):
        for live in (True, False):
            rc, out = self.judge(zimaos_tree(), restored(zimaos_tree(), live))
            self.assertEqual(rc, 0, out)
            self.assertIn("0 differences", out)
            self.assertIn("ZimaOS: nothing excused but work_etc's contents and load's log on p8", out)

    def test_whiteout_links_and_sockets(self):
        # What no archiver keeps, as judge.py fs excuses it: a whiteout's
        # hard link to work/work/#N, a socket.
        src = zimaos_tree()
        src["mnt/overlay/upper_etc/gone"] = dict(src["mnt/overlay/upper_etc/gone"], links=2)
        src["var/lib/casaos_data/sock"] = meta("socket")
        rc, out = self.judge(src, restored(zimaos_tree()))
        self.assertEqual(rc, 0, out)
        self.assertIn("relink regular files only", out)
        self.assertIn("no archiver restores one", out)

    def test_judge_py_has_no_zimaos_rule(self):
        # The rules live here: judge.py fs fails the same restore.
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "s.json"), os.path.join(tmp, "t.json")
            Path(s).write_text(json.dumps(zimaos_tree()))
            Path(t).write_text(json.dumps(restored(zimaos_tree())))
            r = subprocess.run([sys.executable, "-I", str(HOLT_JUDGE), "fs", str(FSMETA), s, t], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)

    def test_only_work_etcs_contents(self):
        for path, change in (("mnt/overlay/work_etc", {"mode": 0o700}), ("mnt/overlay/work_etc", {"mtime": 9}),
                             ("mnt/overlay/upper_etc/hostname", {"sha256": "zz"}),
                             ("mnt/overlay/upper_etc/gone", {"type": "file", "size": 0, "sha256": "e3", "holes": False}),
                             ("mnt/overlay/.etc-state/state.json", {"mtime": 5}),
                             ("var/lib/casaos_data", {"mode": 0o700}),
                             ("var/lib/casaos_data/.ssh/authorized_keys", {"mode": 0o644}),
                             ("var/lib/casaos_data/.log/journal", {"atime": 7})):
            dst = restored(zimaos_tree())
            dst[path] = dict(dst[path], **change)
            rc, out = self.judge(zimaos_tree(), dst)
            self.assertEqual(rc, 1, f"{path} {change}: {out}")
            self.assertIn("DIFF", out)
        dst = restored(zimaos_tree())
        del dst["mnt/overlay/upper_etc/ssh/sshd_config"]
        rc, out = self.judge(zimaos_tree(), dst)
        self.assertEqual(rc, 1, out)
        dst = restored(zimaos_tree())
        dst["mnt/overlay/upper_etc/new"] = meta("file")
        rc, out = self.judge(zimaos_tree(), dst)
        self.assertEqual(rc, 1, out)

    def test_needs_a_zimaos_tree(self):
        src = zimaos_tree()
        del src["mnt/overlay/upper_etc"]
        rc, out = self.judge(src, src)
        self.assertEqual(rc, 1, out)
        self.assertIn("not a ZimaOS tree", out)

    def test_churn(self):
        src = zimaos_tree()
        after = copy.deepcopy(src)
        after["var/lib/casaos_data/.log/journal"] = dict(after["var/lib/casaos_data/.log/journal"], sha256="02", mtime=4)
        after["var/lib/casaos_data/.log/new.log"] = meta("file")
        dst = restored(src)
        dst["var/lib/casaos_data/.log/journal"] = after["var/lib/casaos_data/.log/journal"]
        dst["var/lib/casaos_data/.log/new.log"] = meta("file")
        rc, out = self.judge(src, dst, after_src=after)
        self.assertEqual(rc, 0, out)
        self.assertIn("2 paths changed on the running source during the live backup", out)
        self.assertIn("changed on the running ZimaOS while the live backup read it", out)
        # Without the after record those are real.
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        # A path that didn't change on the source still counts.
        dst["mnt/overlay/upper_etc/hostname"] = dict(dst["mnt/overlay/upper_etc/hostname"], sha256="zz")
        rc, out = self.judge(src, dst, after_src=after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: mnt/overlay/upper_etc/hostname", out)
        # An unchanged source excuses nothing more.
        rc, out = self.judge(src, restored(src), after_src=src)
        self.assertEqual(rc, 0, out)
        self.assertIn("0 paths changed on the running source", out)


class JudgeEtc(unittest.TestCase):
    @staticmethod
    def etc():
        return {".": meta("dir"), "hostname": meta("file"), "ssh": meta("dir"), "ssh/sshd_config": meta("file", sha256="cd"),
                "ssh/ssh_host_ed25519_key": meta("file", mode=0o600), "resolv.conf": meta("symlink", target="/run/resolv.conf"),
                "adjtime": meta("file", sha256="a1")}

    def judge(self, *recs, churn=None):
        with tempfile.TemporaryDirectory() as tmp:
            paths = []
            for i, d in enumerate(list(recs) + list(churn or [])):
                p = os.path.join(tmp, f"{i}.json")
                Path(p).write_text(json.dumps(d))
                paths.append(p)
            args = paths[:2] + (["--churn"] + paths[2:] if churn else [])
            r = subprocess.run([sys.executable, "-I", str(JUDGE), "etc", str(FSMETA), *args],
                               capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout + r.stderr

    def test_times_not_judged(self):
        dst = self.etc()
        dst["hostname"] = dict(dst["hostname"], mtime=9, atime=9)
        dst["ssh"] = dict(dst["ssh"], mtime=9)
        rc, out = self.judge(self.etc(), dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("not judged (mtime)", out)
        self.assertIn("0 differences in /etc's content", out)

    def test_content_mode_owner_held(self):
        for path, change in (("hostname", {"sha256": "zz"}), ("ssh/ssh_host_ed25519_key", {"mode": 0o644}),
                             ("ssh/sshd_config", {"uid": 1}), ("resolv.conf", {"target": "/etc/x"})):
            dst = self.etc()
            dst[path] = dict(dst[path], **change)
            rc, out = self.judge(self.etc(), dst)
            self.assertEqual(rc, 1, f"{path}: {out}")
        dst = self.etc()
        del dst["adjtime"]
        rc, out = self.judge(self.etc(), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: adjtime", out)

    def test_churn(self):
        a, b = self.etc(), self.etc()
        b["adjtime"] = dict(b["adjtime"], sha256="a2")
        dst = self.etc()
        dst["adjtime"] = dict(dst["adjtime"], sha256="a3")
        rc, out = self.judge(self.etc(), dst, churn=[a, b])
        self.assertEqual(rc, 0, out)
        self.assertIn("a boot's own (--churn) content: 1: adjtime", out)
        dst["hostname"] = dict(dst["hostname"], sha256="zz")
        rc, out = self.judge(self.etc(), dst, churn=[a, b])
        self.assertEqual(rc, 1, out)

    def test_usage(self):
        for args in (["etc", str(FSMETA), "a"], ["fs", str(FSMETA), "a", "b", "--churn"], ["etc", str(FSMETA), "a", "b", "--churn", "c"],
                     ["fs", str(FSMETA), "a", "b", "--zimaos"], ["zimaos-etc", str(FSMETA), "a", "b"], []):
            r = subprocess.run([sys.executable, "-I", str(JUDGE), *args], capture_output=True, text=True, timeout=60)
            self.assertNotEqual(r.returncode, 0, args)
            self.assertIn("usage: zimaos-judge.py fs", r.stderr)


DRIVER = TESTVM / "realworld" / "backshot1" / "backshot1"
BS1_ZIMAOS = TESTVM / "realworld" / "backshot1" / "bs1-zimaos"


def qfn(name, text=QTEXT):
    """A function of TEXT (the script's, by default), from `NAME() {` to its closing brace."""
    m = re.search(rf"(?ms)^{re.escape(name)}\(\) \{{.*?^\}}$", text)
    assert m, f"no {name}() in the text"
    return m.group(0)


def bs1_section():
    return QTEXT[QTEXT.index("# --- bs1 "):QTEXT.rindex('if ((${#fails[@]})); then')]


@unittest.skipUnless(BASH, "needs bash")
class Bs1(unittest.TestCase):
    """The bs1 phase: BackShot1's ZimaOS lane rehearsed by its own driver."""

    def test_after_the_other_phases(self):
        for a, b in (("# --- offline", "# --- live"), ("# --- live", "# --- bs1 "), ("# --- bs1 ", "echo PASS")):
            self.assertLess(QTEXT.index(a), QTEXT.index(b))
        self.assertIn("DRIVER=$HERE/backshot1/backshot1", QTEXT)
        self.assertTrue(DRIVER.is_file())

    def test_driver_words_in_order(self):
        sec = bs1_section()
        steps = re.findall(r"(?m)^\s*bs1_(?:step|wait_host) (\d\d)-(\S+)(.*?)(?: \|\| .*)?$", sec)
        self.assertEqual([(n, w, a.strip()) for n, w, a in steps], [
            ("01", "to-stick", "to-stick --no-drive"),
            ("02", "stage", 'stage --rescue "$BS1/tools"'),
            ("03", "reboot", "reboot"),
            ("04", "wait-host", ""),
            ("05", "phase1-offline", "phase1-offline"),
            ("06", "to-stick", "to-stick --no-drive"),
            ("07", "plan", 'plan "$run"'),
            ("08", "phase2", 'phase2 "$run"'),
            ("09", "verify-disk", 'verify-disk "$run"'),
            ("10", "reboot", "reboot"),
            ("11", "wait-host", ""),
            ("12", "boot-check", 'boot-check "$run"'),
            ("13", "cycle-offline", 'cycle-offline "$run" 1 --erase-serial "$SERIAL"'),
        ])
        self.assertIn("bs1_step \"$1\" wait-host", qfn("bs1_wait_host"))
        # Round 1 is cycle-offline's round, word for word.
        drv = DRIVER.read_text()
        cyc = drv[drv.index("\ncycle-offline)"):]
        self.assertIn('"$0" to-stick --no-drive', cyc)
        loop = re.search(r"for step in ([a-z0-9 -]+); do", cyc).group(1).split()
        self.assertEqual(loop, ["plan", "phase2", "verify-disk", "reboot", "wait-host", "boot-check"])
        self.assertEqual([w for n, w, _ in steps if "06" <= n <= "12"], ["to-stick"] + loop)
        # Each word the phase runs is one of the driver's.
        for w in ("to-stick", "stage", "reboot", "wait-host", "phase1-offline", "plan", "phase2", "verify-disk",
                  "boot-check", "cycle-offline", "find-rescue"):
            self.assertRegex(drv, rf"(?m)^{re.escape(w)}\)$")
        # Every word that fails is a FAIL, and ends the phase but for boot-check
        # (the restored ZimaOS is up: the rest is still checked).
        self.assertEqual(len(re.findall(r"\|\| return 0$", sec, re.M)), 13)
        self.assertIn('bs1_step 12-boot-check boot-check "$run" || true', sec)
        self.assertIn('fails+=("bs1:$1")', qfn("bs1_step"))

    def test_driver_env(self):
        d = qfn("drv")
        for want in ('PATH="$BS1/bin:$PATH"', 'BS1_CONF="$BS1/qemu.conf"', 'BS1_KEYS="$BS1/keys"', 'BS1_STATE="$BS1/state"',
                     "BS1_HOST=127.0.0.1", "BS1_PREFIX=127.0.0", 'BS1_LOCK_DIR="$BS1/lock"', 'BS1_RUNS_DIR="$BS1/saved"', 'TMPDIR="$BS1/tmp"', 'timeout -k 60 "${BS1_STEP_LIMIT:-10800}" "$DRIVER"',
                     "</dev/null"):
            self.assertIn(want, d)
        # Each knob is the driver's own.
        drv = DRIVER.read_text()
        for want in ("${BS1_CONF:-", "${BS1_HOST:-", "${BS1_STATE:-", "${BS1_KEYS:-", "${BS1_PREFIX:-}", "${BS1_LOCK_DIR:-", "${BS1_RUNS_DIR:-",
                     "HostKeyAlias=bs1-thinkpad"):
            self.assertIn(want, drv)
        # No bs1-zimaos knob forced: its waits, ages and paths are as on the A100.
        for knob in ("BS1_ZIMAOS_WAIT", "BS1_ZIMAOS_LIVE_AGE", "ZIMAOS_GRUBENV", "STICK_MARKER", "BS1_EFI"):
            self.assertNotIn(knob, QTEXT)
        # The stick plugged in, not first to boot; the source an overlay; the NVRAM a copy.
        self.assertRegex(QTEXT, r'bs1stick\) d\+=\(-drive "if=none,id=stick,format=qcow2,file=\$STICK,\$z" -device "usb-storage,bus=usb\.0,drive=stick,serial=BKOSTICK"\)')
        self.assertRegex(QTEXT, r'bs1src\) d\+=\(-drive "if=none,id=src,format=qcow2,file=\$BS1SRC,\$z" -device "nvme,drive=src,serial=\$SERIAL"\)')
        self.assertIn('qemu-img create -q -f qcow2 -F qcow2 -b "$INTERNAL" "$BS1SRC"', QTEXT)
        self.assertIn('cp "$W/vars.fd" "$BS1VARS"', QTEXT)
        self.assertIn('-drive "if=pflash,format=raw,unit=1,file=$VARS"', QTEXT)
        self.assertEqual(QTEXT.count("bootindex="), 1)

    def setup_env(self, d):
        """bs1_setup run in D, with a fake K, HOLT and real ssh/scp; returns BS1."""
        k = Path(d, "keys")
        k.mkdir()
        for f in ("id_ed25519", "ssh_host_ed25519_key"):
            (k / f).write_text("PRIVATE " + f + "\n")
        (k / "id_ed25519.pub").write_text("ssh-ed25519 AAAAuser zimaos-bootstrap-qemu\n")
        (k / "ssh_host_ed25519_key.pub").write_text("ssh-ed25519 AAAAhost root@zimaos-bootstrap-qemu\n")
        fb = Path(d, "real")
        fb.mkdir()
        # The real ssh and scp: each call logged (FAKE_LOG); the shim's
        # stick probe answers yes only with FAKE_STICK set (else ZimaOS is up:
        # no backotter there).
        for n in ("ssh", "scp"):
            (fb / n).write_text("#!/bin/sh\n"
                                f'[ -z "$FAKE_LOG" ] || echo "{n} $*" >>"$FAKE_LOG"\n'
                                'case " $* " in *" backotter@127.0.0.1 test -e /cdrom/.disk/backotter.json "*)\n'
                                '    [ -n "$FAKE_STICK" ] || exit 1; exit 0 ;;\n'
                                'esac\n'
                                f'echo "REAL-{n} $*"\n')
            (fb / n).chmod(0o755)
        holt = Path(d, "bko-holt")
        holt.write_text("#!/bin/sh\n")
        holt.chmod(0o755)
        m = re.search(r"(?m)^    MAC=\$\((.*)\)$", QTEXT).group(1)
        body = "\n".join([
            'die() { echo "HARNESS: $*" >&2; exit 2; }',
            f'W={d}/w K={k} HOLT={holt} PORT=2973 SERIAL=BKOZIMATEST BIG=mybig512 DRIVER={DRIVER}',
            re.search(r"(?m)^ZHOST=\S+", QTEXT).group(0),
            "BS1=$W/bs1",
            f"MAC=$({m})",
            qfn("bs1_setup"), "bs1_setup", 'echo "MAC $MAC"'])
        r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30,
                           env=dict(os.environ, PATH=f"{fb}{os.pathsep}{os.environ['PATH']}"))
        self.assertEqual(r.returncode, 0, r.stderr)
        return Path(d, "w", "bs1"), r.stdout

    def test_setup(self):
        drv = DRIVER.read_text()
        macs = re.search(r'(?m)^USB_MACS="([^"]*)"', drv).group(1).split()
        with tempfile.TemporaryDirectory() as d:
            b, out = self.setup_env(d)
            self.assertIn(f"MAC {macs[0]}", out)
            # The conf: the bootstrap's ZimaOS (zimaos-bootstrap-qemu.sh's HOST and serial), the fake mybig512.
            conf = (b / "qemu.conf").read_text()
            for want in ("SOURCE_HOST=zimatest", "INTERNAL_SERIAL=BKOZIMATEST", "BACKUP_LABEL=mybig512", "BACKUP_FSTYPE=xfs"):
                self.assertIn(want + "\n", conf)
            self.assertIn("HOST=zimatest", BOOTSTRAP.read_text())
            r = subprocess.run([BASH, "-c", f'. {b}/qemu.conf; echo "$SOURCE_HOST $INTERNAL_SERIAL $BACKUP_LABEL"'],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout.strip(), "zimatest BKOZIMATEST mybig512")
            # The keys where the driver looks, its alias pinned to the bootstrap's host key.
            self.assertEqual((b / "keys/known_hosts").read_text(), "bs1-thinkpad ssh-ed25519 AAAAhost\n")
            for f in ("id_ed25519", "ssh_host_ed25519_key"):
                self.assertEqual(stat.S_IMODE((b / "keys" / f).stat().st_mode), 0o600)
            for f in ("id_ed25519.pub", "ssh_host_ed25519_key.pub"):
                self.assertTrue((b / "keys" / f).is_file())
            # ssh and scp to QEMU's port, under timeout.
            for n in ("ssh", "scp"):
                self.assertIn("timeout --foreground", (b / "bin" / n).read_text())
                r = subprocess.run([str(b / "bin" / n), "-o", "BatchMode=yes", "root@127.0.0.1", "true"], capture_output=True,
                                   text=True, timeout=30)
                self.assertEqual(r.stdout.strip(), f"REAL-{n} -o Port=2973 -o BatchMode=yes root@127.0.0.1 true")
            # find-rescue's sweep: ping answers at once; the driver's own
            # neigh_table reads the ARP shim as the stick at its first MAC.
            self.assertEqual(subprocess.run([str(b / "bin/ping"), "-c", "1", "127.0.0.9"], timeout=30).returncode, 0)
            r = subprocess.run([BASH, "-c", qfn("neigh_table", drv) + "\nneigh_table"], capture_output=True, text=True, timeout=30,
                               env=dict(os.environ, PATH=f"{b}/bin{os.pathsep}{os.environ['PATH']}"))
            self.assertEqual(r.stdout, f"127.0.0.1 {macs[0]}\n", r.stderr)
            # What stage --rescue sends: this branch's bko-holt.
            self.assertEqual(os.path.realpath(b / "tools/bko-holt"), os.path.realpath(Path(d, "bko-holt")))
            self.assertFalse((b / "tools/rustic-bko").exists())
            for sub in ("state", "tmp"):
                self.assertTrue((b / sub).is_dir())

    def test_ssh_shim_tries_no_root_login_on_the_stick(self):
        # Rehearsal 4 (2026-12-13): the driver's root@HOST tries reached the
        # stick at the shared port; its sshd's invalid-user penalty then shut
        # phase2's own login out ("Connection closed by 127.0.0.1 port 2973").
        with tempfile.TemporaryDirectory() as d:
            b, _ = self.setup_env(d)
            shim = b / "bin/ssh"
            log = Path(d, "calls")
            probe = "ssh -o Port=2973 -o BatchMode=yes -i k backotter@127.0.0.1 test -e /cdrom/.disk/backotter.json"

            def run(*args, stick=False):
                log.write_text("")
                env = dict(os.environ, FAKE_LOG=str(log))
                env.pop("FAKE_STICK", None)
                if stick:
                    env["FAKE_STICK"] = "1"
                r = subprocess.run([str(shim), *args], capture_output=True, text=True, timeout=30, env=env)
                return r, log.read_text().splitlines()

            # The stick answers: no root login at all, ssh's 255 as a refused login.
            r, calls = run("-o", "BatchMode=yes", "-i", "k", "root@127.0.0.1", "true", stick=True)
            self.assertEqual(r.returncode, 255)
            self.assertEqual(r.stdout, "")
            self.assertIn("root@127.0.0.1: Permission denied", r.stderr)
            self.assertIn("no root login tried", r.stderr)
            # The probe: the driver's options before the destination, not its command.
            self.assertEqual(calls, [probe])
            # ZimaOS answers (no backotter there): the probe, then root's own login.
            r, calls = run("-o", "BatchMode=yes", "-i", "k", "root@127.0.0.1", "cat /proc/sys/kernel/hostname")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(calls, [probe, "ssh -o Port=2973 -o BatchMode=yes -i k root@127.0.0.1 cat /proc/sys/kernel/hostname"])
            self.assertEqual(r.stdout, "REAL-ssh -o Port=2973 -o BatchMode=yes -i k root@127.0.0.1 cat /proc/sys/kernel/hostname\n")
            # The stick's own login, and any other: straight through, no probe.
            for who in ("backotter@127.0.0.1", "root@127.0.0.2"):
                r, calls = run("-o", "BatchMode=yes", who, "true", stick=True)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(calls, [f"ssh -o Port=2973 -o BatchMode=yes {who} true"])
            # A command word that merely reads root@127.0.0.1 isn't the destination.
            r, calls = run("-o", "BatchMode=yes", "backotter@127.0.0.1", "echo", "root@127.0.0.1", stick=True)
            self.assertEqual(calls, ["ssh -o Port=2973 -o BatchMode=yes backotter@127.0.0.1 echo root@127.0.0.1"])
            # scp keeps no such rule (the driver copies to root only while the installed system is up).
            self.assertNotIn("backotter.json", (b / "bin/scp").read_text())
            # The shim as written passes shellcheck.
            if shutil.which("shellcheck"):
                r = subprocess.run(["shellcheck", "-s", "bash", str(shim)], capture_output=True, text=True, timeout=120)
                self.assertEqual(r.returncode, 0, r.stdout)
        # The harness's own power-off asks the stick's login first.
        off = qfn("bs1_off")
        self.assertLess(off.index("on backotter true"), off.index("on root true"))

    def test_net_falls_back_to_the_prefix(self):
        # net_cidr: nothing from ZimaOS (no NIC with one of MACS in QEMU),
        # so BS1_PREFIX; net_sweeps sweeps its /24.
        drv = DRIVER.read_text()
        body = "on_host() { return 1; }\nSTATE=$1\n" + qfn("net_cidr", drv) + "\n" + qfn("net_sweeps", drv) + "\nnet_sweeps $(net_cidr)"
        with tempfile.TemporaryDirectory() as d:
            r = subprocess.run([BASH, "-c", body, "x", d], capture_output=True, text=True, timeout=30,
                               env=dict(os.environ, BS1_PREFIX="127.0.0"))
        self.assertEqual(r.stdout, "127.0.0\n", r.stderr)

    def test_baseline(self):
        # restored_checks' source records from the run's zimaos.txt (bs1-zimaos's zimaos_baseline).
        z = "\n".join(["format 1", "disk nvme0n1", "gpt p1 Partition name: 'casaos-boot'", "fat uuid 1234-ABCD",
                       "grubenv ORDER=A B", "grubenv A_OK=1", "grubenv A_TRY=0", "grubenv B_OK=0", "grubenv MACHINE_ID=abc",
                       "raw p1 134217728 aa", "generation 2", "generation 10", "hostname zimatest", "helper 1"]) + "\n"
        with tempfile.TemporaryDirectory() as d:
            run = Path(d, "bs1/state/zimaos/runs/zimaos-1.8.1-20261213-010203")
            run.mkdir(parents=True)
            (run / "zimaos.txt").write_text(z)
            r = subprocess.run([BASH, "-c", f"BS1={d}/bs1\n" + qfn("bs1_baseline") + "\nbs1_baseline zimaos-1.8.1-20261213-010203 && echo ok; bs1_baseline none || echo no"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout, "ok\nno\n", r.stderr)
            b = Path(d, "bs1")
            self.assertEqual((b / "src-grubenv.txt").read_text(), "ORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nMACHINE_ID=abc\n")
            self.assertEqual((b / "src-hostname.txt").read_text(), "zimatest\n")
            self.assertEqual((b / "src-helper.txt").read_text(), "1\n")
            self.assertEqual((b / "src-generations.txt").read_text(), "10\n2\n")
        # zimaos_baseline writes those lines.
        zb = qfn("zimaos_baseline", BS1_ZIMAOS.read_text())
        for want in ('"hostname ', '"helper ', "sed 's/^/generation /'"):
            self.assertIn(want, zb)
        self.assertIn("sed 's/^/grubenv /'", qfn("disk_facts", BS1_ZIMAOS.read_text()))

    def test_rounds(self):
        rnd = qfn("bs1_round")
        for want in ("grep -q 'BOOT: PASS'", 'restored_checks "$n" bs1 "$e"', 'nvram_checks "$n" "$e"', "BKO rescue", "$EFICOUNT",
                     "ls -1A /mnt/overlay/.etc-state/generations", "state/zimaos/runs/$2/entry"):
            self.assertIn(want, rnd)
        sec = bs1_section()
        self.assertIn('bs1_round 1 "$run" 12-boot-check.log', sec)
        self.assertIn('bs1_round 2 "$run" 13-cycle-offline.log', sec)
        # The second round against the first: the entry count holds, A_TRY doesn't build up.
        self.assertIn('"$BS1/entries-round1.txt" "$BS1/entries-round2.txt"', sec)
        self.assertIn("same_lines \"$BS1/round1-grubenv.txt\" \"$BS1/round2-grubenv.txt\" '^(ORDER|A_OK|A_TRY|B_OK|B_TRY)='", sec)
        # cycle's count, as the driver's efi_entry_count has it.
        drv = DRIVER.read_text()
        self.assertIn("Boot[0-9A-F][0-9A-F][0-9A-F][0-9A-F]-8be4df61-93ca-11d2-aa0d-00e098032b8c", qfn("efi_entry_count", drv))
        self.assertIn("Boot[0-9A-F][0-9A-F][0-9A-F][0-9A-F]-8be4df61-93ca-11d2-aa0d-00e098032b8c$", QTEXT)
        # Each ZimaOS boot records whether it mounted the stick or the drive.
        self.assertEqual(len(re.findall(r"(?m)^    bs1_boot bs1-", sec)), 3)
        self.assertIn('bs1_mounts "$n"', rnd)
        self.assertIn('TRAN | awk \'$2 == "usb"', QTEXT)
        # The phase checks the staged bko-holt is HOLT, and the run's name.
        self.assertIn("the drive's backshot1/bin/bko-holt is HOLT (SHA-256)", sec)
        self.assertIn(r"^zimaos-1\.8\.1-[0-9]{8}-[0-9]{6}$", sec)

    def test_round_check_helpers(self):
        # bs1_round's NVRAM and generation checks on records as ZimaOS gives them.
        nv = "BootCurrent: 0003\nBootOrder: 0003,0001,0004\nBoot0001* UEFI QEMU USB HARDDRIVE\nBoot0003* ZimaOS\tHD(1,GPT,x)/File(\\EFI\\BOOT\\BOOTX64.EFI)\nBoot0004 BKO rescue\tHD(2,GPT,y)\n"
        with tempfile.TemporaryDirectory() as d:
            Path(d, "efibootmgr-bs1-round1.txt").write_text(nv)
            body = "\n".join([f"W={d}", "fails=()", qfn("check"), qfn("nvram_checks"),
                              'nvram_checks bs1-round1 0003',
                              "check one-bko test \"$(grep -cE '^Boot[0-9A-F]{4}\\*? BKO rescue' \"$W/efibootmgr-bs1-round1.txt\")\" -le 1",
                              'echo "fails ${#fails[@]}"'])
            r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30)
            self.assertIn("fails 0", r.stdout, r.stdout + r.stderr)
            Path(d, "efibootmgr-bs1-round1.txt").write_text(nv + "Boot0005* BKO rescue\tHD(2,GPT,y)\n")
            r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30)
            self.assertIn("FAIL  one-bko", r.stdout)

    def test_space(self):
        # bs1: the drive's stage and repository 2048 + 2048, its backshot1/
        # 256, the stick's three boots 256, records 128 (WORK_DIR); the
        # overlay 3072 in the room of the offline phase's target, deleted
        # first (KEEP_DISKS=1 keeps it: 3072 more).
        base = 256 + 512 + 1 + 512 + 3072 + 1024 + 4224 + 3072
        bs1 = 2048 + 2048 + 256 + 256 + 128
        for phases, env, need in ((None, {}, base + bs1), ("bootstrap offline bs1", {}, base + bs1),
                                  ("bootstrap offline bs1", {"KEEP_DISKS": "1"}, base + bs1 + 3072),
                                  ("bs1", {}, 256 + 1024 + bs1 + 3072),
                                  ("bootstrap offline live bs1", {}, base + 2688 + 1024 + bs1)):
            with tempfile.TemporaryDirectory() as d:
                img, image, holt = Path(d, "test.img"), Path(d, "inst.img"), Path(d, "bko-holt")
                img.write_text("x")
                with open(image, "wb") as f:
                    f.truncate(1048576)
                holt.write_text("#!/bin/sh\n")
                holt.chmod(0o755)
                path = fake_df(d)
                Path(d, "fakebin", "bsdtar").write_text("#!/bin/sh\n")
                Path(d, "fakebin", "bsdtar").chmod(0o755)
                e = {k: v for k, v in os.environ.items() if k not in ("PHASES", "KEEP_DISKS")}
                e.update(PATH=path, FREE_KIB="1024", **env)
                if phases:
                    e["PHASES"] = phases
                r = subprocess.run([BASH, str(QEMU), str(img), str(image), str(holt), str(Path(d, "w"))],
                                   capture_output=True, text=True, timeout=30, env=e)
                self.assertEqual(r.returncode, 2, r.stderr)
                self.assertIn(f"needs {need} MiB (the header's estimate)", r.stderr, (phases, env))
        # The default within --reserve 20 10 (IMAGE 1946 MiB, as the header's).
        self.assertLess(base - 1 + 1946 + bs1, 20 * 1024)
        self.assertIn("about 18.9\n# GiB for the default", QTEXT)
        self.assertIn("--reserve 24 10 then", QTEXT)

    def test_drive_holds_what_bs1_zimaos_asks(self):
        # The bootstrap's fake mybig512: one BIG_GIB XFS partition at 1 MiB in
        # a sparse file, its GPT's backup header after it; the restore's
        # BIG_GIB the same.
        b = BOOTSTRAP.read_text()
        self.assertIn("BIG_GIB=40 ", b)
        self.assertIn("BIG=mybig512 BIG_GIB=40 ", QTEXT)
        self.assertIn('truncate -s "${BIG_GIB}G" "$W/$BIG.part"', b)
        self.assertIn('truncate -s "$((BIG_GIB * 1024 + 2))M" "$W/$BIG.raw"', b)
        self.assertIn('<<<"start=2048,size=$((BIG_GIB * 2097152)),type=L"', b)
        self.assertIn("conv=notrunc,sparse", b)
        self.assertNotRegex(b, r"truncate -s 12G|12290M|size=25165824")
        gib = 40
        part = gib * 2097152
        self.assertEqual(part * 512, gib << 30)
        self.assertGreaterEqual((gib * 1024 + 2) * 2048 - (2048 + part), 33)   # the backup GPT
        # bs1-zimaos backup's ask in rehearsal 3 (cinqcent, 2026-12-13):
        # p1-p7 twice at their full size, p8's in use; the drive's XFS then
        # had 12 GiB less 8328 MiB free in use (the seed, offline's
        # repository, bs1's tools; the log's 64 MiB within it).
        raw = (128 + 24 + 6144 + 24 + 6144 + 8 + 96)
        ask = 28045
        self.assertEqual(ask - 2 * raw, 2909)
        in_use = 12 * 1024 - 8328
        self.assertGreater(gib * 1024 - in_use, ask + 4096)        # room to spare, the live phase's too
        self.assertIn("p1-p7 twice: staged, then in the repository", BS1_ZIMAOS.read_text())
        # What lands, not the ask, is what the RAM disk holds: bs1's peak
        # in the header, within --reserve 20.
        head = QTEXT.split("\nset -euo pipefail\n", 1)[0]
        self.assertIn("2.0 + 5.4 + 4.0 + 3.0 + the stick's and the records ~0.9, ~15.3\n# GiB, within --reserve 20", head)
        self.assertLess(2.0 + 5.4 + 4.0 + 3.0 + 0.9, 20)

    def drive_run(self, d, big_bytes):
        img, holt = Path(d, "test.img"), Path(d, "bko-holt")
        img.write_text("x")
        holt.write_text("#!/bin/sh\n")
        holt.chmod(0o755)
        w = Path(d, "w")
        (w / "keys").mkdir(parents=True)
        for f in ("internal.qcow2", "vars.fd", "stick-key.qcow2", "keys/id_ed25519", "keys/id_ed25519.pub",
                  "keys/known_hosts", "keys/ssh_host_ed25519_key", "keys/ssh_host_ed25519_key.pub"):
            (w / f).write_text("x")
        with open(w / "mybig512.raw", "wb") as f:
            f.truncate(big_bytes)
        path = fake_df(d)
        Path(d, "fakebin", "bsdtar").write_text("#!/bin/sh\n")
        Path(d, "fakebin", "bsdtar").chmod(0o755)
        e = {k: v for k, v in os.environ.items() if k not in ("PHASES", "KEEP_DISKS", "DISK_DIR")}
        e.update(PATH=path, FREE_KIB=str(64 << 20), PHASES="bs1")
        return subprocess.run([BASH, str(QEMU), str(img), "-", str(holt), str(w)], capture_output=True, text=True, timeout=30, env=e)

    def test_a_small_drive_stops_bs1(self):
        # An earlier bootstrap's 12 GiB drive: a harness stop before any boot
        # (the stick's overlay not made yet).
        with tempfile.TemporaryDirectory() as d:
            r = self.drive_run(d, 12290 << 20)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("HARNESS: the fake mybig512 is 12290 MiB, and bs1-zimaos backup asks for ~28 GiB free on it", r.stderr)
            self.assertIn("run the bootstrap phase again (PHASES), which makes it 40 GiB, sparse", r.stderr)
            self.assertFalse(Path(d, "w", "stick-restore.qcow2").exists())
        # The bootstrap's 40 GiB (sparse here too): past it, to the stick's check.
        with tempfile.TemporaryDirectory() as d:
            r = self.drive_run(d, (40 * 1024 + 2) << 20)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertNotIn("the fake mybig512 is", r.stderr)
            self.assertIn("isn't over", r.stderr)
        # Only with bs1 in PHASES.
        guard = QTEXT[QTEXT.index('if has bs1; then\n    for f in "$K/id_ed25519.pub"'):QTEXT.index('rm -f "$STICK"\n')]
        self.assertIn("((big >= BIG_GIB << 30))", guard)

    def test_target_and_disks(self):
        sec = bs1_section()
        self.assertIn('if [[ ${KEEP_DISKS:-} != 1 && ${#fails[@]} == 0 ]]; then\n            rm -f "$TARGET"', sec)
        self.assertIn('room "$D" 3072 "bs1\'s overlay beside target.qcow2 (kept)" "$BS1SRC"', sec)
        tail = QTEXT[QTEXT.rindex('if ((${#fails[@]})); then'):]
        for f in ('"$BS1SRC"', '"$BS1VARS"', 'rm -rf "$W/bs1/tools"'):
            self.assertIn(f, tail)
        self.assertIn("BS1SRC=$D/bs1-internal.qcow2 BS1VARS=$W/bs1-vars.fd VARS=$W/vars.fd", QTEXT)
        # The machine off at the end, whichever system is up; QEMU by its PID.
        self.assertIn("bs1_run\n    bs1_off\n", sec)
        self.assertIn("vm_kill", qfn("bs1_off"))

    def test_needs_bsdtar(self):
        self.assertIn("apt-get install -y libarchive-tools", QTEXT)
        # tar_tree's own rule: libarchive's tar, as tar or as bsdtar.
        self.assertIn("bsdtar", qfn("tar_tree", DRIVER.read_text()))
        early = QTEXT[:QTEXT.index("need_w=256")]
        self.assertIn("tar --version 2>/dev/null | grep -q bsdtar || command -v bsdtar >/dev/null ||", early)
        if shutil.which("bsdtar") is None:
            with tempfile.TemporaryDirectory() as d:
                img, holt = Path(d, "test.img"), Path(d, "bko-holt")
                img.write_text("x")
                holt.write_text("#!/bin/sh\n")
                holt.chmod(0o755)
                r = subprocess.run([BASH, str(QEMU), str(img), "-", str(holt), str(Path(d, "w"))], capture_output=True, text=True,
                                   timeout=30, env=dict(os.environ, PHASES="bs1"))
                if "bsdtar" not in subprocess.run(["tar", "--version"], capture_output=True, text=True).stdout:
                    self.assertEqual(r.returncode, 2)
                    self.assertIn("needs libarchive's tar (bsdtar)", r.stderr)


if __name__ == "__main__":
    unittest.main()
