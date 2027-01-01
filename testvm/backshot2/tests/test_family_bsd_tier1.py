"""The BSDs' tiers 1 and 2 (bs2lib/bsd.py, bs2-bsd.sh; 2026-12-20): every BSD corpus
source is built (freebsd15-geli-ufs too, its GELI key slot 1's key file at tier 0), its
content drift on UFS and FFS only, the plant and change scripts make what content.plan()
and content.change() say (run here with sh, in a temporary directory, chown stood in),
tier 1's environment carries the platform's bko-holt, never bs2-host's Linux one, the
ledger keys its rows to the platform's binaries, and the case mode's hooks (sourced in
bash with ht1-bsd.sh's functions stood in) take the case's layout, targets, snapshot and
judge.  Nothing here reaches a host or runs a VM."""

import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
import corpus_cases as K  # noqa: E402
from test_bs2_hosts import load_bs2, load_host  # noqa: E402
from bs2lib import bsd as BSD, content as C, families as F, generate as G, sources as S, tier0 as T0, tier1 as T1  # noqa: E402

BS2_DIR = os.path.dirname(HERE)
B = load_bs2()
BSD_GUESTS = sorted(g for g in K.guests() if (F.family_of(g, K.dump(g)) or F.Family("")).name in BSD.FAMILIES)
UFS_FFS = {"freebsd15-geli-ufs": "ufs", "ghostbsd26": "ufs", "hardenedbsd15": "ufs", "alpinebsd": "ffs", "netbsd11": "ffs", "openbsd8": "ffs"}


class Classes(unittest.TestCase):
    def test_every_bsd_source_is_built(self):
        self.assertGreaterEqual(len(BSD_GUESTS), 14)
        for g in BSD_GUESTS:
            c = S.classify(g)
            self.assertTrue(c.built, c.phrase())
            self.assertIn("ht1-bsd.sh", c.why, g)
            self.assertNotIn(g, S.tier0_only())
            self.assertTrue(BSD.is_bsd(g), g)
            self.assertEqual(F.hooks(g, K.dump(g)).tier1, BSD.TIER1, g)
            self.assertIn(g, B.OTHER_SOURCES)
            self.assertEqual(B.n_of(20, g), 20)
            # Tier 2 on the UEFI ones only (alpinebsd, dragonfly6-uefi, freebsd15-geli, freebsd15-geli-ufs).
            self.assertEqual(B.tier2_of(g, list(B.SOURCES)) > 0, S.uefi(g), g)
        self.assertEqual({g for g in BSD_GUESTS if S.uefi(g)}, {"alpinebsd", "dragonfly6-uefi", "freebsd15-geli", "freebsd15-geli-ufs"})
        self.assertFalse(BSD.is_bsd("debian13") or BSD.is_bsd("omnios60") or BSD.is_bsd("nosuch"))

    def test_seconds_reuse_nothing(self):
        wall = S.holt_rows()["openbsd8"][0]
        self.assertEqual(S.secs("openbsd8", 1), (S.MEASURED["openbsd8"][1], "measured"))   # A4's farm proofs
        with mock.patch.dict(S.MEASURED, clear=False):
            del S.MEASURED["openbsd8"]
            self.assertEqual(S.secs("openbsd8", 1), (max(S.FLOOR_S, int(round(wall))), "est."))
        self.assertEqual(S.secs("debian13", 1)[0] < S.holt_rows()["debian13"][0], True)   # (Linux: REUSE)

    def test_content_on_ufs_and_ffs_only(self):
        for g in BSD_GUESTS:
            d = K.dump(g)
            want = BSD.RECIPE_OF.get(UFS_FFS.get(g))
            self.assertEqual(F.hooks(g, d).recipe(d), want, g)
            self.assertEqual(BSD.writable(d)[1], g in UFS_FFS, g)
            drawn = [c for c in K.cases(g) if c.get("content")]
            self.assertEqual(bool(drawn), g in UFS_FFS, g)
        for name in ("ufs-1", "ffs-1"):
            r = C.recipe_of(name)
            self.assertEqual(r["deep"], 0)   # (BSD's PATH_MAX: 1,024 bytes)
            es = C.plan({"recipe": name, "seed": 7}, r["fs"][0], symlink_max=BSD.SYMLINK_MAX)
            self.assertFalse([e for e in es if e.get("xattrs") or e.get("flags") or e["kind"] in ("chr", "blk")])
            self.assertFalse([e for e in es if len(bytes.fromhex(e["path"])) + len(C.DIR) + 9 > 1023])
            long = next(e for e in es if bytes.fromhex(e["path"]) == b"a/long")
            self.assertLessEqual(len(bytes.fromhex(long["to"])), BSD.SYMLINK_MAX)
            # mtree -c's 1,024-byte keyword buffer: "link=", the target and its NUL fit.
            self.assertLessEqual(len(b"link=" + bytes.fromhex(long["to"])), 1023)
            self.assertGreater(len(bytes.fromhex(long["to"])), 1000)
            self.assertTrue(any(b"\xff" in bytes.fromhex(e["path"]) for e in es))   # (rawnames)

    def test_geli_slot1_at_tier_0(self):
        d = K.dump("freebsd15-geli-ufs")
        self.assertEqual(BSD.geli_slot1_key_files(d), ["--key-file", f"vtbd0p3:1={BSD.TIER0_KEY}"])
        self.assertEqual(BSD.geli_slot1_key_files(K.dump("freebsd15-geli")), [])
        with tempfile.TemporaryDirectory() as t:
            c = G.generate("freebsd15-geli-ufs", None, d, 3, caps={})
            p = T0.plan_jobs([("c", c, d, {"vtbd0": 1})], t)
            with open(p) as f:
                job = json.loads(f.readline())
            self.assertEqual(job["options"][-2:], ["--key-file", f"vtbd0p3:1={BSD.TIER0_KEY}"])

    def test_plumbing_is_haikus(self):
        # (tier1 "ht1-bsd": sources.no_prep() and platform(), bs2-host holt_for(), bins(SOURCE).)
        for g in BSD_GUESTS:
            self.assertTrue(S.no_prep(g), g)
        self.assertEqual({g: S.platform(g) for g in ("ghostbsd26", "alpinebsd", "openbsd8", "dragonfly6")},
                         {"ghostbsd26": "freebsd", "alpinebsd": "netbsd", "openbsd8": "openbsd", "dragonfly6": "dragonfly"})
        for g in ("freebsd", "netbsd", "openbsd", "dragonfly"):
            self.assertTrue(os.path.isfile(os.path.join(BS2_DIR, f"ht1-bsd-bs2-{g}.sh")), g)   # (ht1-bsd.sh's PLAT)
        self.assertFalse(S.no_prep("debian13"))


class Tier1Env(unittest.TestCase):
    def run_once(self, source, env, holt):
        with tempfile.TemporaryDirectory() as root, mock.patch.dict(os.environ, env, clear=False), \
                mock.patch.object(T1.subprocess, "run", return_value=mock.Mock(returncode=0)) as run:
            T1.run_once({"source": source, "edits": []}, "c1", source, 1, "r", 2943, BS2_DIR, os.path.dirname(BS2_DIR), root, holt)
        return run.call_args[0][0], run.call_args[1]["env"]

    def test_the_platforms_bko_holt(self):
        H = load_host()
        self.assertIsNone(H.holt_for("openbsd8"))
        argv, env = self.run_once("openbsd8", {"HT_HOLT_BIN": "/w/holt-set"}, H.holt_for("openbsd8"))
        self.assertTrue(argv[0].endswith("holttest1d/ht1.sh"))   # (which hands it to ht1-bsd.sh)
        self.assertNotIn("HT_HOLT", env)
        self.assertEqual((env["HT_HOLT_BIN"], env["HT_VARIANT"], env["HT_QUICK"]), ("/w/holt-set", "bs2", "1"))
        _, env = self.run_once("debian13", {}, "/bkoscratch/backshot2/bin/bko-holt")
        self.assertEqual(env["HT_HOLT"], "/bkoscratch/backshot2/bin/bko-holt")

    def test_bins(self):
        H = load_host()
        with mock.patch.dict(os.environ, {"HT_HOLT_BIN": "/nonexistent/set", "HT_BKO_BIN": "/nonexistent/bko"}):
            b = H.bins("netbsd11")
        self.assertTrue({"netbsd/bko-holt", "netbsd/rustic-bko"} <= set(b))
        self.assertEqual(b["netbsd/bko-holt"], "missing")

    def test_harness_words(self):
        self.assertEqual(T1.verdict_of("HoltTest1 x (freebsd), phases: source\n== source\nFAIL bs2-host bsd-scripts: boom\nRESULT: FAIL (1)\n")[0],
                         "HARNESS")


def sh_run(script, cwd, stub_bin):
    """SCRIPT run by sh, with STUB_BIN (a chown that does nothing: the test isn't root) first
    on its PATH (the script sets its own)."""
    text = script.replace("PATH=/sbin:/bin:/usr/sbin:/usr/bin; export PATH", f"PATH={stub_bin}:/sbin:/bin:/usr/sbin:/usr/bin; export PATH")
    return subprocess.run(["sh", "-s"], input=text.encode(), cwd=cwd, capture_output=True, timeout=300)


def utf8(b):
    try:
        b.decode("utf-8")
        return True
    except UnicodeDecodeError:
        return False


class Scripts(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp()
        self.stub = os.path.join(self.t, "stub")
        os.makedirs(self.stub)
        with open(os.path.join(self.stub, "chown"), "w") as f:
            f.write("#!/bin/sh\nexit 0\n")
        os.chmod(os.path.join(self.stub, "chown"), 0o755)

    def tearDown(self):
        shutil.rmtree(self.t)

    def test_quoting_keeps_every_byte(self):
        for b in (b"plain/name", b"c/\xff\xfe\xfdnot-utf8", b"c/new\nline", b"a b'c\"d$e`f\\g%h", bytes(range(1, 256)), b"end\n"):
            r = subprocess.run(["sh", "-c", f"x=$(printf %b {BSD._q(b)}; echo x); printf %s \"${{x%x}}\""], capture_output=True)
            self.assertEqual(r.stdout, b, b)

    def test_plant_makes_the_plan(self):
        # A plan less the names this machine's filesystem may refuse (APFS: UTF-8 only) and the
        # 24 MiB file, to stay quick; every other kind of entry is in it.
        fs = "ffs"
        full = C.plan({"recipe": "ffs-1", "seed": 11}, fs, symlink_max=BSD.SYMLINK_MAX)
        keep = [e["i"] for e in full if utf8(bytes.fromhex(e["path"])) and bytes.fromhex(e["path"]) != b"b/large"]
        content = {"recipe": "ffs-1", "seed": 11, "only": keep}
        es = C.plan(content, fs, symlink_max=BSD.SYMLINK_MAX)
        self.assertTrue({"dir", "file", "hardlink", "symlink", "fifo"} <= {e["kind"] for e in es})
        root = os.path.join(self.t, "root")
        os.makedirs(root)
        text, payload, n = BSD.plant_script(content, fs, root, os.path.join(self.t, "p.bin"))
        self.assertEqual(n, len(es))
        with open(os.path.join(self.t, "p.bin"), "wb") as f:
            f.write(payload)
        r = sh_run(text, self.t, self.stub)
        self.assertEqual(r.returncode, 0, r.stdout.decode(errors="replace")[-2000:] + r.stderr.decode(errors="replace")[-2000:])
        self.assertTrue(r.stdout.decode().rstrip().endswith(f"{n} entries under {root}{C.DIR}, 0 not made"))
        self.assertFalse(os.path.exists(os.path.join(self.t, "p.bin")))   # (the payload goes)
        base = (root + C.DIR).encode()
        for e in es:
            p = base + b"/" + bytes.fromhex(e["path"])
            st = os.lstat(p)
            k = e["kind"]
            if k == "dir":
                self.assertTrue(stat.S_ISDIR(st.st_mode), p)
            elif k == "file":
                self.assertTrue(stat.S_ISREG(st.st_mode), p)
                self.assertEqual(st.st_size, e["size"], p)
                want, pos = bytearray(e["size"]), 0
                for off, ln in sorted(e.get("holes") or []) + [[e["size"], 0]]:
                    if off > pos:
                        want[pos:off] = C._data(e["fill"] + pos, off - pos)
                    pos = max(pos, off + ln)
                with open(p, "rb") as f:
                    self.assertEqual(f.read(), bytes(want), p)
            elif k == "hardlink":
                self.assertEqual(st.st_ino, os.lstat(base + b"/" + bytes.fromhex(e["to"])).st_ino, p)
                continue
            elif k == "symlink":
                self.assertEqual(os.readlink(p), bytes.fromhex(e["to"]), p)
                continue
            elif k == "fifo":
                self.assertTrue(stat.S_ISFIFO(st.st_mode), p)
            if "mode" in e:
                self.assertEqual(stat.S_IMODE(st.st_mode) & 0o777, e["mode"] & 0o777, p)
            mt = e.get("mtime_ns", 1_700_000_000 * 10**9 + e["i"]) // 10**9
            self.assertEqual(int(st.st_mtime), mt, p)

    def test_change_is_contents(self):
        content = {"recipe": "ffs-1", "seed": 5}
        a, b = os.path.join(self.t, "a"), os.path.join(self.t, "b")
        for d in (a, b):
            os.makedirs(d + C.DIR)
        for r in (1, 2, 3):
            C.change(a, content, r)
            text, payload = BSD.change_script(content, r, b, os.path.join(self.t, "c.bin"))
            with open(os.path.join(self.t, "c.bin"), "wb") as f:
                f.write(payload)
            res = sh_run(text, self.t, self.stub)
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)
            ra, rb = a + C.DIR + "/rounds", b + C.DIR + "/rounds"
            self.assertEqual(sorted(os.listdir(ra)), sorted(os.listdir(rb)), r)
            for x in os.listdir(ra):
                with open(os.path.join(ra, x), "rb") as fa, open(os.path.join(rb, x), "rb") as fb:
                    self.assertEqual(fa.read(), fb.read(), (r, x))

    def test_scripts_for_a_case(self):
        d = K.dump("openbsd8")
        c = next(c for c in K.cases("openbsd8") if c.get("content") and c.get("snapshots"))
        out = BSD.scripts(c, d, os.path.join(self.t, "o"), "/mnt/src", "/root")
        self.assertIn("BS2_BSD_WRITABLE=1", out)
        self.assertIn("BS2_BSD_FS=ffs", out)
        names = sorted(os.listdir(os.path.join(self.t, "o")))
        want = ["plant.bin", "plant.sh"] + [f"change-{r}.{x}" for r in range(1, c["snapshots"]["count"]) for x in ("bin", "sh")]
        self.assertEqual(names, sorted(want))
        z = K.dump("freebsd15")
        self.assertEqual(BSD.scripts({"seed": 1, "snapshots": {"count": 3, "restore": 0}}, z, os.path.join(self.t, "z"), "/mnt/src", "/root"),
                         ["BS2_BSD_FS=zfs", "BS2_BSD_WRITABLE=0"])
        self.assertFalse(os.path.exists(os.path.join(self.t, "z")))
        with self.assertRaises(ValueError):
            BSD.scripts({"seed": 1, "content": {"recipe": "ufs-1", "seed": 1}}, z, os.path.join(self.t, "z"), "/mnt/src", "/root")


HOOKS = r'''
set -u
R=$1; T=$2; n=2; fails=0; G=freebsd15-mirror; RH=/root; HERE=$3; PHASES=(source backup rebuild verify)
fw=(--uefi --no-secure-boot); HT_BULK=(); imgs=("$R/img-0" "$R/img-1"); dst=("$R/dst-0.qcow2" "$R/dst-1.qcow2"); BACKUP_STATE=""
say() { echo "$*" >> "$R/report.txt"; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; }; harness() { bad "$*"; }
size_of() { cat "$1"; }
gpass="" gkey=k s_guest=()
vm_up() { echo "vm_up $*" >> "$R/calls"; echo nvram > "$R/vars.fd"; }; vm_wait() { :; }; vm_down() { :; }; wait_why() { :; }
phase_source() { echo phase_source >> "$R/calls"; }
phase_backup() { echo phase_backup >> "$R/calls"; }
phase_rebuild() { echo "phase_rebuild $(cat "$R/dumps/src.json")" >> "$R/calls"; }
phase_verify() { echo "phase_verify $(cat "$R/dumps/src.json") ${fw[*]}" >> "$R/calls"; }
qemu-img() { echo "qemu-img $*" >> "$R/calls"; case " $* " in *" -b "*) echo 0 > "${@: -1}" ;; *) echo "${@: -1}" > "${@: -2:1}" ;; esac; }
echo 1000 > "$R/img-0"; echo 1000 > "$R/img-1"
. "$T/bs2-bsd.sh"
bs2_wrap
echo "bulk ${HT_BULK[*]}" >> "$R/calls"
printf '%s\n' "BS2_TARGETS=(1500 1500)" "BS2_SNAPS=2" "BS2_FLAGS=(--removable)" "BS2_JUDGE=(--expect --grow 7 --no-nvram)" > "$R/bs2-info.sh"
. "$R/bs2-info.sh"
grow=0; bs2_grow && echo "grow $grow" >> "$R/calls"
BS2_TARGETS=(1500 2000); grow=0; bs2_grow && echo "grow $grow" >> "$R/calls"
for i in 0 1; do echo $((1000 + grow)) > "${dst[i]}"; done
bs2_targets && echo "dst $(cat "${dst[0]}") $(cat "${dst[1]}")" >> "$R/calls"
BS2_TARGETS=(1000); bs2_grow || echo grow-refused-count >> "$R/calls"
BS2_TARGETS=(900 1000); bs2_grow || echo grow-refused-smaller >> "$R/calls"
map=(--map a=b); repo=(--repo x --snapshot latest:/mnt/src)
bs2_load_args || echo load-args-refused >> "$R/calls"
echo "ID9:/mnt/src" > "$R/bs2-snapshot"
bs2_load_args && echo "load-args ${map[*]} / ${repo[*]}" >> "$R/calls"
grow=(); bs2_judge_args; echo "judge ${grow[*]}" >> "$R/calls"
echo live > "$R/dumps/live.json"; echo drifted > "$R/dumps/drifted.json"
BS2_SNAPS=1; phase_backup; phase_rebuild; phase_verify
echo "src.json $(cat "$R/dumps/src.json")" >> "$R/calls"
'''


class Hooks(unittest.TestCase):
    """bs2-bsd.sh's hooks in bash, ht1-bsd.sh's functions stood in."""

    def test_hooks(self):
        with tempfile.TemporaryDirectory() as t:
            r = os.path.join(t, "R")
            os.makedirs(f"{r}/dumps")
            os.makedirs(f"{r}/logs")
            with open(f"{r}/dumps/src.json", "w") as f:
                f.write("x")
            case = os.path.join(t, "c.case")
            with open(case, "w") as f:
                f.write("{}")
            env = dict(os.environ, BS2_CASE=case, BS2_HOST="/nonexistent/bs2-host", BS2_TIER="2", HT_QUICK="1")
            p = subprocess.run(["bash", "-c", HOOKS, "hooks", r, BS2_DIR, t], env=env, capture_output=True, text=True, timeout=60)
            self.assertEqual(p.returncode, 0, p.stderr)
            calls = open(f"{r}/calls").read().splitlines()
            self.assertIn("bulk bs2 vars.fd dst-*.t2.qcow2", calls)
            self.assertIn("grow 500", calls)                            # (one amount: grow)
            self.assertIn("grow 0", calls)                              # (two amounts: bs2_targets)
            self.assertIn("dst 1500 2000", calls)
            self.assertIn(f"qemu-img create -q -f qcow2 {r}/dst-0.qcow2 1500", calls)
            self.assertIn("grow-refused-count", calls)
            self.assertIn("grow-refused-smaller", calls)
            self.assertIn("load-args-refused", calls)                   # (2 snapshots, no pick)
            self.assertIn("load-args --map a=b --removable / --repo x --snapshot ID9:/mnt/src", calls)
            self.assertIn("judge --expect --grow 7 --no-nvram", calls)
            self.assertIn("phase_backup", calls)
            self.assertIn("phase_rebuild drifted", calls)               # (load reads the drifted layout)
            self.assertIn(f"vm_up {r}/dst-0.t2.qcow2 {r}/logs/restored-serial-t2first.log --uefi --no-secure-boot --uefi-vars {r}/vars.fd "
                          f"--disk-ports 3,4 --disk {r}/dst-1.t2.qcow2", calls)   # (tier 2's first boot, at the rebuild's end)
            self.assertIn(f"phase_verify drifted --uefi --no-secure-boot --uefi-vars {r}/vars.fd --disk-ports 3,4", calls)
            rep = open(f"{r}/report.txt").read()
            self.assertIn("FAIL bs2: the case has 1 targets, the guest 2 disks", rep)
            self.assertIn("FAIL bs2: target 0 smaller than its disk", rep)
            self.assertIn("FAIL bs2: no pick of the snapshot load restores", rep)

    def test_refusals(self):
        with tempfile.TemporaryDirectory() as t:
            base = ('R=/tmp/x; T=$1; n=1; G=freebsd15; PHASES=(source backup rebuild verify); fw=(); HT_BULK=(); '
                    '. "$T/bs2-bsd.sh"; for f in phase_source phase_backup phase_rebuild phase_verify; do eval "$f() { :; }"; done; '
                    'bs2_wrap; echo sourced')
            case = os.path.join(t, "c.case")
            with open(case, "w") as f:
                f.write("{}")
            for env, why in (({"BS2_HOST": "h"}, "needs BS2_CASE"),
                             ({"BS2_CASE": case, "BS2_HOST": "h"}, "HT_QUICK=1"),
                             ({"BS2_CASE": case, "BS2_HOST": "h", "HT_QUICK": "1", "BS2_TIER": "2"}, "tier 2 is for UEFI sources")):
                e = {k: v for k, v in os.environ.items() if not k.startswith(("BS2_", "HT_"))}
                e.update(env)
                p = subprocess.run(["bash", "-c", base, "x", BS2_DIR], env=e, capture_output=True, text=True, timeout=60)
                self.assertEqual(p.returncode, 2, (env, p.stdout, p.stderr))
                self.assertIn(why, p.stderr)
            e = {k: v for k, v in os.environ.items() if not k.startswith(("BS2_", "HT_"))}
            e.update(BS2_CASE=case, BS2_HOST="h", HT_QUICK="1")
            p = subprocess.run(["bash", "-c", base, "x", BS2_DIR], env=e, capture_output=True, text=True, timeout=60)
            self.assertEqual((p.returncode, p.stdout.strip()), (0, "sourced"), p.stderr)


if __name__ == "__main__":
    unittest.main()
