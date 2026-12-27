"""The fsmeta/judge comparisons' knobs in HoltTest1's drivers (2026-12-23;
testvm/holttest1d/README.md, "Comparison runs"): HT_SOURCE_REDUMP (ht1-lib.sh's
ht_redump_parse and ht_redump, called by ht1.sh and ht1-bsd.sh), HT_NO_T2_ROW,
ht1.sh's HT_KEY_FILE_FROM, HT_NEW_PASSPHRASE (KL-M's option (b)), HT_ANSWER_PROMPT,
HT_GUEST_KEY, HT_PROBE (R11, ~/backotter-work/r10-r11-cmp) and HT_PROBE_KEY
(probe/luks-keyslots.sh, cmp-keyslots.py: the LUKS keyslots of both sides) and ht1-bsd.sh's HT_VARIANT=bootunread;
ht1-offline.sh's HT_NO_T2_ROW, and its refusal of the others.
The drivers' blocks and functions run in bash with a fake ssh: no VM, no root, no host."""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS.parent))
from t2lib import keys  # noqa: E402

HOLT = TESTS.parent.parent / "holttest1d"
HT1, BSD, LIB = HOLT / "ht1.sh", HOLT / "ht1-bsd.sh", HOLT / "ht1-lib.sh"
OFF = HOLT / "ht1-offline.sh"
FREEBSD_BOOT = "83bd6b9d-7f41-11dc-be0b-001560b84f0f"


def blocks(path, name):
    """The text of PATH's "# t2-only: NAME" blocks (indented ones too)."""
    return re.findall(rf"^[ \t]*# t2-only: {name}\n(.*?)^[ \t]*# t2-only-end\n", path.read_text(), re.M | re.S)


def function(path, name):
    """NAME's definition in PATH, from its "NAME() {" line to the next "}" of its own."""
    m = re.search(rf"^{re.escape(name)}\(\) {{.*?^}}\n", path.read_text(), re.M | re.S)
    assert m, f"no function {name} in {path.name}"
    return m.group(0)


def bash(script, env=None):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                          env=dict({"PATH": os.environ["PATH"]}, **(env or {})))


STUBS = """set -uo pipefail
ok() { echo "PASS $*"; }; bad() { echo "FAIL $*"; }; harness() { echo "HARNESS $*"; }; say() { echo "$*"; }
"""


class Cells(unittest.TestCase):
    """No Test2 cell keys the new lines, and the variant lists the drivers share are as they were."""

    WORDS = ((HT1, b"REDUMP"), (HT1, b"HT_NO_T2_ROW"), (HT1, b"KFF"), (HT1, b"HT_KEY_FILE_FROM"),
             (BSD, b"BOOTUNREAD"), (BSD, b"bootunread_"), (BSD, b"REDUMP"), (BSD, b"HT_NO_T2_ROW"),
             (BSD, b"HT_KEY_FILE_FROM"), (BSD, b"bu_kf"), (LIB, b"ht_redump"), (LIB, b"REDUMP_"),
             (HT1, b"HT_GUEST_KEY"), (HT1, b"HT_PROBE"), (HT1, b"ht_probe"), (HT1, b"[[ -n $PROBE ]]"),
             (HT1, b"HT_NEW_PASSPHRASE"), (HT1, b"NEWPASS"), (HT1, b"newpass_add"), (HT1, b"rebuild-newpass"),
             (HT1, b"HT_ANSWER_PROMPT"), (HT1, b"ANSWER"), (HT1, b"answer_load_step"), (HT1, b"rebuild-answer"),
             (HT1, b"HT_PROBE_KEY"), (HT1, b"ht-probe-pass"),
             (BSD, b"HT_ANSWER_PROMPT"), (OFF, b"HT_ANSWER_PROMPT"),
             (BSD, b"HT_NEW_PASSPHRASE"), (OFF, b"HT_NO_T2_ROW"), (OFF, b"HT_SOURCE_REDUMP"), (OFF, b"HT_KEY_FILE_FROM"),
             (OFF, b"HT_NEW_PASSPHRASE"), (OFF, b"HT_GUEST_KEY"), (OFF, b"HT_PROBE"))

    def test_no_cell_keys_them(self):
        for p, word in self.WORDS:
            data = p.read_bytes()
            self.assertIn(word, data, p.name)
            for variant in (None, "bigger", "oneshot", "degraded", "img", "reformat-ext4", "bs2", "json", "rescue", "espfmt",
                            "refuse"):
                self.assertNotIn(word, keys.only_text(data, variant), (p.name, word, variant))

    def test_the_variant_lines_are_as_they_were(self):
        # (ht1-lib-test.sh's case 50 holds ht1-bsd.sh's variants to ht1.sh's: bootunread is
        # set aside before the case line, as json and bs2 are.)
        self.assertIn('case $VARIANT in ""|bigger|oneshot|img) ;; *) echo "HT_VARIANT: bigger, oneshot or img" >&2; exit 2 ;; esac\n',
                      BSD.read_text())
        self.assertNotRegex(HT1.read_text(), r'(?m)^case \$VARIANT in "".*bootunread')


class Redump(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.r = self.t / "r"
        for d in ("logs", "dumps"):
            (self.r / d).mkdir(parents=True)
        for f in ("base", "fix"):
            (self.t / f).write_text(f"bko-holt {f}\n")

    def parse(self, value, arg=""):
        script = STUBS + blocks(LIB, "redump")[0] + f'ht_redump_parse {arg}; echo "[${{REDUMP_NAMES[*]}}] [${{REDUMP_FILES[*]}}] [${{REDUMP_OFF[*]}}]"\n'
        return bash(script, {"HT_SOURCE_REDUMP": value} if value is not None else {})

    def test_parse(self):
        self.assertEqual(self.parse(None).stdout, "[] [] []\n")
        r = self.parse(f"clean={self.t}/fix:off baseclean={self.t}/base")
        self.assertEqual(r.stdout, f"[clean baseclean] [{self.t}/fix {self.t}/base] [1 ]\n", r)
        self.assertEqual(self.parse(f"  base={self.t}/base  ").stdout, f"[base] [{self.t}/base] []\n")

    def test_parse_refuses(self):
        for value, arg, said in ((f"Base={self.t}/base", "", "NAME=FILE"), (f"base={self.t}/base:on", "", "NAME=FILE"),
                                 ("base=rel/base", "", "absolute"), (f"base={self.t}/", "", "NAME=FILE"),
                                 (f"read={self.t}/base", "", "driver's own"), (f"espfmt={self.t}/base", "", "driver's own"),
                                 (f"a={self.t}/base a={self.t}/fix", "", "a twice"), (f"a={self.t}/none", "", "no file"),
                                 (f"a={self.t}/base:off", "nooff", "no fault prep"), ("a=/x/*", "", "no file")):
            r = self.parse(value, arg)
            self.assertEqual(r.returncode, 2, (value, r))
            self.assertIn(said, r.stderr, value)
            self.assertIn("HT_SOURCE_REDUMP", r.stderr)

    def redump(self, value, sshk, flags="--keep-luks-header all"):
        script = (STUBS + f"R={self.r}\n" + blocks(LIB, "redump")[0]
                  + f'gput() {{ echo "put $*" >> "$R/calls"; cp "$2" "{self.t}/in-${{3##*/}}"; }}\n'
                  + f'sshk() {{ echo "ssh $*" >> "$R/calls"; {sshk}\n}}\n'
                  + f"ht_redump_parse; ht_redump g /root gput {flags}; echo rc=$?\n")
        return bash(script, {"HT_SOURCE_REDUMP": value})

    OK_SSH = 'case $2 in "sh /run/bko-fault/off") echo "bko-fault: off: 1 call(s) failed" ;; */bko-holt-*) echo "{\\"by\\": \\"$2\\"}" ;; esac'

    def test_redump(self):
        out = self.redump(f"plain={self.t}/base clean={self.t}/fix:off baseclean={self.t}/base", self.OK_SSH)
        self.assertEqual(out.stderr, "")
        self.assertIn("rc=0", out.stdout)
        self.assertEqual(out.stdout.count("PASS"), 3, out.stdout)
        self.assertNotRegex(out.stdout, "FAIL|HARNESS")
        calls = (self.r / "calls").read_text().splitlines()
        # The fault goes off once, after the first dump and before the first :off one.
        self.assertEqual([c for c in calls if "bko-fault" in c], ["ssh g sh /run/bko-fault/off"])
        dumps = [c for c in calls if c.endswith(" dump --keep-luks-header all")]
        self.assertEqual(dumps, [f"ssh g /root/bko-holt-{n} dump --keep-luks-header all" for n in ("plain", "clean", "baseclean")])
        self.assertLess(calls.index(dumps[0]), calls.index("ssh g sh /run/bko-fault/off"))
        self.assertLess(calls.index("ssh g sh /run/bko-fault/off"), calls.index(dumps[1]))
        for n in ("plain", "clean", "baseclean"):
            self.assertEqual(json.loads((self.r / f"dumps/src-{n}.json").read_text()), {"by": f"/root/bko-holt-{n}"})
            self.assertIn(f"ssh g rm -f /root/bko-holt-{n}", calls)
        self.assertEqual((self.t / "in-bko-holt-clean").read_text(), "bko-holt fix\n")
        rows = [line.split("\t") for line in (self.r / "logs/redump.txt").read_text().splitlines()]
        self.assertEqual([(r[0], r[1], r[3]) for r in rows],
                         [("plain", f"{self.t}/base", "on"), ("clean", f"{self.t}/fix", "off"), ("baseclean", f"{self.t}/base", "off")])
        self.assertTrue(all(re.fullmatch("[0-9a-f]{64}", r[2]) for r in rows))
        self.assertRegex(out.stdout, r"PASS dump of the source again by clean: .*/fix \(sha256 [0-9a-f]{12}\), the fault off "
                                     r"\(--keep-luks-header all\): dumps/src-clean.json")
        self.assertIn("note: the source's fault turned off", out.stdout)

    def test_no_flags(self):
        out = self.redump(f"base={self.t}/base", self.OK_SSH, flags="")
        self.assertIn("ssh g /root/bko-holt-base dump\n", (self.r / "calls").read_text())
        self.assertRegex(out.stdout, r"PASS .*\): dumps/src-base.json\n")

    def test_a_fault_that_stays_on_ends_it(self):
        out = self.redump(f"clean={self.t}/fix:off base={self.t}/base",
                          'case $2 in "sh /run/bko-fault/off") echo "umount failed"; return 1 ;; *) echo "{}" ;; esac')
        self.assertIn("HARNESS the source's fault couldn't be turned off for HT_SOURCE_REDUMP's clean", out.stdout)
        self.assertIn("rc=1", out.stdout)
        self.assertNotIn("dump", (self.r / "calls").read_text())
        self.assertFalse((self.r / "dumps/src-clean.json").exists())

    def test_a_failed_dump_is_a_fail(self):
        out = self.redump(f"base={self.t}/base fix={self.t}/fix",
                          'case $2 in *-base) echo "boom" >&2; return 1 ;; *) echo "{}" ;; esac')
        self.assertRegex(out.stdout, r"FAIL dump of the source again by base: .*: boom\n")
        self.assertIn("PASS dump of the source again by fix", out.stdout)

    def test_the_drivers_call_it_after_the_dump(self):
        body = re.search(r"^phase_source\(\) {.*?^}\n", HT1.read_text(), re.M | re.S).group(0)
        at = body.index('ht_redump "$gkey" /root gput "${dflags[@]}"')
        self.assertLess(body.index('sshk "$gkey" /root/bko-holt dump "${dflags[@]}"'), at)
        self.assertLess(body.index("lunread_source"), at, "after luksunread's header is back")
        self.assertLess(at, body.index("sshk \"$gkey\" 'rm -f /root/bko-holt'"))
        body = re.search(r"^phase_source\(\) {.*?^}\n", BSD.read_text(), re.M | re.S).group(0)
        at = body.index('ht_redump "$gkey" /tmp put')
        self.assertLess(body.index('sshk "$gkey" /tmp/bko-holt dump >'), at)
        self.assertLess(at, body.index('sshk "$gkey" "rm -f /tmp/bko-holt"'))
        self.assertIn("ht_redump_parse\n", blocks(HT1, "redump")[0])
        self.assertIn("ht_redump_parse nooff\n", blocks(BSD, "redump")[0])


class NoRow(unittest.TestCase):
    def row(self, path, value):
        script = STUBS + "ht_t2_row() { echo row; }\n" + blocks(path, "no-t2-row")[0] + "ht_t2_row 0 0 --k x\n"
        return bash(script, {} if value is None else {"HT_NO_T2_ROW": value})

    def test_no_row(self):
        for path in (HT1, BSD, OFF):
            self.assertEqual(self.row(path, None).stdout, "row\n")
            r = self.row(path, "1")
            self.assertEqual((r.stdout, r.returncode), ("", 0), r)
            self.assertIn("no Test2 ledger row (HT_NO_T2_ROW=1)", r.stderr)
            for v in ("0", "yes", "2"):
                self.assertEqual(self.row(path, v).returncode, 2, (path.name, v))

    def test_it_comes_after_the_drivers_own(self):
        # (Its ht_t2_row is the last one defined before the run starts.)
        for path in (HT1, BSD, OFF):
            text = path.read_text()
            head = text[:text.index("\nht_paths")]
            last = head.rindex("ht_t2_row() {")
            self.assertLess(head.rindex("# t2-only: no-t2-row"), last, path.name)
            self.assertGreater(head.index("# t2-only-end", last), last)
            self.assertNotIn("# t2-only:", head[head.rindex("# t2-only: no-t2-row") + 1:last], path.name)


class Offline(unittest.TestCase):
    """ht1-offline.sh (Redox, Sculpt, Qubes OS; ht1.sh hands them over before it reads its
    settings) refuses the comparison settings it doesn't do, before anything is made."""

    SETTINGS = (("redump", "HT_SOURCE_REDUMP", "base=/x/bko-holt"), ("key-file-from", "HT_KEY_FILE_FROM", "boot"),
                ("new-passphrase", "HT_NEW_PASSPHRASE", "1"), ("answer-prompt", "HT_ANSWER_PROMPT", "1"),
                ("guest-key", "HT_GUEST_KEY", "/x/key"),
                ("probe", "HT_PROBE", "/x/probe.sh"))

    def test_refused(self):
        for name, var, value in self.SETTINGS:
            (block,) = blocks(OFF, name)
            r = bash("set -uo pipefail\n" + block, {var: value})
            self.assertEqual((r.returncode, r.stdout), (2, ""), (var, r))
            self.assertIn(f"{var}: ", r.stderr)
            self.assertIn("not ht1-offline.sh's", r.stderr)
            self.assertEqual(bash("set -uo pipefail\n" + block).returncode, 0, var)
            self.assertEqual(bash("set -uo pipefail\n" + block, {var: ""}).returncode, 0, var)

    def test_before_anything_is_made(self):
        # (After the lib, whose ht_t2_row HT_NO_T2_ROW=1's replaces; before ht_paths and
        # ht_begin, which make the run's directories.)
        text = OFF.read_text()
        lib, made = text.index('\n. "$HERE/ht1-lib.sh"\n'), text.index("\nht_paths")
        self.assertLess(made, text.index("\nht_begin"))
        for name, _, _ in self.SETTINGS + (("no-t2-row", "", ""),):
            at = text.index(f"\n# t2-only: {name}\n")
            self.assertLess(lib, at, name)
            self.assertLess(text.index("\n# t2-only-end\n", at), made, name)


class KeyFileFrom(unittest.TestCase):
    def settings(self, **env):
        script = ("set -uo pipefail; VARIANT=${V:-} RF_VARIANT= JSON_RUN= RESCUE= ROLOG= LUNREAD=\n"
                  + blocks(HT1, "key-file-from")[0] + 'echo "[$KFF]"\n')
        return bash(script, env)

    def test_settings(self):
        self.assertEqual(self.settings().stdout, "[]\n")
        self.assertEqual(self.settings(HT_KEY_FILE_FROM="boot").stdout, "[boot]\n")
        for env in ({"HT_KEY_FILE_FROM": "verify"}, {"HT_KEY_FILE_FROM": "boot", "V": "oneshot"},
                    {"HT_KEY_FILE_FROM": "boot", "HT_RESUME": "1"}, {"HT_KEY_FILE_FROM": "boot", "HT_REFORMAT": "/=xfs"}):
            r = self.settings(**env)
            self.assertEqual(r.returncode, 2, env)
            self.assertIn("HT_KEY_FILE_FROM", r.stderr)
        r = bash("set -uo pipefail\n" + blocks(BSD, "key-file-from")[0], {"HT_KEY_FILE_FROM": "boot"})
        self.assertEqual(r.returncode, 2, "ht1-bsd.sh refuses it")

    def split(self, *flags):
        script = (STUBS + "VARIANT= RF_VARIANT= JSON_RUN= RESCUE= ROLOG= LUNREAD=\n" + blocks(HT1, "key-file-from")[0]
                  + 'kff_split "$@"; echo "rc=$? [${KFF_KEYS[*]}] [${KFF_REST[*]}]"\n')
        return subprocess.run(["bash", "-c", script, "x", *flags], capture_output=True, text=True,
                              env={"PATH": os.environ["PATH"], "HT_KEY_FILE_FROM": "boot"})

    def test_split(self):
        out = self.split("--no-nvram", "--key-file", "luks-1=/mnt/share/passphrase", "--reformat", "/=xfs",
                         "--key-file", "rpool=/mnt/share/passphrase").stdout
        self.assertIn("rc=0 [--key-file luks-1=/mnt/share/passphrase --key-file rpool=/mnt/share/passphrase] "
                      "[--no-nvram --reformat /=xfs]\n", out)
        self.assertIn("note: HT_KEY_FILE_FROM=boot: --key-file luks-1", out)
        out = self.split("--no-nvram").stdout
        self.assertIn("HARNESS HT_KEY_FILE_FROM=boot: load gets no --key-file", out)
        self.assertIn("rc=1", out)

    def test_where_the_rebuild_takes_them(self):
        body = re.search(r"^phase_rebuild\(\) {.*?^}\n", HT1.read_text(), re.M | re.S).group(0)
        split = body.index('kff_split "${flags[@]}"')
        self.assertLess(body.index('print(f"--key-file {n}=/mnt/share/passphrase")'), split)
        self.assertLess(body.index("lunread_refusal"), split)
        self.assertLess(split, body.index('load_step 0 dry-partition "${map[@]}" "${flags[@]}" --only partition'))
        self.assertLess(split, body.index('local map=("${map[@]}" "${erase[@]}" "${flags[@]}")'))
        back = body.index('[[ -z $KFF || $s != "$KFF" ]] || map+=("${KFF_KEYS[@]}")')
        loop = body.index('for ((k = 0; k < ${#stages[@]}; k++)); do')
        stage = body.index('TMO=3600 load_step 0 "$tag" "${map[@]}"')
        self.assertTrue(loop < back < stage)

    def test_the_stages_get_them_from_kff(self):
        """The loop's lines, run: the stages before boot and their status calls without the key files."""
        script = (STUBS + "KFF=boot KFF_KEYS=(--key-file c=/k)\nmap=(--map vda=vdb)\n"
                  + "for s in partition assemble format mount restore boot close; do\n"
                  + next(b for b in blocks(HT1, "key-file-from") if "map+=" in b) + 'echo "$s ${map[*]}"\ndone\n')
        out = bash(script).stdout.splitlines()
        self.assertEqual(out[:5], [f"{s} --map vda=vdb" for s in ("partition", "assemble", "format", "mount", "restore")])
        self.assertEqual(out[5:], [f"{s} --map vda=vdb --key-file c=/k" for s in ("boot", "close")])


# load.log's assemble stage on chimera-uefi (KL-M's runs, logs/rebuild-load.log: the lines as
# load writes them, a made-up UUID): the temporary key, its luksFormat, the open.
UUID = "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0"
PBKDF = "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=8"
FORMAT2 = ("cryptsetup luksFormat --batch-mode --type=luks2 --cipher=aes-xts-plain64 --key-size=512 --sector-size=512 "
           f"--offset=32768 {PBKDF} --hash=sha256 --luks2-metadata-size=16384 --luks2-keyslots-size=16744448 "
           f"--uuid={UUID} --key-file=/run/bko-holt/keys/{{key}} {{dev}}\n")
FORMAT1 = ("cryptsetup luksFormat --batch-mode --type=luks1 --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 "
           f"--offset=4096 --pbkdf-force-iterations=2000 --uuid={UUID} --key-file=/run/bko-holt/keys/{{key}} {{dev}}\n")


def assemble_log(*formats, key="cryptroot", dev="/dev/vdb2", more=""):
    head = ('==== bko-holt load 0.2.6 ["/mnt/share/bko-holt", "load", "/mnt/share/layout.json", "--map", "vda=vdb", '
            '"--erase", "/dev/vdb", "--no-nvram", "--only", "assemble", "--commit"]\n==== stage assemble\n'
            "mkdir -p -m 700 /run/bko-holt/keys\n\n\n"
            f"# {key} unlocks with the key file /etc/cryptsetup-keys.d/{key}.key on the restored system; until that's restored, a temporary key\n"
            f"dd if=/dev/urandom of=/run/bko-holt/keys/{key} bs=64 count=1 status=none\n\n\n")
    body = "".join(f"# LUKS2 on {dev}\n" + f.format(key=key, dev=dev) + "\n\n" for f in formats)
    return head + body + more + f"cryptsetup open --key-file=/run/bko-holt/keys/{key} {dev} {key}\n==== stage assemble done\n"


class NewPassphrase(unittest.TestCase):
    """HT_NEW_PASSPHRASE: between restore and boot, the share's passphrase added with the temporary key."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.r, self.s = self.t / "r", self.t / "share"
        (self.r / "logs").mkdir(parents=True)
        self.s.mkdir()
        self.layout([{"name": "cryptroot", "device": f"UUID={UUID}", "key_file": "/etc/cryptsetup-keys.d/cryptroot.key",
                      "options": ["luks", "discard"]}])

    def layout(self, crypttab):
        (self.s / "layout.json").write_text(json.dumps({"storage": {"crypttab": crypttab}}))

    def settings(self, **env):
        script = "set -uo pipefail; KFF=${K:-}\n" + blocks(HT1, "new-passphrase")[0] + 'echo "[$NEWPASS]"\n'
        return bash(script, env)

    def test_settings(self):
        self.assertEqual(self.settings().stdout, "[]\n")
        good = {"HT_NEW_PASSPHRASE": "1", "K": "boot", "HT_NO_T2_ROW": "1"}
        for change in ({}, {"K": "format"}, {"K": "mount"}, {"K": "restore"},
                       {"HT_THROUGH": "boot"}, {"HT_THROUGH": "close"}):
            r = self.settings(**dict(good, **change))
            self.assertEqual((r.stdout, r.returncode), ("[1]\n", 0), (change, r))
        # (close: the boot stage gets no --key-file, so its key step is the same for either
        # bko-holt, one keyslot left.)
        for change, said in (({"HT_NEW_PASSPHRASE": "yes"}, "1 or unset"), ({"HT_NEW_PASSPHRASE": "0"}, "1 or unset"),
                             ({"K": ""}, "not none"), ({"K": "partition"}, "not partition"), ({"K": "assemble"}, "not assemble"),
                             ({"K": "close"}, "not close"),
                             ({"HT_NO_T2_ROW": ""}, "HT_NO_T2_ROW=1"), ({"HT_NO_T2_ROW": "0"}, "HT_NO_T2_ROW=1"),
                             ({"HT_THROUGH": "restore"}, "HT_THROUGH=restore"), ({"HT_THROUGH": "partition"}, "HT_THROUGH")):
            r = self.settings(**dict(good, **change))
            self.assertEqual(r.returncode, 2, (change, r))
            self.assertIn("HT_NEW_PASSPHRASE", r.stderr, change)
            self.assertIn(said, r.stderr, change)
            self.assertEqual(r.stdout, "", change)
        r = bash("set -uo pipefail\n" + blocks(BSD, "new-passphrase")[0], {"HT_NEW_PASSPHRASE": "1"})
        self.assertEqual(r.returncode, 2, "ht1-bsd.sh refuses it")
        self.assertIn("ht1.sh's alone", r.stderr)
        self.assertEqual(bash("set -uo pipefail\n" + blocks(BSD, "new-passphrase")[0]).returncode, 0)

    def add(self, log, keys="--key-file cryptroot=/mnt/share/passphrase", **rcs):
        """newpass_add over the fake rescuer's LOG; RCS: CAT_RC, ADD_RC, TEST_RC, CMP_RC."""
        (self.r / "load.log").write_text(log)
        (self.r / "calls").unlink(missing_ok=True)
        script = (STUBS + f"R={self.r} S={self.s} rkey=rk\nKFF=boot KFF_KEYS=({keys})\n" + blocks(HT1, "new-passphrase")[0]
                  + 'sshk() { local k=$1; shift; echo "ssh $k TMO=${TMO:-} $1" >> "$R/calls"\n'
                  + '  case $1 in\n'
                  + '    "cat /run/bko-holt/log/load.log") [ "${CAT_RC:-0}" = 0 ] || { echo "no answer" >&2; return "$CAT_RC"; }; cat "$R/load.log" ;;\n'
                  + '    "cryptsetup luksAddKey "*) echo "luksAddKey said this"; return "${ADD_RC:-0}" ;;\n'
                  + '    "cryptsetup open --test-passphrase "*) echo "LUKS header information"; return "${TEST_RC:-0}" ;;\n'
                  + '    "cmp -s "*) return "${CMP_RC:-0}" ;;\n'
                  + '    *) echo "unexpected: $1" >&2; return 99 ;;\n  esac\n}\n'
                  + 'newpass_add; echo "rc=$?"\n')
        r = bash(script, {k: str(v) for k, v in rcs.items()})
        calls = (self.r / "calls").read_text().splitlines() if (self.r / "calls").exists() else []
        return r, calls

    ADD2 = (f"cryptsetup luksAddKey --key-file=/run/bko-holt/keys/cryptroot {PBKDF} --hash=sha256 /dev/vdb2 /mnt/share/passphrase")
    CHECK = ("cryptsetup open --test-passphrase --key-file=/mnt/share/passphrase /dev/vdb2; r=$?; "
             "cryptsetup luksDump /dev/vdb2; exit $r")
    CMP = "cmp -s /mnt/share/passphrase /mnt/bko-target/etc/cryptsetup-keys.d/cryptroot.key"

    def test_luks2(self):
        r, calls = self.add(assemble_log(FORMAT2))
        self.assertEqual(r.stderr, "", r)
        self.assertEqual(calls, ["ssh rk TMO=120 cat /run/bko-holt/log/load.log", f"ssh rk TMO=600 {self.ADD2}",
                                 f"ssh rk TMO=600 {self.CHECK}", f"ssh rk TMO=120 {self.CMP}"])
        self.assertEqual(r.stdout, "note: HT_NEW_PASSPHRASE: cryptroot: /mnt/share/passphrase added to /dev/vdb2 with the temporary key, "
                                   f"as assemble's prompt for a new passphrase would have, and opens it: {self.ADD2}; "
                                   "the restored key file /etc/cryptsetup-keys.d/cryptroot.key has its bytes\nrc=0\n")
        self.assertEqual((self.r / "logs/rebuild-newpass.txt").read_text(),
                         f"+ {self.ADD2}\nluksAddKey said this\n+ {self.CHECK}\nLUKS header information\n")
        self.assertEqual((self.r / "logs/rebuild-newpass-load.log").read_text(), assemble_log(FORMAT2))

    def test_luks1(self):
        # (LUKS1's --hash is its header's, which luksAddKey doesn't take: the prompt's has none.)
        r, calls = self.add(assemble_log(FORMAT1, dev="/dev/vdb3"))
        self.assertIn("rc=0", r.stdout)
        self.assertEqual(calls[1], "ssh rk TMO=600 cryptsetup luksAddKey --key-file=/run/bko-holt/keys/cryptroot "
                                   "--pbkdf-force-iterations=2000 /dev/vdb3 /mnt/share/passphrase")
        self.assertIn("--key-file=/mnt/share/passphrase /dev/vdb3; r=$?", calls[2])

    def test_the_key_files_bytes(self):
        for rc, said in ((1, "the restored key file /etc/cryptsetup-keys.d/cryptroot.key has other bytes\n"),
                         (2, "whether the restored key file /etc/cryptsetup-keys.d/cryptroot.key has its bytes couldn't be read\n"),
                         (255, "couldn't be read\n")):
            r, _ = self.add(assemble_log(FORMAT2), CMP_RC=rc)
            self.assertIn(said, r.stdout, rc)
            self.assertIn("rc=0", r.stdout, "a note, never a verdict")
            self.assertNotRegex(r.stdout, r"(?m)^(PASS|FAIL|HARNESS) ")
        for tab in ([], [{"name": "other", "key_file": "/k"}], [{"name": "cryptroot", "key_file": "none"}],
                    [{"name": "cryptroot", "key_file": None}]):
            self.layout(tab)
            r, calls = self.add(assemble_log(FORMAT2))
            self.assertEqual(len(calls), 3, (tab, calls))
            self.assertRegex(r.stdout, r"and opens it: cryptsetup luksAddKey [^;]*\nrc=0\n$", tab)
        (self.s / "layout.json").write_text("{")
        r, calls = self.add(assemble_log(FORMAT2))
        self.assertIn("rc=0", r.stdout, "a layout it can't read only leaves the note out")
        self.assertEqual(len(calls), 3)

    def test_a_name_with_a_slash(self):
        r, calls = self.add(assemble_log(FORMAT2, key="luks_root"), keys="--key-file luks/root=/mnt/share/passphrase")
        self.assertIn("rc=0", r.stdout)
        self.assertIn("note: HT_NEW_PASSPHRASE: luks/root: /mnt/share/passphrase added", r.stdout)
        self.assertTrue(calls[1].startswith("ssh rk TMO=600 cryptsetup luksAddKey --key-file=/run/bko-holt/keys/luks_root "), calls)

    def test_the_last_luksformat(self):
        # (An assemble run twice: the luksFormat that made the container is the last, and a
        # prompt's luksAddKey after an earlier one is no prompt of this one's.)
        first = FORMAT2.replace("--pbkdf-memory=1048576", "--pbkdf-memory=65536")
        asked = f"cryptsetup luksAddKey --key-file=/run/bko-holt/keys/cryptroot {PBKDF} --hash=sha256 /dev/vdb2\n"
        r, calls = self.add(assemble_log(first) + asked + assemble_log(FORMAT2))
        self.assertIn("rc=0", r.stdout)
        self.assertEqual(calls[1], f"ssh rk TMO=600 {self.ADD2}")

    def test_a_zfs_root_is_left(self):
        r, calls = self.add(assemble_log(FORMAT2),
                            keys="--key-file cryptroot=/mnt/share/passphrase --key-file rpool=/mnt/share/passphrase")
        self.assertIn("note: HT_NEW_PASSPHRASE: rpool: load.log has no luksFormat with the temporary key /run/bko-holt/keys/rpool, "
                      "so it isn't a container assemble made with it: left as it is\n", r.stdout)
        self.assertIn("note: HT_NEW_PASSPHRASE: cryptroot: /mnt/share/passphrase added", r.stdout)
        self.assertIn("rc=0", r.stdout)
        self.assertEqual(sum("luksAddKey" in c for c in calls), 1)

    def harness(self, log, said, **rcs):
        r, calls = self.add(log, **rcs)
        self.assertIn("HARNESS HT_NEW_PASSPHRASE: " + said, r.stdout)
        self.assertIn("rc=1", r.stdout)
        self.assertNotIn("note: HT_NEW_PASSPHRASE: cryptroot: /mnt/share/passphrase added", r.stdout)
        return calls

    def test_harness(self):
        calls = self.harness(assemble_log(), "assemble made no container with load's temporary key")
        self.assertEqual(calls, ["ssh rk TMO=120 cat /run/bko-holt/log/load.log"])
        calls = self.harness(assemble_log(FORMAT2.replace("--key-file=", "--key-slot=1 --key-file=")),
                             "cryptroot: its luksFormat names a keyslot (--key-slot=1)")
        self.assertEqual(len(calls), 1, "nothing added")
        asked = f"cryptsetup luksAddKey --key-file=/run/bko-holt/keys/cryptroot {PBKDF} --hash=sha256 /dev/vdb2\n"
        calls = self.harness(assemble_log(FORMAT2, more=asked), "cryptroot: assemble asked for a new passphrase itself (cryptsetup luksAddKey")
        self.assertEqual(len(calls), 1, "nothing added")
        calls = self.harness(assemble_log(FORMAT2), "cryptroot: its luksAddKey failed (logs/rebuild-newpass.txt: luksAddKey said this)",
                             ADD_RC=1)
        self.assertEqual(len(calls), 2, "no check after a failed add")
        self.harness(assemble_log(FORMAT2), "cryptroot: /mnt/share/passphrase doesn't open /dev/vdb2 after its luksAddKey", TEST_RC=2)
        calls = self.harness(assemble_log(FORMAT2), "the rescuer's load.log couldn't be read before the boot stage", CAT_RC=255)
        self.assertEqual(len(calls), 1)
        self.assertIn("no answer", (self.r / "logs/rebuild-newpass.txt").read_text())

    def test_the_loop_runs_it_before_boot(self):
        """The stage loop's line, run: before the boot stage alone, and a failure ends the rebuild there."""
        line = next(b for b in blocks(HT1, "new-passphrase") if "newpass_add ||" in b)
        script = (STUBS + 'newpass_add() { echo "added"; return "${ADD:-0}"; }\nkept_or_down() { echo down; }\n'
                  + "loop() {\n  local s\n  for s in partition assemble format mount restore boot close; do\n"
                  + line + '  echo "$s"\n  done\n}\nNEWPASS=${NP-1}; loop; echo end\n')
        self.assertEqual(bash(script).stdout.split(), ["partition", "assemble", "format", "mount", "restore", "added", "boot", "close", "end"])
        self.assertEqual(bash(script, {"ADD": "1"}).stdout.split(), ["partition", "assemble", "format", "mount", "restore", "added", "down", "end"])
        self.assertEqual(bash(script, {"NP": ""}).stdout.split(), ["partition", "assemble", "format", "mount", "restore", "boot", "close", "end"])

    def test_where_it_is(self):
        text = HT1.read_text()
        self.assertEqual(len(blocks(HT1, "new-passphrase")), 3)
        # After HT_KEY_FILE_FROM's settings, whose KFF it reads.
        self.assertLess(text.index("    KFF=$HT_KEY_FILE_FROM\n"), text.index("# t2-only: new-passphrase\n# HT_NEW_PASSPHRASE=1"))
        self.assertIn('[[ -z $NEWPASS ]] || ht_note "set for a test: HT_NEW_PASSPHRASE=1"', blocks(HT1, "new-passphrase")[1])
        body = re.search(r"^phase_rebuild\(\) {.*?^}\n", text, re.M | re.S).group(0)
        call = body.index("[[ -z $NEWPASS || $s != boot ]] || newpass_add || { kept_or_down; return; }")
        self.assertLess(body.index('kff_split "${flags[@]}"'), call, "after KFF_KEYS are split off")
        self.assertLess(body.index("for ((k = 0; k < ${#stages[@]}; k++)); do"), call)
        self.assertLess(call, body.index('TMO=3600 load_step 0 "$tag" "${map[@]}"'))


# A bko-holt whose `load ... --only assemble` runs what holt/src/load/commands.rs's `ask` makes:
# per container of ASKS ("NAME:DEV:SLOT", SLOT - for none named) a luksAddKey with the temporary
# key, which reads a line of load's own stdin and stores it in T/keys/DEV; PLAIN names one made
# with the temporary key alone.  EATER: a step before them that takes a line of its own.
FAKE_LOAD = r"""#!/bin/bash
T=%(t)s
log() { printf '%%s\n' "$*" >> "$T/load.log"; }
printf '%%s\n' "$*" >> "$T/argv"
log '==== bko-holt load 0.2.6 ["load"]'; log "==== stage assemble"
[ -z "${EATER:-}" ] || read -r _
for c in ${PLAIN:-}; do log "cryptsetup luksFormat --batch-mode --type=luks1 --key-file=/run/bko-holt/keys/$c /dev/vdz"; done
for c in ${ASKS:-}; do
    IFS=: read -r name dev slot <<<"$c"
    log "# $name: GRUB reads /boot from it: asks for the new passphrase"
    log "cryptsetup luksFormat --batch-mode --type=luks1 --key-slot=7 --key-file=/run/bko-holt/keys/$name $dev"
    opt=; [ "$slot" = - ] || opt="--key-slot=$slot "
    log "cryptsetup luksAddKey --key-file=/run/bko-holt/keys/$name $opt--pbkdf-force-iterations=2000 $dev"
    if ! IFS= read -r line; then
        log "Nothing to read on input."
        echo "bko-holt load: assemble: cryptsetup exit 1: Nothing to read on input." >&2; exit 5
    fi
    printf %%s "$line" > "$T/keys/${dev##*/}"
done
[ "${LOAD_RC:-0}" = 0 ] || echo "bko-holt load: assemble: mdadm said no" >&2
exit "${LOAD_RC:-0}"
"""


class AnswerPrompt(unittest.TestCase):
    """HT_ANSWER_PROMPT: load's own prompts in assemble, answered on its stdin."""

    PASS = "made up words"

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.r = self.t / "r"
        for d in (self.r / "logs", self.t / "keys"):
            d.mkdir(parents=True)
        (self.t / "passphrase").write_text(self.PASS)
        (self.t / "load").write_text(FAKE_LOAD % {"t": self.t})
        (self.t / "load").chmod(0o755)

    def settings(self, **env):
        script = "set -uo pipefail; KFF=${K:-} NEWPASS=${NP:-}\n" + blocks(HT1, "answer-prompt")[0] + 'echo "[$ANSWER]"\n'
        return bash(script, env)

    def test_settings(self):
        self.assertEqual(self.settings().stdout, "[]\n")
        good = {"HT_ANSWER_PROMPT": "1", "K": "boot", "HT_NO_T2_ROW": "1"}
        for change in ({}, {"K": "format"}, {"K": "mount"}, {"K": "restore"}, {"HT_THROUGH": "boot"}, {"HT_THROUGH": "close"}):
            r = self.settings(**dict(good, **change))
            self.assertEqual((r.stdout, r.returncode), ("[1]\n", 0), (change, r))
        for change, said in (({"HT_ANSWER_PROMPT": "yes"}, "1 or unset"), ({"K": ""}, "not none"), ({"K": "partition"}, "not partition"),
                             ({"K": "assemble"}, "not assemble"), ({"K": "close"}, "not close"), ({"NP": "1"}, "HT_NEW_PASSPHRASE"),
                             ({"HT_NO_T2_ROW": ""}, "HT_NO_T2_ROW=1"), ({"HT_THROUGH": "restore"}, "HT_THROUGH=restore")):
            r = self.settings(**dict(good, **change))
            self.assertEqual((r.returncode, r.stdout), (2, ""), (change, r))
            self.assertIn("HT_ANSWER_PROMPT", r.stderr, change)
            self.assertIn(said, r.stderr, change)
        r = bash("set -uo pipefail\n" + blocks(BSD, "answer-prompt")[0], {"HT_ANSWER_PROMPT": "1"})
        self.assertEqual(r.returncode, 2, "ht1-bsd.sh refuses it")
        self.assertEqual(bash("set -uo pipefail\n" + blocks(BSD, "answer-prompt")[0]).returncode, 0)

    TWO = "root:/dev/vdb2:0 swap:/dev/vdb3:0"

    def load(self, keys="--key-file root=/mnt/share/passphrase --key-file swap=/mnt/share/passphrase", name="assemble", **env):
        """ht1.sh's own load_step over a fake ssh that runs the rescuer's command here, by sh."""
        for f in ("load.log", "ssh", "argv"):
            (self.t / f).unlink(missing_ok=True)
        script = (STUBS + f"R={self.r} rkey=rk JPASS= HT_STARTED=ht1-started HT_PHASE=rebuild RHOLT={self.t}/load KFF_KEYS=({keys})\n"
                  + "ht_stage() { :; }\nsleep() { :; }\n" + function(LIB, "ht_load_try") + blocks(HT1, "answer-prompt")[0]
                  + "ANSWER=${ANS-1}\n" + function(HT1, "load_step")
                  + 'json_is_stage() { return 1; }\n'
                  + 'sshk() { shift; printf "%s\\n" "$1" >> ' + f"{self.t}/ssh\n"
                  + '  case $1 in\n'
                  + '    "cat /run/bko-holt/log/load.log") [ "${CAT_RC:-0}" = 0 ] || return "$CAT_RC"; cat ' + f"{self.t}/load.log ;;\n"
                  + '    "cryptsetup open "*) local c=${1%%;*}; echo "LUKS header information"; '
                  + f'cmp -s "{self.t}/keys/${{c##*/}}" {self.t}/passphrase || return 2 ;;\n'
                  + f'    *) timeout 20 sh -c "${{1//\\/mnt\\/share\\/passphrase/{self.t}/passphrase}}" < /dev/null ;;\n  esac\n}}\n'
                  + f'load_step 0 {name} --map vda=vdb --only {name} --commit; echo "rc=$?"\n')
        r = bash(script, {k: str(v) for k, v in env.items()})
        self.no_secret(r)
        return r

    def no_secret(self, r):
        """The passphrase is in no log, output, argument or command."""
        for f in [*(self.r / "logs").iterdir(), self.t / "load.log", self.t / "ssh", self.t / "argv"]:
            if f.exists():
                self.assertNotIn(self.PASS, f.read_text(), f.name)
        self.assertNotIn(self.PASS, r.stdout + r.stderr)

    def test_two_containers(self):
        r = self.load(ASKS=self.TWO)
        self.assertEqual(r.stderr, "")
        self.assertEqual(r.stdout.splitlines(), [
            "PASS load assemble (exit 0)",
            "note: HT_ANSWER_PROMPT: assemble asked for /dev/vdb2's new passphrase beside its temporary key, and has the share's in keyslot 0",
            "note: HT_ANSWER_PROMPT: assemble asked for /dev/vdb3's new passphrase beside its temporary key, and has the share's in keyslot 0",
            "rc=0"])
        for dev in ("vdb2", "vdb3"):
            self.assertEqual((self.t / "keys" / dev).read_text(), self.PASS)
            self.assertIn(f"+ cryptsetup open --test-passphrase --key-slot=0 --key-file=/mnt/share/passphrase /dev/{dev}\nLUKS header",
                          (self.r / "logs/rebuild-answer.txt").read_text())
        self.assertEqual((self.t / "argv").read_text(), "load /mnt/share/layout.json --map vda=vdb --only assemble --commit\n")

    def test_no_slot_named(self):
        r = self.load(ASKS="root:/dev/vdb2:-", PLAIN="swap")
        self.assertIn("beside its temporary key, and has the share's\n", r.stdout)
        self.assertIn("note: HT_ANSWER_PROMPT: swap: assemble asked for no passphrase beside a temporary key\nrc=0\n", r.stdout)
        self.assertIn("cryptsetup open --test-passphrase --key-file=/mnt/share/passphrase /dev/vdb2;", (self.t / "ssh").read_text())

    def test_no_prompt(self):
        r = self.load(PLAIN="root swap")
        self.assertIn("HARNESS HT_ANSWER_PROMPT: assemble asked for no passphrase beside a temporary key, so the run tests nothing", r.stdout)
        self.assertIn("rc=1\n", r.stdout)

    def test_an_earlier_calls_prompt_does_not_count(self):
        # (load.log goes on over load's calls: only the last one's prompts are assemble's.)
        script = (self.t / "load").read_text().replace("log '==== bko-holt", "log 'cryptsetup luksAddKey --key-file=/run/bko-holt/keys/root /dev/vdb2'\nlog '==== bko-holt")
        (self.t / "load").write_text(script)
        self.assertIn("HARNESS HT_ANSWER_PROMPT: assemble asked for no passphrase", self.load(PLAIN="root").stdout)

    def test_unanswered(self):
        # Five prompts, four lines: the fifth finds the end of its input, and nothing waits.
        r = self.load(ASKS=" ".join(f"c{i}:/dev/vdb{i}:0" for i in range(2, 7)))
        self.assertIn("HARNESS HT_ANSWER_PROMPT: load assemble: exit 5, a prompt left unanswered (logs/rebuild-assemble.err)", r.stdout)
        self.assertIn("rc=1\n", r.stdout)
        self.assertNotIn("PASS", r.stdout)

    def test_answered_with_something_else(self):
        (self.t / "load").write_text((self.t / "load").read_text().replace('printf %s "$line"', "printf %s other"))
        r = self.load(ASKS=self.TWO)
        self.assertIn("HARNESS HT_ANSWER_PROMPT: assemble asked for /dev/vdb2's new passphrase, and the share's doesn't open it by keyslot 0", r.stdout)
        self.assertIn("rc=1\n", r.stdout)

    def test_a_step_that_reads_a_line(self):
        # (Every line is the passphrase, two a container: a step that took one leaves enough.)
        self.assertIn("rc=0\n", self.load(ASKS=self.TWO, EATER="1").stdout)

    def test_other_failures(self):
        r = self.load(ASKS=self.TWO, LOAD_RC="6")
        self.assertIn("FAIL load assemble: exit 6, want 0: bko-holt load: assemble: mdadm said no", r.stdout)
        self.assertNotIn("HARNESS", r.stdout)
        r = self.load(ASKS=self.TWO, CAT_RC="255")
        self.assertIn("HARNESS HT_ANSWER_PROMPT: the rescuer's load.log couldn't be read after assemble", r.stdout)

    def test_only_assemble_and_only_when_set(self):
        for kw in ({"name": "format"}, {"ANS": ""}):
            r = self.load(ASKS=self.TWO, **kw)
            self.assertNotIn("HT_ANSWER_PROMPT", r.stdout, kw)
            self.assertNotIn("passphrase", (self.t / "ssh").read_text(), kw)

    def test_where_it_is(self):
        text = HT1.read_text()
        self.assertEqual(len(blocks(HT1, "answer-prompt")), 3)
        self.assertLess(text.index("    NEWPASS=1\n"), text.index("# HT_ANSWER_PROMPT=1 (README"), "it reads KFF and NEWPASS")


def bsd_dump(boot_code, name="vtbd0p1", disk="vtbd0", more=()):
    parts = [{"name": name, "number": 1, "type": FREEBSD_BOOT, "size_bytes": 524288}]
    if boot_code is not None:
        parts[0]["boot_code"] = boot_code
    parts.append({"name": disk + "p2", "number": 2, "type": "516e7cba-6ecf-11d6-8ff8-00022d09712b"})
    return {"storage": {"disks": [{"name": "vtbd9", "partitions": []}, {"name": disk, "partitions": parts}, *more]}}


class BootUnread(unittest.TestCase):
    UNREAD = {"kind": "unread", "image_b64": None, "error": "reading stopped at byte 65536 of 524288"}

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.r = self.t / "r"
        for d in ("logs", "dumps"):
            (self.r / d).mkdir(parents=True)
        (self.r / "dumps/src.json").write_text(json.dumps(bsd_dump({"kind": "gptzfsboot", "image_b64": "QUJD"})))
        (self.t / "from.json").write_text(json.dumps(bsd_dump(self.UNREAD, "vtbd1p1", "vtbd1")))

    def settings(self, **env):
        script = ("set -uo pipefail; VARIANT=${HT_VARIANT:-} G=${G:-freebsd15}\nht_t2_row() { echo row; }\n"
                  + blocks(BSD, "bootunread")[0] + 'echo "[$BOOTUNREAD] [$VARIANT] [$BU_PART]"; ht_t2_row\n')
        return bash(script, env)

    def test_settings(self):
        self.assertEqual(self.settings().stdout, "[] [] [vtbd1p1]\nrow\n")
        f = str(self.t / "from.json")
        for v in ("base", "fix"):
            r = self.settings(HT_VARIANT="bootunread", HT_BOOTUNREAD=v, HT_BOOTUNREAD_FROM=f)
            self.assertEqual(r.stdout, f"[{v}] [] [vtbd1p1]\n", r)
            self.assertIn("no Test2 ledger row", r.stderr)
        good = {"HT_VARIANT": "bootunread", "HT_BOOTUNREAD": "fix", "HT_BOOTUNREAD_FROM": f}
        for change in ({"HT_BOOTUNREAD": "new"}, {"HT_BOOTUNREAD_FROM": str(self.t / "none")}, {"HT_BOOTUNREAD_FROM": ""},
                       {"G": "netbsd11"}, {"HT_BOOTUNREAD_PART": "vtbd1"}, {"HT_BOOTUNREAD_WAIT": "0"},
                       {"HT_THROUGH": "boot"}, {"HT_QUICK": "1"}, {"HT_RESUME": "1"}):
            r = self.settings(**dict(good, **change))
            self.assertEqual(r.returncode, 2, (change, r))
        self.assertIn("[ -z $BOOTUNREAD ]] || GV=$G-bootunread".replace("[ -z", "[[ -z"), blocks(BSD, "bootunread")[1])

    def funcs(self, mode, body, sshk=":"):
        script = (STUBS + f"R={self.r} BOOTUNREAD={mode} BU_PART=vtbd1p1 BU_DEV= HT_BOOTUNREAD_FROM={self.t}/from.json\n"
                  + "rkey=rk RHOLT=/tmp/ht1/bko-holt RH=/tmp/ht1 RN=(vtbd0 vtbd1 vtbd2)\n"
                  + 'put() { echo "put_plain $*"; }\n'
                  + 'vm_wait() { echo "plain vm_wait $*"; }\nlog_panicked() { return 1; }\nsleep() { :; }\n'
                  + f"sshk() {{ {sshk}\n}}\n"
                  + blocks(BSD, "bootunread")[2] + body + "\n")
        r = bash(script)
        self.assertEqual(r.stderr, "", r)
        return r.stdout

    def test_dev(self):
        self.assertEqual(self.funcs("fix", 'bootunread_dev; echo "rc=$? [$BU_DEV] [$BU_DISKI] [$BU_NUM]"'),
                         "rc=0 [vtbd0p1] [1] [1]\n")
        d = bsd_dump(None, more=[{"name": "vtbd2", "partitions": [{"name": "vtbd2p1", "type": FREEBSD_BOOT.upper()}]}])
        (self.r / "dumps/src.json").write_text(json.dumps(d))
        self.assertRegex(self.funcs("fix", 'bootunread_dev; echo "rc=$?"'),
                         r"^FAIL bootunread: the dump has 2 freebsd-boot partitions \(vtbd0p1, vtbd2p1\), want one\nrc=1\n$")

    def test_layout(self):
        out = self.funcs("fix", f'put rk "$R/dumps/src.json" /tmp/ht1/layout.json; echo "rc=$?"; put rk {self.t}/x /tmp/ht1/x')
        self.assertRegex(out, r"^note: bootunread: the load's layout.json \(dumps/src-bootunread.json\) has vtbd0p1's boot_code from "
                              r".*/from.json's vtbd1p1 \(sha256 [0-9a-f]{12}\): kind unread, no image, error \"reading stopped")
        self.assertIn(f"put_plain rk {self.r}/dumps/src-bootunread.json /tmp/ht1/layout.json\nrc=0\n", out)
        self.assertIn(f"put_plain rk {self.t}/x /tmp/ht1/x\n", out, "any other file goes as it is")
        made = json.loads((self.r / "dumps/src-bootunread.json").read_text())
        self.assertEqual(made["storage"]["disks"][1]["partitions"][0]["boot_code"], self.UNREAD)
        want = bsd_dump(self.UNREAD)
        self.assertEqual(made, want, "nothing else changed")
        self.assertEqual(json.loads((self.r / "dumps/src.json").read_text()),
                         bsd_dump({"kind": "gptzfsboot", "image_b64": "QUJD"}), "the source's dump is untouched")

    def test_layout_absent_there_is_absent_here(self):
        (self.t / "from.json").write_text(json.dumps(bsd_dump(None, "vtbd1p1", "vtbd1")))
        out = self.funcs("base", 'put rk "$R/dumps/src.json" /tmp/ht1/layout.json')
        self.assertIn("boot_code from", out)
        self.assertIn(": none\n", out)
        self.assertNotIn("boot_code", json.dumps(json.loads((self.r / "dumps/src-bootunread.json").read_text())["storage"]["disks"][1]))

    def test_layout_refused(self):
        (self.t / "from.json").write_text(json.dumps(bsd_dump(self.UNREAD, "vtbd2p1", "vtbd2")))
        (self.r / "dumps/src-bootunread.json").write_text("{}")
        out = self.funcs("fix", 'put rk "$R/dumps/src.json" /tmp/ht1/layout.json; echo "rc=$?"')
        self.assertRegex(out, r"^FAIL bootunread: .*from.json has 0 partitions named vtbd1p1, want one\nrc=1\n$")
        self.assertFalse((self.r / "dumps/src-bootunread.json").exists(), "no layout left from a last try")

    def test_wait(self):
        out = self.funcs("base", 'HT_BOOTUNREAD_WAIT=3; vm_wait k "$R/logs/rescuer-serial.log"; vm_wait k "$R/logs/restored-serial.log"; echo "rc=$?"',
                         'echo "poll $*" >&2; return 1')
        # (sshk's stderr goes to /dev/null in the poll.)
        self.assertEqual(out, f"plain vm_wait k {self.r}/logs/rescuer-serial.log\nrc=1\n")
        self.assertIn("plain vm_wait", self.funcs("fix", 'vm_wait k "$R/logs/restored-serial.log"'), "fix waits as ever")

    def test_wait_polls(self):
        out = self.funcs("base", 'HT_BOOTUNREAD_WAIT=4; vm_wait k "$R/logs/restored-serial.log"; echo "rc=$?"; cat "$R/polls"',
                         'echo "$2" >> "$R/polls"; return 1')
        self.assertEqual(out, "rc=1\n" + "true\n" * 4)

    def refusal(self, problems, rc=4, started=True):
        (self.r / "plan.json").write_text(json.dumps({"problems": problems}))
        return self.funcs("fix", 'BU_DEV=vtbd0p1; bootunread_refusal --map vtbd0=vtbd1; echo "rc=$?"',
                          f'echo "$2" > "$R/cmd"; {"echo started >&2; " if started else ""}cat "$R/plan.json"; return {rc}')

    MISSING = {"code": "boot_area_missing", "dev": "vtbd0p1", "what": "boot_code", "why": "unread", "boots": "no"}

    def test_refusal(self):
        out = self.refusal([self.MISSING])
        self.assertIn("PASS load without --accept-empty vtbd0p1 refuses (exit 4)", out)
        self.assertIn("rc=0", out)
        cmd = (self.r / "cmd").read_text()
        self.assertIn("/tmp/ht1/bko-holt load /tmp/ht1/layout.json --map vtbd0=vtbd1 --json", cmd)
        self.assertNotIn("--accept-empty", cmd)
        self.assertNotIn("--commit", cmd)

    def test_refusal_wrong(self):
        for problems, rc in (([], 0), ([self.MISSING], 0), ([], 4), ([dict(self.MISSING, why="too_big")], 4),
                             ([dict(self.MISSING, dev="vtbd0p2")], 4), ([dict(self.MISSING, what="esp")], 4),
                             ([self.MISSING, {"code": "other"}], 4)):
            out = self.refusal(problems, rc)
            self.assertIn("FAIL", out, (problems, rc))
            self.assertIn("rc=1", out)
        self.assertIn("HARNESS", self.refusal([self.MISSING], 255, started=False))

    NOTE = ("note: --accept-empty: vtbd0p1: its boot code couldn't be read whole; it comes back empty; if it doesn't start, "
            "write it again from this rescue system: gpart bootcode -p /boot/gptzfsboot -i 1 DISK (DISK: the new disk)\n")

    def again(self, mode, zero_rc, note=NOTE, gpart_rc=0):
        (self.r / "cmds").unlink(missing_ok=True)
        (self.r / "logs/rebuild-boot.out").write_text(note)
        (self.r / "logs/rebuild-close.out").write_text(note)
        return self.funcs(mode, 'BU_DEV=vtbd0p1 BU_DISKI=0 BU_NUM=1; bootunread_again; echo "rc=$?"; cat "$R/cmds"',
                          f'echo "$2" >> "$R/cmds"; case $2 in "test -c "*) return {zero_rc} ;; gpart*) echo "partcode written to vtbd1p1"; return {gpart_rc} ;; esac')

    def test_again(self):
        out = self.again("fix", 1)
        self.assertIn("PASS bootunread: vtbd0p1 on the new disk (/dev/vtbd1p1) is all zeros", out)
        self.assertIn("PASS bootunread: the note's line run in the rescuer, DISK the new disk: "
                      "gpart bootcode -p /boot/gptzfsboot -i 1 vtbd1 (partcode written to vtbd1p1)", out)
        self.assertIn("rc=0", out)
        cmds = out.split("rc=0\n", 1)[1].splitlines()
        self.assertTrue(cmds[0].startswith("test -c /dev/vtbd1p1 || exit 3;"), cmds)
        self.assertEqual(cmds[1:], ["gpart bootcode -p /boot/gptzfsboot -i 1 vtbd1"])
        self.assertEqual((self.r / "logs/rebuild-bootunread-again.txt").read_text(), "partcode written to vtbd1p1\n")

    def test_again_wrong(self):
        self.assertIn("FAIL bootunread: vtbd0p1 on the new disk (/dev/vtbd1p1) was written", self.again("fix", 0))
        self.assertIn("HARNESS bootunread: /dev/vtbd1p1", self.again("fix", 3))
        out = self.again("fix", 1, note="note: nothing\n")
        self.assertIn("FAIL bootunread: load's --accept-empty note for vtbd0p1 gives no gpart bootcode line", out)
        self.assertNotIn("gpart bootcode", out.split("rc=1\n", 1)[1])
        out = self.again("fix", 1, note=self.NOTE + self.NOTE.replace("-i 1", "-i 2"))
        self.assertIn("gives more than one", out)
        self.assertIn("FAIL bootunread: the note's line in the rescuer", self.again("fix", 1, gpart_rc=1))

    def test_again_base_notes_only(self):
        for rc, said in ((0, "holds what BASE wrote"), (1, "is all zeros: BASE wrote nothing there")):
            out = self.again("base", rc)
            self.assertIn(f"note: bootunread: vtbd0p1 on the new disk (/dev/vtbd1p1) {said}", out)
            self.assertNotRegex(out, "PASS|FAIL")
            self.assertNotIn("gpart", out)

    def test_where_the_rebuild_takes_them(self):
        body = re.search(r"^phase_rebuild\(\) {.*?^}\n", BSD.read_text(), re.M | re.S).group(0)
        put = body.index('put "$rkey" "$R/dumps/src.json" $RH/layout.json')
        dev = body.index("bootunread_dev")
        accept = body.index('kf+=(--accept-empty "$BU_DEV")')
        edges = body.index('edges_read "$rkey" "$edges" "$R/logs/edges-before.txt"')
        refuse = body.index('bootunread_refusal "${map[@]}" "${bu_kf[@]}"')
        kf = body.index('map+=("${kf[@]}")')
        dry = body.index("load_step 0 dry-partition")
        after = body.index('"$R/logs/edges-after.txt"')
        again = body.index("bootunread_again")
        self.assertTrue(put < dev < accept < edges < refuse < kf < dry < after < again, "the refusal is inside the first and last MiB check")
        self.assertLess(again, body.index("vm_down \"$rkey\"\n    rm -f \"$try\""))
        self.assertLess(again, body.index("[[ ${HT_KEEP:-} == 1 ]] && { kept_or_down; return; }\n    [[ -z $geli$sr ]]"))


class GuestKey(unittest.TestCase):
    """HT_GUEST_KEY: gpass for a guest with no key of its own, only beside HT_NO_T2_ROW=1."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        (self.t / "key").write_text("bko-r11-vault-pass")
        (self.t / "empty").write_text("")

    def gkey(self, gpass="", **env):
        script = f"set -uo pipefail; G=debian13-zfs gpass={gpass}\n" + blocks(HT1, "guest-key")[0] + 'echo "[$gpass]"\n'
        return bash(script, env)

    def test_settings(self):
        self.assertEqual(self.gkey().stdout, "[]\n")
        r = self.gkey(HT_GUEST_KEY=str(self.t / "key"), HT_NO_T2_ROW="1")
        self.assertEqual((r.stdout, r.returncode), (f"[{os.path.realpath(self.t / 'key')}]\n", 0), r)
        for gpass, env, said in (("", {"HT_GUEST_KEY": str(self.t / "key")}, "HT_NO_T2_ROW=1"),
                                 ("", {"HT_GUEST_KEY": str(self.t / "none"), "HT_NO_T2_ROW": "1"}, "no file"),
                                 ("", {"HT_GUEST_KEY": str(self.t / "empty"), "HT_NO_T2_ROW": "1"}, "empty"),
                                 ("/w/vms/g/zfs-passphrase", {"HT_GUEST_KEY": str(self.t / "key"), "HT_NO_T2_ROW": "1"}, "a key of its own")):
            r = self.gkey(gpass, **env)
            self.assertEqual(r.returncode, 2, (env, r))
            self.assertIn(said, r.stderr)
            self.assertIn("HT_GUEST_KEY", r.stderr)

    def test_where_it_is(self):
        # Right after the guest's own key is looked for, and before ckey, the console's, is taken from it.
        text = HT1.read_text()
        at = text.index("# t2-only: guest-key\n# HT_GUEST_KEY=FILE")
        self.assertLess(text.index('gpass=""; for f in console-passphrase'), at)
        self.assertLess(at, text.index('ckey=$gpass; [[ $gpass != */luks-keyfile ]] || ckey=""'))
        self.assertEqual(len(blocks(HT1, "guest-key")), 2)
        self.assertIn('ht_note "set for a test: HT_GUEST_KEY=$gpass"', blocks(HT1, "guest-key")[1])


class Probe(unittest.TestCase):
    """HT_PROBE: a read-only script run in the source after its dump and in the restored system."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.r = self.t / "r"
        (self.r / "logs").mkdir(parents=True)
        (self.t / "probe.sh").write_text("echo PROP\necho 'END PROBE'\n")

    def settings(self, **env):
        return bash("set -uo pipefail\n" + blocks(HT1, "probe")[0] + 'echo "[$PROBE]"\n', env)

    def test_settings(self):
        self.assertEqual(self.settings().stdout, "[]\n")
        r = self.settings(HT_PROBE=str(self.t / "probe.sh"), HT_NO_T2_ROW="1")
        self.assertEqual((r.stdout, r.returncode), (f"[{os.path.realpath(self.t / 'probe.sh')}]\n", 0), r)
        for env, said in (({"HT_PROBE": str(self.t / "probe.sh")}, "HT_NO_T2_ROW=1"),
                          ({"HT_PROBE": str(self.t / "none"), "HT_NO_T2_ROW": "1"}, "no file")):
            r = self.settings(**env)
            self.assertEqual(r.returncode, 2, (env, r))
            self.assertIn(said, r.stderr)

    def probe(self, who, scp_rc=0, ssh=""):
        script = (STUBS + f"R={self.r}\n" + blocks(HT1, "probe")[0]
                  + f'scpk() {{ echo "scp $*" >> "$R/calls"; return {scp_rc}; }}\n'
                  + f'sshk() {{ echo "ssh $1 TMO=$TMO $2" >> "$R/calls"; {ssh or "cat " + str(self.t / "probe.sh") + " | sh"}\n}}\n'
                  + f"ht_probe {who} gk; echo rc=$?\n")
        return bash(script, {"HT_PROBE": str(self.t / "probe.sh"), "HT_NO_T2_ROW": "1"})

    def test_probe(self):
        out = self.probe("src")
        self.assertIn("rc=0", out.stdout)
        self.assertIn("note: HT_PROBE probe.sh in the source: exit 0, 2 lines (logs/probe-src.txt)", out.stdout)
        self.assertNotRegex(out.stdout, "PASS|FAIL|HARNESS")
        self.assertEqual((self.r / "logs/probe-src.txt").read_text(), "PROP\nEND PROBE\n")
        self.assertEqual((self.r / "logs/probe-src.rc").read_text(), "0\n")
        calls = (self.r / "calls").read_text().splitlines()
        self.assertEqual(calls[0], f"scp gk {os.path.realpath(self.t / 'probe.sh')} root@127.0.0.1:/run/ht-probe")
        self.assertEqual(calls[1], "ssh gk TMO=300 sh /run/ht-probe; r=$?; rm -f /run/ht-probe; exit $r")

    def test_its_exit_is_no_verdict(self):
        out = self.probe("dst", ssh="echo half; return 3")
        self.assertIn("rc=0", out.stdout)
        self.assertIn("note: HT_PROBE probe.sh in the restored system: exit 3, 1 lines (logs/probe-dst.txt)", out.stdout)
        self.assertNotRegex(out.stdout, "PASS|FAIL|HARNESS")
        self.assertEqual((self.r / "logs/probe-dst.rc").read_text(), "3\n")
        (self.r / "calls").unlink()
        out = self.probe("dst", scp_rc=1)
        self.assertIn("exit scp, 0 lines", out.stdout)
        self.assertNotIn("ssh", (self.r / "calls").read_text())

    def test_the_key(self):
        (self.t / "pass").write_text("made up words\n")
        env = {"HT_PROBE": str(self.t / "probe.sh"), "HT_NO_T2_ROW": "1", "HT_PROBE_KEY": "1"}
        self.assertEqual(self.settings(**env).returncode, 0)
        for change, said in (({"HT_PROBE_KEY": "yes"}, "1 or unset"), ({"HT_PROBE": ""}, "goes with HT_PROBE")):
            r = self.settings(**dict(env, **change))
            self.assertEqual(r.returncode, 2, change)
            self.assertIn(said, r.stderr)
        g = self.t / "guest-pass"
        script = (STUBS + f"R={self.r} gpass={self.t}/pass\n" + blocks(HT1, "probe")[0] + "scpk() { :; }\n"
                  + 'sshk() { echo "$2" >> "$R/calls"; case $2 in\n'
                  + f'  *"cat > /run/ht-probe-pass") [ "${{PUT_RC:-0}}" = 0 ] || return 255; cat > {g} ;;\n'
                  + f'  "rm -f /run/ht-probe-pass") rm -f {g} ;;\n'
                  + f'  *) wc -c < {g}; return "${{PROBE_RC:-0}}" ;;\n  esac; }}\nht_probe src gk; echo rc=$?\n')
        put, probe, rm = ("umask 077; cat > /run/ht-probe-pass", "sh /run/ht-probe; r=$?; rm -f /run/ht-probe; exit $r",
                          "rm -f /run/ht-probe-pass")
        for rc in ("0", "124"):   # (a probe that ran out of time too)
            r = bash(script, dict(env, PROBE_RC=rc))
            self.assertIn(f"exit {rc}, 1 lines", r.stdout)
            self.assertEqual((self.r / "calls").read_text().splitlines(), [put, probe, rm])
            self.assertEqual((self.r / "logs/probe-src.txt").read_text().strip(), "13", "typed: no final newline")
            self.assertFalse(g.exists())
            for f in (self.r / "logs").iterdir():
                self.assertNotIn("made up words", f.read_text(), f.name)
            (self.r / "calls").unlink()
        self.assertIn("exit key, 0 lines", bash(script, dict(env, PUT_RC="1")).stdout)
        self.assertEqual((self.r / "calls").read_text().splitlines(), [put, rm], "no probe without its key")

    def test_none_without_it(self):
        r = bash(STUBS + f"R={self.r}\n" + blocks(HT1, "probe")[0] + "sshk() { echo called; }\nscpk() { echo called; }\nht_probe src gk; echo rc=$?\n")
        self.assertEqual(r.stdout, "rc=0\n")

    def test_where_the_drivers_call_it(self):
        text = HT1.read_text()
        src = re.search(r"^phase_source\(\) {.*?^}\n", text, re.M | re.S).group(0)
        at = src.index('ht_probe src "$gkey"')
        self.assertLess(src.index('sshk "$gkey" /root/bko-holt dump "${dflags[@]}" > "$R/dumps/src.json"'), at)
        self.assertLess(at, src.index('ht_redump "$gkey" /root gput "${dflags[@]}"'))
        self.assertLess(at, src.index("vm_down \"$gkey\"\n# t2-only: rolog\n    [[ -z $ROLOG ]] || rolog_host_check"))
        ver = re.search(r"^phase_verify\(\) {.*?^}\n", text, re.M | re.S).group(0)
        at = ver.index('ht_probe dst "$gkey"')
        self.assertLess(ver.index('bootstate "$gkey" > "$R/logs/restored-bootstate.txt"'), at)
        self.assertLess(at, ver.index('> "$R/dumps/dst.json" 2> "$R/logs/restored-dump.err"'))
        self.assertEqual(len(blocks(HT1, "probe")), 4)


# A cryptsetup over container files of JSON: {"uuid", "version", "slots": {N: [KEY, COST...]}}.
FAKE_CRYPTSETUP = r"""#!/usr/bin/env python3
import json, sys
cmd, args = sys.argv[1], sys.argv[2:]
try:
    c = json.load(open(args[-1]))
except (OSError, ValueError):
    sys.exit(1)
opts = dict(a[2:].split("=", 1) for a in args if a.startswith("--") and "=" in a)
if cmd == "luksUUID":
    print(c["uuid"])
elif cmd == "luksDump" and c["version"] == 1:
    print("LUKS header information for x\n\nVersion:       \t1\nHash spec:     \tsha256\nMK digest:     \taa bb \nMK iterations: \t1000\n")
    for n in range(8):
        s = c["slots"].get(str(n))
        print(f"Key Slot {n}: ENABLED\n\tIterations:         \t{s[1]}\n\tSalt:  \tSECRETSALT\n\tAF stripes:            \t4000" if s else f"Key Slot {n}: DISABLED")
elif cmd == "luksDump":
    print("LUKS header information\nVersion:       \t2\n\nData segments:\n  0: crypt\n\tsector: 512 [bytes]\n\nKeyslots:")
    for n, s in c["slots"].items():
        print(f"  {n}: luks2\n\tKey:        512 bits\n\tPBKDF:      {s[1]}")
        print(f"\tHash:       sha256\n\tIterations: {s[2]}" if s[1] == "pbkdf2" else f"\tTime cost:  {s[2]}\n\tMemory:     {s[3]}\n\tThreads:    {s[4]}")
        print("\tSalt:       SECRETSALT\n\tAF hash:    sha256\n\tDigest ID:  0")
    print("Tokens:\nDigests:\n  0: pbkdf2\n\tHash:       sha256\n\tIterations: 1000")
elif cmd == "open":
    assert "--test-passphrase" in args
    key = open(opts["key-file"]).read()[int(opts.get("keyfile-offset", 0)):]
    key = key[:int(opts.get("keyfile-size", len(key)))]
    if c.get("broken"):
        print("Device is busy.", file=sys.stderr); sys.exit(5)
    s = c["slots"].get(opts["key-slot"])
    sys.exit(1 if s is None else 0 if s[0] == key else 2)
elif cmd != "isLuks":
    sys.exit(99)
"""
CMPSLOTS = HOLT / "cmp-keyslots.py"


class KeySlots(unittest.TestCase):
    """probe/luks-keyslots.sh, by sh over a made-up root, and cmp-keyslots.py on its two records."""

    U2, U3 = "8c1c30fd-0000-4000-8000-000000000002", "d7c7efae-0000-4000-8000-000000000003"

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-cmp-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        (self.t / "bin").mkdir()
        (self.t / "bin/cryptsetup").write_text(FAKE_CRYPTSETUP)
        (self.t / "bin/cryptsetup").chmod(0o755)
        (self.t / "run/logs").mkdir(parents=True)

    def side(self, who, containers, files=(), crypttab="", passphrase="words", etc=()):
        """One system's record: CONTAINERS {device: JSON}, FILES {path: text}."""
        root = self.t / who
        for d in ("run", "etc", "proc", "dev", "sys/class/block/loop0", "sys/class/block/sda"):
            (root / d).mkdir(parents=True, exist_ok=True)
        for dev, c in containers.items():
            (root / "sys/class/block" / dev / "holders/dm-0/dm").mkdir(parents=True)
            (root / "sys/class/block" / dev / "holders/dm-0/dm/name").write_text(f"luks-{dev}\n")
            (root / "dev" / dev).write_text(json.dumps(c))
        for path, text in dict(files, **dict(etc)).items():
            (root / path.lstrip("/")).parent.mkdir(parents=True, exist_ok=True)
            (root / path.lstrip("/")).write_text(text)
        (root / "etc/crypttab").write_text(crypttab)
        if passphrase is not None:
            (root / "run/ht-probe-pass").write_text(passphrase)
        r = subprocess.run(["sh", str(HOLT / "probe/luks-keyslots.sh")], capture_output=True, text=True,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "KEYSLOTS_ROOT": str(root)})
        (self.t / f"run/logs/probe-{who}.txt").write_text(r.stdout)
        self.assertEqual([p.name for p in (root / "run").iterdir()], ["ht-probe-pass"] if passphrase is not None else [])
        for secret in ("words", "KEYBYTES", "SECRETSALT", "aa bb"):
            self.assertNotIn(secret, r.stdout + r.stderr)
        return r

    def cmp(self):
        return subprocess.run([sys.executable, str(CMPSLOTS), str(self.t / "run")], capture_output=True, text=True)

    KEY = {"/crypto_keyfile.bin": "KEYBYTES"}

    def lite(self, *slots, uuid=None):
        return {"uuid": uuid or self.U2, "version": 1, "slots": dict(slots)}

    P, K, TMP = ("0", ["words", 4301850]), ("1", ["KEYBYTES", 5753502]), ("7", ["random", 4301850])

    def two(self, *slots):
        return {"nvme0n1p2": self.lite(*slots), "nvme0n1p3": self.lite(*slots, uuid=self.U3)}

    def test_the_record(self):
        r = self.side("src", self.two(self.P, self.K), self.KEY, f"luks-x UUID={self.U2} none luks\n")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        want = []
        for u, d in ((self.U2, "nvme0n1p2"), (self.U3, "nvme0n1p3")):
            want += [f"LUKS\t{u}\t/dev/{d}\t1\tluks-{d}", f"SLOT\t{u}\t0\tpbkdf2 sha256 iterations=4301850",
                     f"SLOT\t{u}\t1\tpbkdf2 sha256 iterations=5753502", f"KEY\t{u}\tpassphrase\t0", f"KEY\t{u}\t/crypto_keyfile.bin\t1"]
        self.assertEqual(r.stdout.splitlines(), [*want, "END PROBE"])

    def test_luks2_and_the_keys(self):
        c = {"uuid": self.U2, "version": 2, "slots": {"0": ["words", "argon2id", 4, 1048576, 4], "3": ["YB", "pbkdf2", 1000],
                                                      "4": ["words", "pbkdf2", 9]}}
        r = self.side("src", {"vda2": c}, {"/etc/k one": "x", "/etc/keys/a.key": "KEYBYTES", "/etc/cryptsetup-keys.d/r.key": "z"},
                      "# a comment\nroot UUID=x /etc/keys/a.key luks,keyfile-offset=2,keyfile-size=2\nd UUID=y /dev/disk/k luks\ne UUID=z /gone luks\n",
                      etc={"/etc/cryptsetup-initramfs/conf-hook": 'KEYFILE_PATTERN="/etc/keys/*.key:/nothing"\n',
                           "/etc/mkinitcpio.conf": "FILES=(/hook.bin)\n", "/hook.bin": "h",
                           "/etc/dracut.conf.d/k.conf": 'install_items+=" /dracut.bin "\n', "/dracut.bin": "d",
                           "/proc/cmdline": f"quiet rd.luks.key={self.U2}=/line.bin:UUID=1\n", "/line.bin": "l"})
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIn("\t0\targon2id time=4 memory=1048576 threads=4\n", r.stdout)
        self.assertIn("\t3\tpbkdf2 sha256 iterations=1000\n", r.stdout)
        keys = [line.split("\t")[2:] for line in r.stdout.splitlines() if line.startswith("KEY")]
        self.assertEqual(keys, [["passphrase", "0,4"], ["/etc/keys/a.key from 2 size 2", "3"], ["/gone", "missing"],
                                ["/etc/cryptsetup-keys.d/r.key", "none"], ["/etc/keys/a.key", "none"], ["/hook.bin", "none"],
                                ["/dracut.bin", "none"], ["/line.bin", "none"]])

    def test_the_same(self):
        for who in ("src", "dst"):
            self.side(who, self.two(self.P, self.K), self.KEY)
        r = self.cmp()
        self.assertEqual((r.returncode, r.stderr), (0, ""), r)
        self.assertIn("  source   (/dev/nvme0n1p3, open as luks-nvme0n1p3): active keyslots 0, 1\n"
                      "    0: pbkdf2 sha256 iterations=4301850; opened by passphrase\n"
                      "    1: pbkdf2 sha256 iterations=5753502; opened by /crypto_keyfile.bin\n", r.stdout)
        self.assertTrue(r.stdout.endswith("RESULT: the same keyslots, costs and keys\n"))

    def test_a_lost_key(self):
        self.side("src", self.two(self.P, self.K), self.KEY)
        c = self.two(self.P, self.K)
        del c["nvme0n1p3"]["slots"]["0"]
        self.side("dst", c, self.KEY)
        r = self.cmp()
        self.assertEqual(r.returncode, 3, r)
        self.assertEqual(r.stdout.count("LOST:"), 1)
        self.assertLess(r.stdout.index(self.U3), r.stdout.index("  LOST: passphrase opened keyslot 0 in the source and opens none now\n"))
        self.assertIn("  DIFFERS: keyslot numbers: 0, 1 -> 1\n", r.stdout)
        self.assertIn("RESULT: 1 LOST", r.stdout)

    def test_a_lost_key_file_and_container(self):
        self.side("src", self.two(self.P, self.K), self.KEY)
        self.side("dst", {"vda2": self.lite(self.P, self.K)})
        r = self.cmp()
        self.assertEqual(r.returncode, 3)
        self.assertIn("LOST: /crypto_keyfile.bin opened keyslot 1 in the source and opens none now (no such file in the restored system)", r.stdout)
        self.assertIn("LOST: no such container in the restored system", r.stdout)

    def test_other_differences(self):
        self.side("src", {"vda2": self.lite(self.P, self.K)}, self.KEY)
        self.side("dst", {"vda2": self.lite(("1", ["words", 4301850]), ("2", ["KEYBYTES", 9]), self.TMP)}, self.KEY)
        r = self.cmp()
        self.assertEqual(r.returncode, 1, r)
        for said in ("keyslot numbers: 0, 1 -> 1, 2, 7", "passphrase: opened keyslot 0, opens 1 now", "/crypto_keyfile.bin: opened keyslot 1, opens 2 now",
                     "keyslot 1's cost: pbkdf2 sha256 iterations=5753502 -> pbkdf2 sha256 iterations=4301850",
                     "the restored keyslot 7 is opened by no key tried (load's temporary key, left?)"):
            self.assertIn(f"  DIFFERS: {said}\n", r.stdout)
        self.assertNotIn("LOST", r.stdout)

    def test_one_of_a_keys_two_slots_gone(self):
        self.side("src", {"vda2": self.lite(self.P, ("2", ["words", 5]))})
        self.side("dst", {"vda2": self.lite(self.P)})
        r = self.cmp()
        self.assertEqual(r.returncode, 1)
        self.assertIn("  DIFFERS: passphrase: opened keyslot 0, 2, opens 0 now\n", r.stdout)

    def test_what_cannot_be_compared(self):
        good = {"vda2": self.lite(self.P, self.K)}
        self.side("src", good, self.KEY)
        self.assertEqual(self.cmp().returncode, 2, "no probe-dst.txt")
        dst = self.t / "run/logs/probe-dst.txt"
        src = (self.t / "run/logs/probe-src.txt").read_text()
        for text, said in ((src.replace("END PROBE\n", ""), "no END PROBE line"), ("", "no END PROBE line"), ("END PROBE\n", "no LUKS container"),
                           (src.replace("SLOT", "SLAT"), "isn't the probe's"),
                           (src.replace("passphrase\t0", "passphrase\tmissing"), "tried on one side only")):
            dst.write_text(text)
            r = self.cmp()
            self.assertEqual((r.returncode, "RESULT" in r.stdout), (2, False), (said, r))
            self.assertIn(said, r.stderr)
        r = self.side("dst", {"vda2": dict(good["vda2"], broken=True)}, self.KEY)
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"ERR\t{self.U2}\tpassphrase\tkeyslot 0: exit 5: Device is busy.\n", r.stdout)
        r = self.cmp()
        self.assertEqual(r.returncode, 2)
        self.assertIn("exit 5", r.stderr)

    def test_no_key_opened_the_source(self):
        for who in ("src", "dst"):
            self.side(who, {"vda2": self.lite(self.TMP)}, passphrase=None)
        r = self.cmp()
        self.assertEqual(r.returncode, 2)
        self.assertIn("NOTE: the passphrase was tried on neither side", r.stdout)
        self.assertIn("no key tried opened a container of the source", r.stderr)

    def test_no_container(self):
        r = self.side("src", {})
        self.assertEqual((r.stdout, r.returncode), ("END PROBE\n", 3))


if __name__ == "__main__":
    unittest.main()
