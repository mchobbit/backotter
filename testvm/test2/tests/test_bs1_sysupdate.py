"""GNOME OS GN10: BackShot1 on a systemd-sysupdate image (docs/design/
gnome-os.md, F9) on the corpus's dump of gnomeos51-tpm: bs1-sysupdate's
preflight refusals, busy, its record, state and boot check; bs1-manifest's
sysupdate rules (shim, systemd-boot, the UKIs and the extension images held,
the KEPT-rename of a UKI's boot counter); bs1-common's is_sysupdate, its
tree without the raw partitions, the hold, the package list, the raw
staging and the TPM2-token unlock; bs1-luks's own-by-TPM record; bs1-adopt's
image-system guard and avahi skip; the wiring in bs1-backup, bs1-verify,
backshot1 and bs1-qemu.py.  No VM, no root, no GNOME OS: fakes."""

import copy
import importlib.machinery
import importlib.util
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

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes; as root, one slip reaches
    # a real machine's disks or firmware (test_bs1_abroot.py's note).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
REPO = TESTVM.parent
BS1 = TESTVM / "realworld" / "backshot1"
CORPUS = REPO / "holt" / "tests" / "corpus" / "gnomeos51-tpm" / "src.json"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


S = load("bs1_sysupdate_under_test", BS1 / "bs1-sysupdate")
BASH44 = subprocess.run(["bash", "-c", "(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 ))"]).returncode == 0
M = load("bs1_manifest_sysupdate_under_test", BS1 / "bs1-manifest")


def bash_functions(path, *names):
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def corpus():
    return json.loads(CORPUS.read_text())


IDLE = {"workers": [], "fwupd": 1, "oneshot": None}


class TestPreflight(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)

    def pre(self, d, live=IDLE):
        p = self.t / "layout.json"
        p.write_text(json.dumps(d))
        return S.preflight(str(p), dict(live))

    def test_clean(self):
        self.assertEqual(self.pre(corpus()), [])

    def test_not_sysupdate(self):
        d = corpus()
        del d["boot"]["sysupdate"]
        self.assertIn("no boot.sysupdate", self.pre(d)[0])

    def test_dump_refusal(self):
        d = corpus()
        d["boot"]["sysupdate"]["gnomeos"]["refusals"] = ["GNOME OS: systemd-sysupdate is running (pid 7)"]
        self.assertEqual(self.pre(d), ["bko-holt dump refuses: GNOME OS: systemd-sysupdate is running (pid 7)"])

    def test_newer_installed(self):
        d = corpus()
        d["boot"]["sysupdate"]["newest_version"] = "51.2"
        self.assertRegex(self.pre(d)[0], r"51\.2 is installed and newer than the booted 51\.1-66")

    def test_pending_slot(self):
        d = corpus()
        d["boot"]["sysupdate"]["gnomeos"]["pending"] = ["vda3 _empty"]
        self.assertIn("half written", self.pre(d)[0])

    def test_unblessed_newer_uki(self):
        d = corpus()
        d["boot"]["sysupdate"]["gnomeos"]["ukis"][1].update(newer_than_booted=True, blessed=False)
        self.assertIn("not yet blessed", self.pre(d)[0])

    def test_booted_uki_counting(self):
        d = corpus()
        d["boot"]["sysupdate"]["ukis"][0]["tries_left"] = 2
        self.assertIn("still counts its boot tries", self.pre(d)[0])

    def test_oneshot(self):
        self.assertIn("one-shot entry", self.pre(corpus(), {**IDLE, "oneshot": "gnomeos_51.1.efi"})[0])

    def test_busy(self):
        r = self.pre(corpus(), {**IDLE, "workers": ["812"], "fwupd": 5})
        self.assertEqual(len(r), 2)
        self.assertIn("systemd-sysupdate is running (pid 812)", r[0])
        self.assertIn("fwupd is at work (its Status is 5", r[1])
        # fwupd idle (1), unknown (0) or not running (None): nothing.
        for st in (0, 1, None):
            self.assertEqual(S.busy({"workers": [], "fwupd": st}), [])

    def test_main_exit_codes(self):
        p = self.t / "layout.json"
        p.write_text("{not json")
        r = subprocess.run(["python3", str(BS1 / "bs1-sysupdate"), "preflight", str(p)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertIn("couldn't tell", r.stdout)
        r = subprocess.run(["python3", str(BS1 / "bs1-sysupdate"), "nonsense"], capture_output=True, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("bs1-sysupdate preflight LAYOUT", r.stderr)


LIVE = {"os": {"IMAGE_ID": "user", "IMAGE_VERSION": "51.1-66"},
        "cmdline": "rw quiet usrhash=bc000000000040008000000000000008bc000000000040008000000000000007",
        "efivars": {"LoaderEntryDefault": None, "LoaderEntryOneShot": None, "LoaderEntrySelected": "gnomeos_51.1-66.efi"},
        "default": "gnomeos_51.1-66.efi@main",
        "ukis": {"gnomeos_51.1-66.efi": "aa" * 32, "gnomeos_51.1+2-1.efi": "bb" * 32}}


class TestRecord(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.layout = self.t / "layout.json"
        self.layout.write_text(json.dumps(corpus()))

    def lines(self):
        return S.record(str(self.layout), None, copy.deepcopy(LIVE))

    def test_lines(self):
        r = self.lines()
        self.assertEqual(r[:4], ["image user 51.1-66", "booted 51.1-66", "newest 51.1-66",
                                 "usrhash bc000000000040008000000000000008bc000000000040008000000000000007"])
        slots = [x for x in r if x.startswith("slot ")]
        self.assertEqual(len(slots), 2)
        self.assertIn("slot 51.1-66 partuuid=bc000000-0000-4000-8000-000000000008 partlabel=gnomeos_usr_51.1-66 "
                      "roothash=bc000000000040008000000000000008bc000000000040008000000000000007 booted=yes size=4294967296 sha256=", slots[1])
        raws = [x for x in r if x.startswith("raw ")]
        self.assertEqual(len(raws), 4)
        self.assertTrue(all(" size=" in x and " sha256=" in x and " label=gnomeos_usr_" in x for x in raws), raws)
        ukis = [x for x in r if x.startswith("uki ")]
        self.assertEqual(ukis, [
            f"uki gnomeos_51.1+2-1.efi base=gnomeos_51.1.efi version=51.1 tries_left=2 tries_done=1 sha256={'bb' * 32} selected=no",
            f"uki gnomeos_51.1-66.efi base=gnomeos_51.1-66.efi version=51.1-66 tries_left=- tries_done=- sha256={'aa' * 32} selected=yes"])
        self.assertIn("default gnomeos_51.1-66.efi@main", r)
        self.assertIn("efivar LoaderEntryOneShot -", r)
        self.assertIn("efivar LoaderEntrySelected gnomeos_51.1-66.efi", r)
        self.assertEqual(r[-1], "cmdline " + LIVE["cmdline"])

    def test_uncounted(self):
        self.assertEqual(S.uncounted("gnomeos_51.1+3-0.efi"), "gnomeos_51.1.efi")
        self.assertEqual(S.uncounted("gnomeos_51.1+3.efi"), "gnomeos_51.1.efi")
        self.assertEqual(S.uncounted("gnomeos_51.1-66.efi"), "gnomeos_51.1-66.efi")
        self.assertEqual(S.counter("gnomeos_51.1+3-0.efi"), ("3", "0"))
        self.assertEqual(S.counter("gnomeos_51.1.efi"), (None, None))

    def test_efivar_and_workers(self):
        ev = self.t / "efivars"
        ev.mkdir()
        (ev / f"LoaderEntrySelected-{S.LOADER_GUID}").write_bytes(b"\x06\0\0\0" + "gnomeos_51.1.efi\0".encode("utf-16-le"))
        self.assertEqual(S.efivar("LoaderEntrySelected", str(ev)), "gnomeos_51.1.efi")
        self.assertIsNone(S.efivar("LoaderEntryOneShot", str(ev)))
        proc = self.t / "proc"
        for pid, argv in (("12", b"/usr/lib/systemd/systemd-sysupdate\0update\0"), ("13", b"/usr/bin/systemd-sysupdated\0"),
                          ("14", b"bash\0-c\0systemd-sysupdate\0"), ("self", b"x\0")):
            (proc / pid).mkdir(parents=True)
            (proc / pid / "cmdline").write_bytes(argv)
        self.assertEqual(S.workers(str(proc)), ["12"])

    def test_state(self):
        live = {"parts": ["0c46 gnomeos_usr_51.1", "8646 gnomeos_usr_51.1-66"], "ukis": ["gnomeos_51.1-66.efi"],
                "efivars": {"LoaderEntryDefault": None, "LoaderEntryOneShot": "x.efi"}, "workers": []}
        self.assertEqual(S.state(live), ["part 0c46 gnomeos_usr_51.1", "part 8646 gnomeos_usr_51.1-66", "uki gnomeos_51.1-66.efi",
                                         "efivar LoaderEntryDefault -", "efivar LoaderEntryOneShot x.efi", "workers 0"])


class TestBootCheck(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        layout = self.t / "layout.json"
        layout.write_text(json.dumps(corpus()))
        self.base = self.t / "sysupdate.txt"
        self.base.write_text("\n".join(S.record(str(layout), None, copy.deepcopy(LIVE))) + "\n")
        d = corpus()
        self.parts = {str(p["uuid"]).lower(): p["partlabel"] for disk in d["storage"]["disks"] for p in disk["partitions"]}

    def now(self, **kw):
        n = {"version": "51.1-66", "usrhash": "bc000000000040008000000000000008bc000000000040008000000000000007",
             "cmdline": LIVE["cmdline"], "usr_partuuid": "bc000000-0000-4000-8000-000000000008",
             "usr_partlabel": "gnomeos_usr_51.1-66", "selected": "gnomeos_51.1-66.efi", "oneshot": None,
             "ukis": dict(LIVE["ukis"]), "parts": dict(self.parts), "bless": "not needed (no boot counter)"}
        n.update(kw)
        return n

    def test_default(self):
        kind, v, lines, ok = S.boot_check(str(self.base), self.now())
        self.assertEqual((kind, v), ("default", "51.1-66"))
        self.assertTrue(ok, "\n".join(lines))

    def test_other(self):
        ukis = {"gnomeos_51.1-66.efi": "aa" * 32, "gnomeos_51.1.efi": "bb" * 32}
        kind, v, lines, ok = S.boot_check(str(self.base), self.now(
            version="51.1", usrhash="bc000000000040008000000000000005bc000000000040008000000000000003", cmdline="other",
            usr_partuuid="bc000000-0000-4000-8000-000000000005", usr_partlabel="gnomeos_usr_51.1", selected="gnomeos_51.1.efi", ukis=ukis))
        self.assertEqual((kind, v), ("other", "51.1"))
        self.assertTrue(ok, "\n".join(lines))

    def test_unknown(self):
        kind, _, _, ok = S.boot_check(str(self.base), self.now(version="52.0"))
        self.assertEqual(kind, "unknown")
        self.assertFalse(ok)

    def test_each_check(self):
        for kw, word in ((dict(usrhash="ff"), "usrhash"), (dict(usr_partuuid="x"), "/usr is slot"),
                         (dict(selected="gnomeos_51.1.efi"), "systemd-boot started"),
                         (dict(ukis={"gnomeos_51.1-66.efi": "cc" * 32}), "baseline's bytes"),
                         (dict(ukis={"gnomeos_51.1-66+2-1.efi": "aa" * 32}, selected="gnomeos_51.1-66+2-1.efi"), "blessed"),
                         (dict(oneshot="gnomeos_51.1.efi"), "one-shot"), (dict(cmdline="changed"), "command line"),
                         (dict(parts={}), "PARTUUID and label")):
            with self.subTest(word=word):
                _, _, lines, ok = S.boot_check(str(self.base), self.now(**kw))
                self.assertFalse(ok)
                bad = [x for x in lines if x.startswith("  FAIL")]
                self.assertTrue(any(word in x for x in bad), "\n".join(lines))


def row(mode="0o100644", size="5", sha="aa", mtime="1"):
    return [mode, "0", "0", size, mtime, sha, ""]


class TestOlderSlotAllowed(unittest.TestCase):
    """The user's decision of 2026-12-18 (gnome-os.md GN11): GNOME OS's four
    TPM units may fail on an older slot's boot, nothing else, nowhere else."""
    TPM = ["systemd-pcrlogin@0.service", "systemd-pcrlogin@60578.service",
           "systemd-pcrproduct.service", "systemd-tpm2-setup-early.service"]
    OLDER = {"id": "org.gnome.os", "version": "51.1",
             "usrhash": "bc000000000040008000000000000005bc000000000040008000000000000003"}

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        layout = self.t / "layout.json"
        layout.write_text(json.dumps(corpus()))
        self.base = self.t / "sysupdate.txt"
        self.base.write_text("\n".join(S.record(str(layout), None, copy.deepcopy(LIVE))) + "\n")

    def allowed(self, units, **kw):
        return S.older_slot_allowed(str(self.base), units, {**self.OLDER, **kw})

    def test_older_slot(self):
        self.assertEqual(self.allowed(self.TPM + ["x.service", "systemd-pcrlogin.service"]), self.TPM)

    def test_nowhere_else(self):
        default = dict(version="51.1-66", usrhash="bc000000000040008000000000000008bc000000000040008000000000000007")
        for kw in (default, dict(usrhash="ff"), dict(usrhash=None), dict(version="52.0"), dict(version=None),
                   dict(id="kde-linux"), dict(id=None)):
            with self.subTest(**{k: str(v) for k, v in kw.items()}):
                self.assertEqual(self.allowed(self.TPM, **kw), [])

    def test_baseline_not_newest(self):
        lines = [ln for ln in self.base.read_text().splitlines() if not ln.startswith("newest ")]
        self.base.write_text("\n".join(lines + ["newest 51.2"]) + "\n")
        self.assertEqual(self.allowed(self.TPM), [])
        self.base.write_text("")
        self.assertEqual(self.allowed(self.TPM), [])

    def test_main(self):
        # Not the older slot here (this machine's os-release): none, exit 0.
        r = subprocess.run([sys.executable, str(BS1 / "bs1-sysupdate"), "older-slot-allowed", str(self.base), *self.TPM],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    def visit_units(self, allowed, before, baseline=()):
        """bs1-verify's visit_units on a sysupdate image, bs1-sysupdate
        older-slot-allowed answering ALLOWED: what it says, and visit_bad."""
        d = self.t
        (d / "bin").mkdir(exist_ok=True)
        if not shtools.gnu_bin(d / "bin", "paste"):
            self.skipTest("bs1-verify's visit_units needs GNU paste (stdin with no file) (on a Mac, Homebrew's coreutils)")
        (d / "run/baseline").mkdir(parents=True, exist_ok=True)
        (d / "run/baseline/failed-units.txt").write_text("".join(u + "\n" for u in baseline))
        (d / "allowed").write_text("".join(u + "\n" for u in allowed))
        (d / "asked").unlink(missing_ok=True)
        script = f"""
            say() {{ echo "$*"; }}
            is_puppy() {{ false; }}; is_easyos() {{ false; }}; is_dinit() {{ false; }}; is_deepin() {{ false; }}
            is_systemd_booted() {{ true; }}
            is_sysupdate() {{ true; }}
            python3() {{ [[ $1 == t && $2 == older-slot-allowed && $3 == {d}/run/baseline/sysupdate.txt ]] || exit 9; shift 3; echo "$*" >{d}/asked; cat {d}/allowed; }}
            systemctl() {{
                case $1 in
                    is-system-running) echo degraded; false ;;
                    --failed) printf '%s loaded failed failed X\\n' {" ".join(before)} | grep -v '^ ' ;;
                esac
            }}
            {bash_functions(BS1 / "bs1-common", "failed_units")}
            {bash_functions(BS1 / "bs1-verify", "visit_before", "visit_units")}
            RUN={d}/run SYSUPDATE_TOOL=t LOG={d}/log
            visit_before
            visit_units
            echo "bad: $visit_bad" """
        r = subprocess.run(["bash", "-uc", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}"})
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        *said, bad = r.stdout.splitlines()
        return said, bad[len("bad: "):], (d / "asked").read_text().strip() if (d / "asked").exists() else None

    def test_visit_units(self):
        x = "x.service"
        said, bad, asked = self.visit_units(self.TPM, self.TPM + [x])
        self.assertEqual(bad, x)
        self.assertEqual(asked, " ".join(sorted(self.TPM + [x])))
        self.assertIn("allowed on the older slot: " + " ".join(self.TPM) + " (bs1-sysupdate's OLDER_SLOT_ALLOWED)", [ln.strip() for ln in said])
        # The default slot (bs1-sysupdate allows none): each still fails.
        said, bad, _ = self.visit_units([], self.TPM)
        self.assertEqual(bad, " ".join(self.TPM))
        self.assertFalse(any("allowed" in ln for ln in said), said)
        # Nothing new failed: bs1-sysupdate isn't asked.
        _, bad, asked = self.visit_units(self.TPM, [x], baseline=[x])
        self.assertEqual((bad, asked), ("", None))


class TestManifest(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)

    def compare(self, old, new):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        for p, rows in ((a, old), (b, new)):
            p.write_text("".join("\t".join([rel, *r]) + "\n" for rel, r in sorted(rows.items())))
        import contextlib
        import io
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def base(self):
        return {"boot/EFI/org.gnome.os/shimx64.efi": row(sha="shim"), "boot/EFI/BOOT/BOOTX64.EFI": row(sha="boot"),
                "boot/EFI/systemd/systemd-bootx64.efi": row(sha="sdb"), "boot/EFI/Linux/gnomeos_51.1-66.efi": row(sha="u1"),
                "boot/EFI/Linux/gnomeos_51.1+3-0.efi": row(sha="u0"), "boot/loader/keys/auto/db.auth": row(sha="db"),
                "boot/loader/random-seed": row(sha="seed"), "var/lib/extensions/devel.raw": row(sha="ext"),
                "etc/hostname": row(sha="h")}

    def test_unchanged_and_renamed(self):
        old = self.base()
        new = self.base()
        # A boot spent a try, and systemd-bless-boot dropped the counter;
        # the random seed is a boot's.
        new["boot/EFI/Linux/gnomeos_51.1.efi"] = new.pop("boot/EFI/Linux/gnomeos_51.1+3-0.efi")
        new["boot/loader/random-seed"] = row(sha="seed2", mtime="9")
        new["boot/EFI/Linux/gnomeos_51.1-66.efi"] = row(sha="u1", mtime="9")
        rc, out = self.compare(old, new)
        self.assertEqual(rc, 0, out)
        self.assertIn("sysupdate image:", out)
        self.assertIn("gnomeos_51.1+3-0.efi -> boot/EFI/Linux/gnomeos_51.1.efi", out)

    def test_held(self):
        for rel in ("boot/EFI/org.gnome.os/shimx64.efi", "boot/EFI/Linux/gnomeos_51.1+3-0.efi", "boot/EFI/systemd/systemd-bootx64.efi",
                    "boot/loader/keys/auto/db.auth", "var/lib/extensions/devel.raw"):
            with self.subTest(rel=rel):
                new = self.base()
                new[rel] = row(sha="other")
                rc, out = self.compare(self.base(), new)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"changed: {rel.replace('+3-0', '')}", out)
        new = self.base()
        del new["boot/EFI/Linux/gnomeos_51.1-66.efi"]
        rc, out = self.compare(self.base(), new)
        self.assertEqual(rc, 1)
        self.assertIn("missing: boot/EFI/Linux/gnomeos_51.1-66.efi", out)

    def test_not_sysupdate(self):
        # Without GNOME OS's shim, EXPECTED's boot/EFI/* and var/lib/* hold.
        old = self.base()
        del old["boot/EFI/org.gnome.os/shimx64.efi"]
        new = copy.deepcopy(old)
        new["boot/EFI/Linux/gnomeos_51.1-66.efi"] = row(sha="other")
        new["var/lib/extensions/devel.raw"] = row(sha="other")
        rc, out = self.compare(old, new)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("sysupdate image", out)


class TestCommon(unittest.TestCase):
    """bs1-common's sysupdate pieces, with fakes."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"}

    def sh(self, body, *names, pre="", osrel="/etc/os-release"):
        lib = bash_functions(BS1 / "bs1-common", *names).replace("/etc/os-release", str(osrel))
        script = (f'set -uo pipefail\ndie() {{ echo "DIE: $*"; exit 1; }}\nsay() {{ echo "SAY: $*"; }}\n'
                  f'must() {{ "$@" || die "this failed: $*"; }}\n{pre}\n{lib}\n{body}\n')
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=self.env)

    def test_is_sysupdate(self):
        osrel, d = self.t / "os-release", self.t / "sysupdate.d"
        d.mkdir()
        lib = bash_functions(BS1 / "bs1-common", "is_sysupdate").replace("/etc/os-release", str(osrel))

        def run():
            return subprocess.run(["bash", "-c", f"SYSUPDATE_D={d}\n{lib}\nis_sysupdate"]).returncode

        osrel.write_text('ID="org.gnome.os"\nIMAGE_VERSION="51.1-66"\n')
        self.assertEqual(run(), 1)          # no transfers
        (d / "81-gnomeos-usr.transfer").write_text("")
        self.assertEqual(run(), 0)
        osrel.write_text('ID=fedora\n')
        self.assertEqual(run(), 1)          # no IMAGE_VERSION

    def test_internal_mounts_leaves_raw_out(self):
        layout = self.t / "layout.json"
        layout.write_text(json.dumps(corpus()))
        exe(self.bin / "findmnt", "#!/bin/sh\nexit 1\n")
        r = self.sh(f'internal_mounts vda "{layout}"', "internal_mounts",
                    pre=f'REAL_FS="btrfs|vfat"\nRO_MOUNTS={self.t}/ro\nis_ostree() {{ return 1; }}\nis_abroot() {{ return 1; }}\nis_steamos() {{ return 1; }}\nis_sysupdate() {{ return 0; }}\non_disk() {{ return 0; }}')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["/\t/\tbtrfs", "/boot\t/boot\tvfat"])

    def test_hold(self):
        calls = self.t / "systemctl.log"
        exe(self.bin / "systemctl", f'#!/bin/sh\necho "$*" >>"{calls}"\ncase "$1" in is-active) [ "$3" = fwupd.service ] ;; esac\n')
        pre = 'SYSUPDATE_MASK="a.timer fwupd.service"\nis_sysupdate() { return 0; }'
        r = self.sh("sysupdate_hold_updates", "sysupdate_hold_updates", pre=pre)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls.read_text().splitlines(), [
            "is-active -q systemd-sysupdate-update.timer", "is-active -q systemd-sysupdate-reboot.timer",
            "is-active -q systemd-sysupdated.service", "is-active -q fwupd.service", "stop fwupd.service",
            "mask --runtime a.timer fwupd.service"])
        calls.unlink()
        r = self.sh("sysupdate_hold_updates; echo done", "sysupdate_hold_updates", pre=pre.replace("return 0", "return 1"))
        self.assertEqual(r.stdout.strip(), "done")
        self.assertFalse(calls.exists())

    def test_updaters(self):
        t = (BS1 / "bs1-common").read_text()
        m = re.search(r'(?m)^UPDATERS="([^"]*)"', t)
        self.assertIn("systemd-sysupdate-update systemd-sysupdate-reboot", m.group(1))
        # The daemons apart: fwupd runs on Kinoite, whose updaters' loop
        # refuses an active one.
        self.assertNotIn("fwupd", m.group(1))
        self.assertRegex(t, r'(?m)^UPDATER_DAEMONS="systemd-sysupdated fwupd"')
        self.assertRegex(t, r'(?m)^SYSUPDATE_MASK="[^"]*fwupd\.service')
        self.assertIn("if is_ostree || is_abroot || is_steamos || is_sysupdate || is_puppy || is_easyos || is_overlayroot; then", t)

    def test_package_list(self):
        su = self.bin / "systemd-sysupdate"
        exe(su, '#!/bin/sh\necho "Automatically discovered block device" >&2\ncase "$2" in list) echo "51.1-66 current";; features) echo "devel off";; esac\n')
        exe(self.bin / "systemd-sysext", "#!/bin/sh\necho 'No OS extensions found.'\n")
        exe(self.bin / "systemd-confext", "#!/bin/sh\necho 'gnomeos-base-config directory'\n")
        osrel = self.t / "os-release"      # its own: the Mac running the self-test has none
        osrel.write_text('ID="org.gnome.os"\nIMAGE_ID="gnomeos"\nIMAGE_VERSION="51.1-66"\n')
        r = self.sh("package_list", "sysupdate_packages", "package_list", pre=f"SYSUPDATE_BIN={su}\nis_sysupdate() {{ return 0; }}",
                    osrel=osrel)
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        self.assertIn("image gnomeos 51.1-66", lines)
        self.assertIn("sysupdate 51.1-66 current", lines)
        self.assertIn("feature devel off", lines)
        self.assertIn("sysext No OS extensions found.", lines)
        self.assertIn("confext gnomeos-base-config directory", lines)
        self.assertNotIn("Automatically", r.stdout)

    def test_rawpart_stage(self):
        layout = self.t / "layout.json"
        layout.write_text(json.dumps(corpus()))
        want = sorted(f"{str(p['uuid']).lower()} {p['raw_partition']['size_bytes']} {p['raw_partition']['sha256']}"
                      for disk in corpus()["storage"]["disks"] for p in disk["partitions"]
                      if isinstance(p.get("raw_partition"), dict) and p["raw_partition"].get("empty") is not True)
        hb = self.t / "hb"
        hb.mkdir()
        good = self.t / "good"
        good.write_text("\n".join(want) + "\n")
        exe(hb / "bko-holt", f'#!/bin/sh\nmkdir -p "$3"; cat "{good}"\n')
        tree = self.t / "tree"
        (tree / ".bko-holt/rawpart").mkdir(parents=True)
        mounts = self.t / "mount.log"
        exe(self.bin / "mount", f'#!/bin/sh\necho "$*" >>"{mounts}"\n')
        exe(self.bin / "du", "#!/bin/sh\necho '8.6G\tx'\n")
        names = ("rawpart_bytes", "rawpart_stage")
        py = self.t / "rawparts.py"
        py.write_text(M_RAWPARTS_PY())
        pre = (f"BIN={hb}\nTREE={tree}\nRAWPART=.bko-holt/rawpart\nRAWPART_STAGE='' RAWPART_MADE=''\n"
               f'RAWPARTS_PY=$(cat "{py}")\n')
        # The live root's mount point: here, made under a fake / by mkdir's
        # own paths; the test runs it with / swapped for TREE's parent.
        body = 'rawpart_bytes "$1"; if why=$(rawpart_stage "$1" "$2"); then echo "OK: $why"; else echo "NO: $why"; fi'
        lib = bash_functions(BS1 / "bs1-common", *names).replace('"/$RAWPART"', f'"{tree}/$RAWPART"').replace("/.bko-holt ", f"{tree}/.bko-holt ")
        script = f"set -uo pipefail\n{pre}\n{lib}\n{body}\n"
        r = subprocess.run(["bash", "-c", script, "x", str(layout), str(self.t / "stage")], capture_output=True, text=True, env=self.env)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], str(sum(int(w.split()[1]) for w in want)))
        self.assertIn("OK: 4 raw partitions staged", r.stdout)
        self.assertEqual(mounts.read_text().splitlines(), [
            f"--bind {self.t}/stage {tree}/.bko-holt/rawpart", f"--make-private {tree}/.bko-holt/rawpart",
            f"-o remount,bind,ro {tree}/.bko-holt/rawpart"])
        # A count or a digest that isn't the dump's: refused.
        good.write_text("\n".join(want[:3]) + "\n")
        r = subprocess.run(["bash", "-c", script, "x", str(layout), str(self.t / "stage")], capture_output=True, text=True, env=self.env)
        self.assertIn("staged 3 images, not the dump's 4 raw partitions", r.stdout)
        self.assertNotIn("OK:", r.stdout)

    def unlock(self, journal):
        rec = self.t / "luks-unlock"
        rec.write_text("family=own\ngenerator=none\nvolumes=''\nown='root:f3ba:tpm2'\nreason='x'\n")
        exe(self.bin / "journalctl", f"#!/bin/sh\necho 'Set cipher aes'\n{journal}\n")
        exe(self.bin / "systemd-escape", '#!/bin/sh\necho "$1"\n')
        pre = (f"LUKS_REC={rec}\nluks_names() {{ echo root; }}\ngrub_luks_boot() {{ :; }}\n"
               "zfs_passphrase_roots() { :; }\nlayout_zfs_passphrase() { :; }")
        return self.sh("unlock_mode vda", "luks_rec", "unlock_how", "unlock_mode", pre=pre)

    def test_unlock_by_tpm(self):
        r = self.unlock("echo 'Automatically discovered security TPM2 token unlocks volume.'")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["own: every volume opens with no one typing (by its TPM2 token at this boot: root)", "  root own"])
        r = self.unlock("echo 'Please enter recovery key for disk root:'")
        self.assertEqual(r.stdout.splitlines()[1], "  root typed")
        self.assertRegex(r.stdout.splitlines()[0], r"^attended: root wasn't opened by its TPM2 token")

    def unlock_no_record(self, journal, names="root", sysupdate=True):
        # x13, 2026-12-18: GNOME OS's root opened by its TPM2 token with no
        # /etc/backshot1/luks-unlock; unlock_mode said "attended ... root typed".
        exe(self.bin / "journalctl", f"#!/bin/sh\necho 'Set cipher aes'\n{journal}\n")
        exe(self.bin / "systemd-escape", '#!/bin/sh\necho "$1"\n')
        pre = (f"LUKS_REC={self.t}/no-such-record\nluks_names() {{ printf '%s\\n' {names}; }}\ngrub_luks_boot() {{ :; }}\n"
               "zfs_passphrase_roots() { :; }\nlayout_zfs_passphrase() { :; }\n"
               f"is_sysupdate() {{ return {0 if sysupdate else 1}; }}")
        return self.sh("unlock_mode vda", "luks_rec", "unlock_how", "unlock_mode", pre=pre)

    def test_unlock_by_tpm_with_no_record(self):
        r = self.unlock_no_record("echo 'Automatically discovered security TPM2 token unlocks volume.'")
        self.assertEqual(r.returncode, 0, r.stderr)
        out = r.stdout.splitlines()
        self.assertEqual(out[1:], ["  root own"])
        self.assertTrue(out[0].startswith("own: every volume opens with no one typing (by its TPM2 token at this boot: root; no "), out[0])
        # The verify block reads the volumes back from that line.
        self.assertEqual(re.sub(r".*\(by its TPM2 token at this boot:([^;)]*).*", r"\1", out[0]).split(), ["root"])
        # Typed (no token line): attended, as before.
        r = self.unlock_no_record("echo 'Please enter recovery key for disk root:'")
        self.assertEqual(r.stdout.splitlines(), ["attended: not set up to unlock from the drive (no %s/no-such-record: bs1-adopt)" % self.t, "  root typed"])
        # Two volumes, only root's token line: attended, root still own.
        r = self.unlock_no_record('case "$*" in *systemd-cryptsetup@root.service*) '
                                  "echo 'Automatically discovered security TPM2 token unlocks volume.' ;; esac",
                                  names="root home")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["attended: not set up to unlock from the drive (no %s/no-such-record: bs1-adopt)" % self.t,
                                                 "  root own", "  home typed"])

    def test_no_record_off_a_sysupdate_image_is_typed(self):
        # A root enrolled with systemd-cryptenroll --tpm2-device on another
        # distro, never adopted: dump keeps no header there, so load makes a
        # new one with no token and the restored first boot asks.  Typed, as
        # before 2026-12-23 (cycle refuses it), whatever this boot's journal
        # says; and the journal isn't asked.
        tpm = "echo 'Automatically discovered security TPM2 token unlocks volume.'"
        for names, want in (("root", ["  root typed"]), ("root home", ["  root typed", "  home typed"])):
            with self.subTest(names=names):
                r = self.unlock_no_record(f'echo "$*" >>"{self.t}/journalctl.log"\n{tpm}', names=names, sysupdate=False)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(r.stderr, "")
                self.assertEqual(r.stdout.splitlines(),
                                 ["attended: not set up to unlock from the drive (no %s/no-such-record: bs1-adopt)" % self.t, *want])
                self.assertFalse((self.t / "journalctl.log").exists())
        # The same journal on a sysupdate image: own (above).
        r = self.unlock_no_record(tpm)
        self.assertTrue(r.stdout.startswith("own: "), r.stdout)


class TestLuks(unittest.TestCase):
    """bs1-luks's lk_sysupdate: own by the LUKS2 header's systemd-tpm2 token."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def run_luks(self, tokens):
        header = {"keyslots": {"0": {}}, "tokens": {str(i): {"type": t} for i, t in enumerate(tokens)}}
        exe(self.bin / "cryptsetup", f"#!/bin/sh\nprintf '%s' '{json.dumps(header)}'\n")
        lib = bash_functions(BS1 / "bs1-luks", "lk_tpm2_token", "lk_sysupdate", "lk_record")
        script = (f"set -uo pipefail\nLUKS_DIR={self.t}/luks\nLUKS_REC={self.t}/luks/luks-unlock\nBACKUP_LABEL=BKOBACKUPA\nLUKS_WAIT=60\n"
                  "lk_say() { echo \"luks: $*\"; }\nlk_q() { local s=${1//\\'/\\'\\\\\\'\\'}; printf \"'%s'\" \"$s\"; }\n"
                  "lk_generator() { echo none; }\nlk_put() { printf '%s\\n' \"$3\" >\"$1\"; }\n"
                  f"{lib}\nlk_sysupdate '/dev/vda6 f3ba root' btrfs\n")
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        rec = (self.t / "luks/luks-unlock").read_text() if (self.t / "luks/luks-unlock").exists() else ""
        return r, rec

    def test_own_by_tpm(self):
        r, rec = self.run_luks(["systemd-recovery", "systemd-tpm2"])
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("family=own", rec)
        self.assertIn("own='root:f3ba:tpm2'", rec)
        self.assertIn("volumes=''", rec)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer (an empty array under set -u): the Mac has 3.2")
    def test_no_token_is_attended(self):
        r, rec = self.run_luks(["systemd-recovery"])
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("family=A", rec)
        self.assertIn("root has no systemd-tpm2 token", rec)

    def test_dispatch(self):
        t = (BS1 / "bs1-luks").read_text()
        self.assertIn("if declare -F is_sysupdate >/dev/null && is_sysupdate; then\n        lk_sysupdate", t)


class TestAdopt(unittest.TestCase):
    def test_image_system_and_mdns(self):
        lib = bash_functions(BS1 / "bs1-adopt", "image_system")
        for distro, su, want in (("org.gnome.os", "yes", "GNOME OS"), ("kde-linux", "yes", "KDE Linux"),
                                 ("acme", "yes", "sysupdate image (acme)"), ("debian", "no", "")):
            r = subprocess.run(["bash", "-c", f"distro={distro}\nsysupdate={su}\n{lib}\nimage_system"], capture_output=True, text=True)
            self.assertEqual(r.stdout.strip(), want)
            self.assertEqual(r.returncode, 0 if want else 1)
        t = (BS1 / "bs1-adopt").read_text()
        body = t[t.index("\nstart_mdns() {"):t.index("\n}\n", t.index("\nstart_mdns() {"))]
        # Skipped before pkg_install when an image system lacks avahi.
        self.assertLess(body.index("img=$(image_system)"), body.index("pkg_install avahi-daemon"))
        self.assertIn("mDNS skipped", body)
        self.assertIn('if (. "$here/bs1-common" && is_sysupdate); then sysupdate=yes; fi', t)


class TestWiring(unittest.TestCase):
    def test_backup(self):
        t = (BS1 / "bs1-backup").read_text()
        self.assertIn("sysupdate_hold_updates", t)
        self.assertLess(t.index("why=$(sysupdate_busy)"), t.index("    sysupdate_hold_updates"))
        self.assertLess(t.index("sysupdate-before.txt"), t.index('step "the layout"'))
        # Never below the drive's root, which others may write (deepin's run c1).
        self.assertIn('$(dump_flags "$hdr") >"$RUN/layout.json"', t)
        self.assertLess(t.index('keep_headers "$hdr" "$RUN"'), t.index('why=$(sysupdate_preflight "$RUN/layout.json")'))
        self.assertIn('[[ -z $hdr ]] || rm -rf "$hdr"; ', t)
        self.assertIn("baseline/sysupdate.txt", t.replace('"$B/sysupdate.txt"', "baseline/sysupdate.txt"))
        # Staged after the manifest, before the backup; unstaged after it and on exit.
        self.assertLess(t.index('bs1-manifest" "$TREE" "$B/manifest.tsv"'), t.index('rawpart_stage "$RUN/layout.json"'))
        self.assertLess(t.index('rawpart_stage "$RUN/layout.json"'), t.index('backup --set-atime yes'))
        self.assertLess(t.index('backup --set-atime yes'), t.index("    rawpart_unstage\n"))
        self.assertIn("rawpart_unstage; drop_tree || exit 1' EXIT", t)
        # Twice in the room check: staged, then in the repository on the drive (room_need).
        self.assertIn('room=$(room_need "$disk" "$RUN/layout.json")', t)
        self.assertIn("echo \"$((used + 2 * raw + rv)) ", (BS1 / "bs1-common").read_text())
        self.assertIn('startswith("/.bko-holt/rawpart/")', t)

    def test_unhinted_check(self):
        lib = bash_functions(BS1 / "bs1-backup", "unhinted_check")
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "layout.json"
            p.write_text(json.dumps(corpus()))
            script = f"is_abroot() {{ return 1; }}\nis_steamos() {{ return 1; }}\nis_puppy() {{ return 1; }}\nis_easyos() {{ return 1; }}\nis_ostree() {{ return 1; }}\nOSTYPE=linux\n{lib}\nunhinted_check {p}"
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            d2 = corpus()
            d2["storage"]["backup_sources"].append({"path": "/other", "from": None, "fstype": "btrfs"})
            p.write_text(json.dumps(d2))
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
            self.assertEqual(r.returncode, 1)
            self.assertIn("/other", r.stdout)
            self.assertNotIn("rawpart", r.stdout)

    def test_restore_diff(self):
        # load leaves /.bko-holt out: the diff's removals of the layout's
        # images and their two directories aren't differences; others are.
        t = (BS1 / "bs1-restore").read_text()
        i = t.index("if grep -qE '^-    \"\\.bko-holt[/\"]'")
        block = t[i:t.index("\nfi\n", i) + 4]
        self.assertLess(t.index('changes=$(awk'), i)
        with tempfile.TemporaryDirectory() as d:
            p = Path(d)
            (p / "diff.txt").write_text('-    ".bko-holt/"\n-    ".bko-holt/rawpart/"\n-    ".bko-holt/rawpart/aa.img"\n'
                                        '-    ".bko-holt/rawpart/zz.img"\nM    "etc/issue.net"\n')
            py = p / "raw.py"
            py.write_text("print('aa 1 x')")
            script = f'RAWPARTS_PY=$(cat "{py}")\nATTEMPT={d}\nRUN={d}\nchanges=7\nsay() {{ echo "SAY: $*"; }}\n{block}echo "changes=$changes"\n'
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("changes=4", r.stdout)

    def test_verify(self):
        t = (BS1 / "bs1-verify").read_text()
        self.assertIn("is_ostree || is_abroot || is_steamos || is_sysupdate ||", t)
        self.assertIn('python3 "$SYSUPDATE_TOOL" boot-check "$RUN/baseline/sysupdate.txt"', t)
        self.assertIn('python3 "$SYSUPDATE_TOOL" boot-check "$B/sysupdate.txt"', t)
        self.assertIn("sysupdate_raw_same_as_backup", t)
        self.assertIn("was opened by its TPM2 token at this boot", t)
        # With no record, the baseline's own line names the token's volumes.
        self.assertIn("s/.*(by its TPM2 token at this boot:\\([^;)]*\\).*/\\1/p", t)

    def test_dispatcher_and_qemu(self):
        t = (BS1 / "backshot1").read_text()
        self.assertEqual(len(re.findall(r"bs1-\{[^}]*\bsteamos,sysupdate\b", t)), 2)
        q = (BS1 / "bs1-qemu.py").read_text()
        self.assertIn('"steamos", "sysupdate", "adopt"', q)
        self.assertIn("vm, up = sysupdate_boots(root, vm, run, restores, typed_boot if typed_restore else None)", q)
        self.assertIn('"recovery-key")', q)
        Q = load("bs1_qemu_sysupdate_under_test", BS1 / "bs1-qemu.py")
        with tempfile.TemporaryDirectory() as d:
            g = Path(d)
            (g / "vm-run-options").write_text("--uefi --memory 8192 --cpus 4 --guest-vars uefi-vars.fd --guest-tpm tpm\n")
            (g / "uefi-vars.fd").write_bytes(b"v")
            self.assertTrue(Q.secure_boot(d))
            self.assertEqual(Q.own_nvram(d), str(g / "uefi-vars.fd"))
            self.assertEqual(Q.option(Q.vm_run_options(d), "--guest-tpm"), "tpm")
            (g / "vm-run-options").write_text("--uefi --no-secure-boot --memory 8192\n")
            self.assertFalse(Q.secure_boot(d))
            self.assertEqual(Q.own_nvram(d), str(g / "uefi-vars.fd"))
            (g / "vm-run-options").write_text("--uefi --memory 8192\n")
            self.assertFalse(Q.secure_boot(d))
            self.assertTrue(Q.own_nvram(d).endswith("OVMF_VARS_4M.fd"))


def M_RAWPARTS_PY():
    t = (BS1 / "bs1-common").read_text()
    return re.search(r"^RAWPARTS_PY='(.*?)'$", t, re.M | re.S).group(1)


if __name__ == "__main__":
    unittest.main()
