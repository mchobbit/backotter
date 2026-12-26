"""ht1.sh's HT_KEEP_LUKS and HT_LOAD_ARGS, their two preps (prep/luks-damage-first.sh and
luks-damage-both.sh) and judge.py's --luks-defaults: a LUKS2 header the dump can't read
(testvm/holttest1d/README.md, "A LUKS2 header the dump can't read").  The preps run on a file that
stands for the device, the driver's functions with fake ssh.  No VM, no root, no host."""

import copy
import hashlib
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
HT1 = HOLT / "ht1.sh"
JUDGE = HOLT / "judge.py"
PREPS = {1: HOLT / "prep" / "luks-damage-first.sh", 2: HOLT / "prep" / "luks-damage-both.sh"}
CORPUS = TESTS.parent.parent.parent / "holt" / "tests" / "corpus" / "ubuntu26-luks" / "src.json"
SIZE = 16384


def blocks(path, name="luksunread"):
    """The text of PATH's "# t2-only: NAME" blocks."""
    return re.findall(rf"^# t2-only: {name}\n(.*?)^# t2-only-end\n", path.read_text(), re.M | re.S)


def function(name):
    m = re.search(rf"^{re.escape(name)}\(\) {{.*?(?:^}}| }})\n", HT1.read_text(), re.M | re.S)
    assert m, f"no function {name} in ht1.sh"
    return m.group(0)


def header():
    """Two whole LUKS2 header copies, and the start of what follows them."""
    out = b""
    for at in (0, SIZE):
        h = bytearray(SIZE)
        h[:6] = b"SKUL\xba\xbe" if at else b"LUKS\xba\xbe"
        h[6:8], h[8:16], h[16:24] = b"\0\2", SIZE.to_bytes(8, "big"), (3).to_bytes(8, "big")
        h[4096:4110] = b'{"keyslots":{}'
        h[448:480] = hashlib.sha256(h).digest()
        out += bytes(h)
    return out + os.urandom(65536)


class Preps(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="luksunread-")
        self.addCleanup(t.cleanup)
        self.t = t = Path(t.name)
        for d in ("sys/dm-0/dm", "sys/dm-0/slaves", "sys/dm-1/dm", "sys/dm-1/slaves", "dev", "run", "bin"):
            (t / d).mkdir(parents=True)
        (t / "sys/dm-0/dm/uuid").write_text("CRYPT-LUKS2-bc00-dm_crypt-0\n")
        (t / "sys/dm-0/slaves/vda3").write_text("")
        (t / "sys/dm-1/dm/uuid").write_text("LVM-abc\n")
        (t / "sys/dm-1/slaves/dm-0").write_text("")
        for f in ("blockdev", "systemctl", "cryptsetup"):
            (t / "bin" / f).write_text(f'#!/bin/sh\necho "{f} $*" >> {t}/calls\n')
            (t / "bin" / f).chmod(0o755)
        self.head = header()
        (t / "dev/vda3").write_bytes(self.head)

    def run_text(self, text, real=False):
        for a, b in (("/sys/class/block/", f"{self.t}/sys/"), ("/dev/$1", f"{self.t}/dev/$1"), ("/run/", f"{self.t}/run/")):
            text = text if real else text.replace(a, b)
        return subprocess.run(["sh", "-c", text], capture_output=True, text=True,
                              env={"PATH": f"{self.t}/bin:{os.environ['PATH']}"})

    def damage(self):
        return self.run_text((self.t / "run/ht-luks-damage").read_text(), real=True)

    def test_damage_and_undo(self):
        for copies, prep in PREPS.items():
            with self.subTest(copies=copies):
                r = self.run_text(prep.read_text())
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertEqual(r.stdout.splitlines()[-1], "LUKS-UNREAD vda3")
                self.assertNotRegex(r.stdout, r"(?m)^(REBOOT|AGAIN)$")
                self.assertEqual((self.t / "dev/vda3").read_bytes(), self.head, "the prep only readies it")
                d = self.damage()
                self.assertEqual(d.returncode, 0, d.stdout + d.stderr)
                self.assertEqual(d.stdout.count("read back from the disk"), copies)
                b = (self.t / "dev/vda3").read_bytes()
                want = bytearray(self.head)
                for i in range(copies):
                    want[i * SIZE + 4096:i * SIZE + 4105] = b"BKODAMAGE"
                self.assertEqual(b, bytes(want), "nothing but the metadata of the copies meant")
                u = self.run_text((self.t / "run/ht-luks-undo").read_text(), real=True)
                self.assertEqual(u.returncode, 0, u.stdout + u.stderr)
                self.assertIn("copy 1 still damaged", u.stdout)
                self.assertEqual((self.t / "dev/vda3").read_bytes(), self.head)
        self.assertNotIn("cryptsetup", (self.t / "calls").read_text(), "it would repair the first copy")

    def test_a_damage_that_did_not_land_fails(self):
        # A dd that writes nothing to the device: the read back says so.
        (self.t / "bin/dd").write_text(
            '#!/bin/sh\ncase "$*" in *of=*vda3*) cat >/dev/null; exit 0 ;; esac\nPATH=/usr/bin:/bin exec dd "$@"\n')
        (self.t / "bin/dd").chmod(0o755)
        for prep in PREPS.values():
            self.assertEqual(self.run_text(prep.read_text()).returncode, 0)
            r = self.damage()
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("didn't reach the disk", r.stdout)

    def test_the_undo_says_a_repair(self):
        # As cryptsetup's: the first copy whole again before the undo.
        self.assertEqual(self.run_text(PREPS[1].read_text()).returncode, 0)
        self.assertEqual(self.damage().returncode, 0)
        (self.t / "dev/vda3").write_bytes(self.head)
        u = self.run_text((self.t / "run/ht-luks-undo").read_text(), real=True)
        self.assertEqual(u.returncode, 0, u.stdout + u.stderr)
        self.assertIn("copy 1 was repaired", u.stdout)

    def test_not_one_luks2_container_fails(self):
        (self.t / "sys/dm-1/dm/uuid").write_text("CRYPT-LUKS2-bc01-other\n")
        for prep in PREPS.values():
            self.assertNotEqual(self.run_text(prep.read_text()).returncode, 0)
        self.assertEqual((self.t / "dev/vda3").read_bytes(), self.head)

    def test_the_two_are_one_script(self):
        code = [[ln for ln in p.read_text().splitlines() if not ln.startswith(("#", "COPIES="))] for p in PREPS.values()]
        self.assertEqual(*code)


class Driver(unittest.TestCase):
    """The checks around the dump and before the rebuild, with a fake sshk."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="luksunread-")
        self.addCleanup(t.cleanup)
        self.r = Path(t.name)
        for d in ("logs", "dumps"):
            (self.r / d).mkdir()

    def luks(self, **c):
        return {"storage": {"disks": [{"name": "vda", "partitions": [
            {"name": "vda3", "content": dict({"type": "crypto_LUKS", "version": "2"}, **c)}]}]}}

    def bash(self, call, sshk, env=""):
        text = "".join(function(f) for f in (
            "lunread_devs", "lunread_accepted", "lunread_errors", "lunread_damage", "lunread_source", "lunread_refusal", "lunread_judge"))
        script = f"""set -uo pipefail
R={self.r} gkey=g rkey=r RHOLT=bko-holt HT_SOURCE_PREP=prep/luks-damage-both.sh LOAD_ARGS=()
ok() {{ echo "PASS $*"; }}; bad() {{ echo "FAIL $*"; }}; harness() {{ echo "HARNESS $*"; }}; say() {{ echo "$*"; }}
sshk() {{ {sshk}
}}
{env}
{text}
{call}; echo "rc=$?"
"""
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
        self.assertEqual(r.stderr, "")
        return r.stdout

    def source(self, first, second, undo=0):
        (self.r / "logs/source-prep.txt").write_text("/dev/vda3: damaged\nLUKS-UNREAD vda3\n")
        (self.r / "dumps/src.json").write_text(json.dumps(first))
        (self.r / "second.json").write_text(json.dumps(second))
        return self.bash("lunread_source", f'case $2 in *ht-luks-undo) return {undo} ;; *) cat "$R/second.json" ;; esac')

    def test_damage(self):
        self.assertEqual(self.bash("lunread_damage", "echo called"), "rc=0\n", "no device named")
        (self.r / "logs/source-prep.txt").write_text("LUKS-UNREAD vda3\n")
        self.assertRegex(self.bash("lunread_damage", 'echo "$2"'), r"^PASS .*sh /run/ht-luks-damage.*\nrc=0\n$")
        out = self.bash("lunread_damage", "return 1")
        self.assertRegex(out, r"^HARNESS .*\nrc=1\n$")

    def test_the_damage_is_the_last_thing_before_the_dump(self):
        body = re.search(r"^phase_source\(\) {.*?^}\n", HT1.read_text(), re.M | re.S).group(0)
        at = body.index("lunread_damage")
        dump = body.index('sshk "$gkey" /root/bko-holt dump "${dflags[@]}"')
        self.assertLess(body.index('"$HEALTH"'), at, "its cryptsetup status repairs a damaged first copy")
        self.assertNotIn("sshk", body[at:dump])

    def test_source(self):
        bad, good = self.luks(json_error="unexpected character at 0"), self.luks()
        out = self.source(bad, good)
        self.assertIn("rc=0", out)
        self.assertNotRegex(out, "FAIL|HARNESS")
        self.assertEqual(json.loads((self.r / "dumps/src-read.json").read_text()), good)

    def test_source_without_json_error_is_harness(self):
        bad, good = self.luks(json_error="x"), self.luks()
        for first, second, undo in ((good, good, 0), ({"storage": {}}, good, 0), (bad, bad, 0), (bad, good, 1)):
            out = self.source(first, second, undo)
            self.assertIn("HARNESS", out)
            self.assertNotIn("FAIL", out)
            self.assertIn("rc=1", out)

    def test_source_with_no_damage_named_is_left_alone(self):
        (self.r / "logs/source-prep.txt").write_text("nothing\n")
        self.assertEqual(self.bash("lunread_source", "echo called"), "rc=0\n")

    ACCEPT = "LOAD_ARGS=(--accept-luks-defaults vda3)"
    UNREAD = {"code": "luks_unread", "dev": "vda3", "accept": True}

    def refusal(self, problems, rc=4, started=True, env=ACCEPT):
        (self.r / "plan.json").write_text(json.dumps({"problems": problems}))
        return self.bash("lunread_refusal --map vda=vdb --key-file c=/mnt/share/passphrase",
                         f'echo "$2" > "$R/cmd"; {"echo started >&2; " if started else ""}cat "$R/plan.json"; return {rc}', env)

    def test_refusal(self):
        out = self.refusal([self.UNREAD])
        self.assertIn("PASS", out)
        self.assertIn("rc=0", out)
        cmd = (self.r / "cmd").read_text()
        self.assertIn("--key-file c=/run/ht1-luksunread/passphrase --json", cmd)
        self.assertNotIn("--accept-luks-defaults", cmd)
        self.assertNotIn("--commit", cmd)

    def test_refusal_wrong(self):
        for problems, rc in (([], 0), ([self.UNREAD], 0), ([], 4), ([dict(self.UNREAD, accept=False)], 4),
                             ([dict(self.UNREAD, dev="vda4")], 4), ([self.UNREAD, {"code": "other"}], 4)):
            out = self.refusal(problems, rc)
            self.assertIn("FAIL", out, (problems, rc))
            self.assertIn("rc=1", out)
        self.assertIn("HARNESS", self.refusal([self.UNREAD], 255, started=False))

    def test_no_accept_no_refusal(self):
        self.assertEqual(self.refusal([self.UNREAD], env=""), "rc=0\n")

    def test_judge_args(self):
        call = 'jsrc=old how=(); lunread_judge; echo "$jsrc ${how[*]}"'
        self.assertIn("old --luks-defaults vda3\n", self.bash(call, ":", self.ACCEPT))
        (self.r / "dumps/src-read.json").write_text("{}")
        self.assertIn(f"{self.r}/dumps/src-read.json \n", self.bash(call, ":"))


class Cells(unittest.TestCase):
    """No Test2 cell keys the new lines, and no other run reaches them."""

    def test_no_cell_keys_them(self):
        for p, word in ((HT1, b"LUNREAD"), (HT1, b"HT_LOAD_ARGS"), (HT1, b"lunread_"), (JUDGE, b"luks_made"), (JUDGE, b"LUKS_DEFAULTS")):
            data = p.read_bytes()
            self.assertIn(word, data)
            for variant in (None, "bigger", "img", "reformat-ext4", "bs2", "json"):
                self.assertNotIn(word, keys.only_text(data, variant), (p.name, variant))

    def settings(self, **env):
        """ht1.sh's first block, as it stands, in a plain run but for ENV."""
        script = ("set -uo pipefail; VARIANT=${V:-} RF_VARIANT= JSON_RUN= RESCUE= ROLOG=\nht_t2_row() { echo row; }\n"
                  + blocks(HT1)[0] + 'echo "[$LUNREAD] ${LOAD_ARGS[*]}"; ht_t2_row\n')
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                              env=dict({"PATH": os.environ["PATH"]}, **env))

    def test_settings(self):
        self.assertEqual(self.settings().stdout, "[] \nrow\n")
        for env in ({"HT_KEEP_LUKS": "1"}, {"HT_LOAD_ARGS": "--accept-luks-defaults vda3"}):
            r = self.settings(**env)
            self.assertTrue(r.stdout.startswith("[1] " + env.get("HT_LOAD_ARGS", "")), r)
            self.assertNotIn("row\n", r.stdout, "no ledger row")
        for env in ({"HT_KEEP_LUKS": "2"}, {"HT_KEEP_LUKS": "1", "V": "bigger"}, {"HT_LOAD_ARGS": "--a $(id)"},
                    {"HT_LOAD_ARGS": "a;b"}):
            self.assertEqual(self.settings(**env).returncode, 2, env)


@unittest.skipUnless(CORPUS.exists(), "needs the holt corpus")
class Judge(unittest.TestCase):
    def judge(self, change, *args):
        src = json.loads(CORPUS.read_text())
        dst = copy.deepcopy(src)
        part = next(p for p in dst["storage"]["disks"][0]["partitions"] if p["name"] == "vda3")
        change(part["content"])
        with tempfile.TemporaryDirectory(prefix="luksunread-") as t:
            for n, d in (("src", src), ("dst", dst)):
                Path(t, n).write_text(json.dumps(d))
            r = subprocess.run([sys.executable, "-I", str(JUDGE), *args, f"{t}/src", f"{t}/dst"], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def both(self, change):
        """judge.py's exit without --luks-defaults vda3 and with it."""
        return self.judge(change)[0], self.judge(change, "--luks-defaults", "vda3")[0]

    def test_named_fields_alone(self):
        def kdf(c):
            c["keyslots"][0].update(kdf_time=4, kdf_memory=1048576, kdf_cpus=4)

        def cipher(c):
            c["segments"][0]["encryption"] = c["keyslots"][0]["cipher"] = "aes-xts-plain"
            c["keyslots"][0]["key_bits"] = 256

        def tokens(c):
            c["tokens"].append({"id": "0", "type": "systemd-tpm2", "keyslots": ["0"]})

        for f in (kdf, cipher, tokens):
            self.assertEqual(self.both(f), (1, 0), f.__name__)
        self.assertEqual(self.both(lambda c: None), (0, 0))

    def test_everything_else_still_counts(self):
        def seg(k, v):
            return lambda c: c["segments"][0].update({k: v})

        def top(k, v):
            return lambda c: c.update({k: v})

        for f in (seg("offset", "8388608"), seg("sector_size", 4096), top("uuid", "bc000000-0000-4000-8000-00000000dead"),
                  top("label", "x"), top("config_flags", ["allow-discards"]), top("header_size", 32768),
                  top("json_error", "x"), lambda c: c["keyslots"].append(dict(c["keyslots"][0], id="1"))):
            self.assertEqual(self.both(f), (1, 1))

    def test_a_device_without_luks2_is_refused(self):
        rc, out = self.judge(lambda c: None, "--luks-defaults", "vda2")
        self.assertNotEqual(rc, 0)
        self.assertIn("no LUKS2 container on vda2", out)


if __name__ == "__main__":
    unittest.main()
