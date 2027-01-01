"""HoltTest1's checks that say nothing when something they go by is missing (script audit issue 17):
ht_always, what runs of a guest always say, held to the report by ht1-lib.sh's ht_summary; and the
records of the source's and the restored guest's that must be whole (the embedded lvmid, the key files,
the btrfs snapshots); an illumos dump held to the source's own boot environments; and the boot states of
a source's other slots.  The drivers' own functions run in bash over small reports and a fake ssh, the
guests' scripts in sh with stub tools: no VM, no root, no host.

    python3 -m unittest discover -s testvm/test2/tests -p test_ht1_quiet.py
"""

import itertools
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path[:0] = [str(TESTS), str(TESTS.parent)]
import shtools  # noqa: E402
from t2lib import rows_holt  # noqa: E402

shtools.gnu_first("date", "stat", "nproc", "comm", "sort", "tail")
HOLT = TESTS.parent.parent / "holttest1d"
CORPUS = TESTS.parent.parent.parent / "holt/tests/corpus"
LIB = HOLT / "ht1-lib.sh"
HT1, BSD, TU, BE = ((HOLT / f).read_text() for f in ("ht1.sh", "ht1-bsd.sh", "ht1-tu.sh", "ht1-illumos-be.sh"))
BASH = shtools.bash(5, 0)
SAY = "".join(re.findall(r"^(?:say|ok|bad|harness)\(\) {.*}\n", HT1, re.M))
HEAD = "HoltTest1 {}, run r1, 2026-12-24T12:00:00Z, phases: {}\n"


def function(text, name):
    m = re.search(rf"^{name}\(\) *{{(?:[^\n]*; }}\n|.*?^}}\n)", text, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


def always(driver):
    """ht_always, with the "# t2-only: kylin", "uc24-fde" and "ro-boot" blocks after it that add their guests' rows (ht1.sh's)."""
    fn = function(driver, "ht_always")
    own = re.match(r"(\n*# t2-only: (kylin|uc24-fde|ro-boot)\n.*?^# t2-only-end\n)+", driver[driver.index(fn) + len(fn):], re.M | re.S)
    return fn + (own.group(0) if own else "")


def rows(driver):
    """ht_always's lines: (phase, count, guests, text)."""
    return [tuple(x.split(" ", 3)) for t in re.findall(r"<<'EOF'\n(.*?)^EOF$", always(driver), re.M | re.S) for x in t.splitlines()]


def names(ere):
    """The guest names ERE stands for: a|b, and a(-x|-y)? of them."""
    out = []
    for w in re.split(r"\|(?![^(]*\))", ere):
        parts = [["", *p[1:-2].split("|")] if p.startswith("(") else [p] for p in re.findall(r"\([^)]*\)\?|[^()]+", w)]
        out += ["".join(x) for x in itertools.product(*parts)]
    return out


class Tmp(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-quiet-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.r = self.t / "r"
        for d in ("logs", ".ht", "tmp"):
            (self.r / d).mkdir(parents=True)

    def bash(self, script, **env):
        p = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env={"PATH": os.environ["PATH"], **env})
        self.assertEqual(p.stderr, "")
        return p


class Always(Tmp):
    """A run's end: ht_summary with the driver's ht_always, over the report its phases left."""

    def end(self, driver, guest, report, phases="source backup rebuild verify", fails=0, head="", **env):
        (self.r / "report.txt").write_text(report)
        p = self.bash(f"""set -uo pipefail
R={self.r} K={self.r} T=/nonexistent G={guest} GV={guest} VARIANT= BS2_RUN= dbg= PHASES=({phases}) hfails=0 HARNESS_WHY= IMG_HARNESS=
{SAY}{head}
. {LIB}
fails={fails} HT_MODE=ram RESERVED=2 HT_RAN=${{#PHASES[@]}}
{always(driver)}
ht_summary
[[ -n $IMG_HARNESS ]] || ((hfails < fails)) || IMG_HARNESS=$HARNESS_WHY
say "RESULT: $([[ $fails == 0 ]] && echo PASS || echo "FAIL ($fails${{IMG_HARNESS:+; harness: $IMG_HARNESS}})")"
[[ $fails == 0 ]]""", **env)
        rep = (self.r / "report.txt").read_text()
        kept = "pass: records only" if p.returncode == 0 else "fail: everything kept (exit 1)"
        new = [x for x in rep[len(report):].splitlines() if x.startswith("FAIL ")]
        return new, rows_holt.classify(rows_holt.parse_report(rep), kept, p.returncode, p.returncode)[1]

    @staticmethod
    def report(guest, driver, phases="source backup rebuild verify", less=(), family=""):
        """A PASS of GUEST with every line ht_always asks of it, but one fewer of each that starts with one of LESS."""
        out = [HEAD.format(f"{guest}{family}", phases)]
        for p in phases.split():
            out.append(f"== {p}\n")
            for q, n, g, t in rows(driver):
                if p == q and re.fullmatch(g, guest):
                    out += [f"PASS {t} {i}\n" for i in range(int(n) - any(t.startswith(x) for x in less))]
        return "".join(out)

    def test_every_guest_with_its_lines_passes(self):
        for driver in (HT1, BSD):
            for guest in sorted({n for _p, _n, g, _t in rows(driver) for n in names(g)}):
                if guest in ("void-zbm", "proxmox9-mirror", "microos", "vanilla3", "gentoo", "oi2610", "freebsd15-geli-ufs", "openkylin"):
                    with self.subTest(guest):
                        self.assertEqual(self.end(driver, guest, self.report(guest, driver)), ([], "pass"))
        self.assertEqual(self.end(HT1, "debian13", self.report("debian13", HT1)), ([], "pass"))

    def test_void_zbm_without_its_second_boot_environment(self):
        for guest in ("void-zbm", "void-zbm-enc"):
            new, cls = self.end(HT1, guest, self.report(guest, HT1, less=["ZFSBootMenu: the restored boot of"]))
            self.assertEqual(cls, "harness")
            self.assertEqual(len(new), 1, new)
            self.assertRegex(new[0], f"^FAIL ZFSBootMenu: the restored boot of: a check left out .*: 1 of the 2 PASS lines a run of {guest} has")

    def test_openkylin_without_its_nvram_or_rollback_boot(self):
        """Its rows are in a block of their own, with the texts oky3's and okc1's reports had."""
        said = {"the restored disk booted through the source's NVRAM entry": ": Boot0003* openkylin\tHD(1,GPT,2a8341c6)/\\EFI\\openkylin\\grubx64.efi",
                "ostree: the restored rollback boot": " (entry bko-ht1-rollback) is the source's (ad3fdfa7.0: kargs, SELinux)"}
        head = HEAD.format("openkylin", "source backup rebuild verify") + "== verify\n"
        for guest in ("openkylin", "openkylin-custom"):
            self.assertEqual({t for _p, _n, g, t in rows(HT1) if re.fullmatch(g, guest)}, set(said))
            self.assertEqual(self.end(HT1, guest, head + "".join(f"PASS {t}{x}\n" for t, x in said.items())), ([], "pass"))
            for less in said:
                new, cls = self.end(HT1, guest, head + "".join(f"PASS {t}{x}\n" for t, x in said.items() if t != less))
                self.assertEqual((len(new), cls), (1, "harness"), new)
                self.assertTrue(new[0].startswith(f"FAIL {less}: a check left out"), new)
            self.assertEqual(self.end(HT1, guest, head)[1], "harness")
            self.assertEqual(self.end(HT1, guest, head, head="VARIANT=bs2"), ([], "pass"))      # (ht_always's own conditions)
            self.assertEqual(self.end(HT1, guest, head, HT_SOURCE_PREP=""), ([], "pass"))
        # (The list's own guests are held to it as before, and no other gets the two rows.)
        self.assertEqual(self.end(HT1, "debian13", head), ([], "pass"))

    def test_a_dump_that_lost_zfsbootmenu(self):
        new, cls = self.end(HT1, "void-zbm", re.sub("PASS ZFSBootMenu.*\n", "", self.report("void-zbm", HT1)))
        self.assertEqual((len(new), cls), (2, "harness"), new)

    def test_openindiana_and_omnios_without_an_inactive_boot_environment(self):
        for guest in ("oi2610", "oi2610-bios", "omnios60", "omnios60-mirror"):
            rep = self.report(guest, BSD, less=["mtree: boot", "the boot"], family=" (illumos)")
            new, cls = self.end(BSD, guest, rep)
            self.assertEqual((len(new), cls), (2, "harness"), new)
            self.assertRegex(new[0], "^FAIL mtree: boot environment: a check left out")
        # (OmniOS r151058's image has the one it booted.)
        self.assertEqual(self.end(BSD, "omnios58", HEAD.format("omnios58 (illumos)", "verify"), "verify"), ([], "pass"))

    def test_a_run_that_failed_or_never_got_to_verify_is_asked_nothing(self):
        rep = HEAD.format("void-zbm", "source backup rebuild verify") + "== verify\nFAIL the dumps differ: 3 fields (logs/judge.txt)\n"
        self.assertEqual(self.end(HT1, "void-zbm", rep, fails=1), ([], "fail"))
        self.assertEqual(self.end(HT1, "void-zbm", HEAD.format("void-zbm", "source backup"), "source backup"), ([], "pass"))

    def test_the_attempt_before_a_rerun_in_place_does_not_count(self):
        old = self.report("oi2610", BSD, family=" (illumos)")
        again = HEAD.format("oi2610 (illumos)", "verify") + "== verify\nPASS the dumps agree (0 differences)\n"
        new, cls = self.end(BSD, "oi2610", old + again, "verify")
        self.assertEqual((len(new), cls), (2, "harness"), new)

    def test_runs_whose_settings_take_checks_away(self):
        rep = HEAD.format("microos", "verify") + "== verify\nPASS the dumps agree (0 differences)\n"
        self.assertEqual(self.end(HT1, "microos", rep, "verify")[1], "harness")
        self.assertEqual(self.end(HT1, "microos", rep, "verify", head="VARIANT=bs2"), ([], "pass"))
        self.assertEqual(self.end(HT1, "microos", rep, "verify", HT_SOURCE_PREP=""), ([], "pass"))
        self.assertEqual(self.end(HT1, "microos", rep, "verify", head="dbg=' HT_KEEP=1 HT_SOURCE_PREP=/x.sh'"), ([], "pass"))
        # (ht1.sh's own prep of the guest, and a --reformat cell, are no such setting.)
        self.assertEqual(self.end(HT1, "microos", rep, "verify", head="dbg=' HT_REFORMAT=/=ext4'", HT_SOURCE_PREP="/x.sh")[1], "harness")
        rep = rep.replace("microos", "oi2610 (illumos)")
        self.assertEqual(self.end(BSD, "oi2610", rep, "verify")[1], "harness")
        self.assertEqual(self.end(BSD, "oi2610", rep, "verify", head="BS2_RUN=1"), ([], "pass"))
        self.assertEqual(self.end(BSD, "oi2610", rep, "verify", HT_BE_MODE="pending"), ([], "pass"))

    def test_the_lists_name_real_guests_and_lines_the_drivers_say(self):
        known = set(json.loads((TESTS.parent / "holt" / "spec.json").read_text())["entries"])
        known |= {x.split("\t")[0] for x in (CORPUS / "index.tsv").read_text().splitlines()}
        known |= {"alpine324-lvm", "freebsd15-geli-bootpool", "kaos", "kdelinux-luks", "nobara44", "openbsd8-crypt",
                  "openkylin-custom", "truenas25-mirror"}   # (HoltTest1 guests with no Test2 cell)
        for driver, text in ((HT1, HT1 + TU), (BSD, BSD + BE)):
            text = text.replace(always(driver), "").replace('\\"', '"')
            # (Each line said, up to its first variable.)
            said = {x for x in re.findall(r"""\bok "([^$\n]*)""", text) if len(x) > 8}
            for p, n, g, t in rows(driver):
                self.assertIn(p, ("source", "backup", "verify"))
                self.assertGreater(int(n), 0)
                self.assertEqual([x for x in names(g) if x not in known], [], t)
                self.assertTrue(any(t.startswith(x) or x.startswith(t) for x in said) or
                                re.search(r'("|\\t)' + re.escape(t), text), t)   # (whose="TEXT", be_py's)


def key_file(d):
    """A crypttab volume opened by a key file, as ht1.sh's KEYFILES has it."""
    return any((c.get("key_file") or "none") not in ("none", "-") and not c["key_file"].startswith("/dev/")
               for c in d["storage"].get("crypttab") or [])


def nvram_entry(d):
    """Booted through an NVRAM entry on a disk, with Secure Boot off (ht1.sh's GVARS takes no other's uefi-vars.fd)."""
    e = d["boot"].get("efi") or {}
    path = next((x.get("device_path") for x in e.get("entries") or [] if x["number"] == e.get("boot_current")), None) or [""]
    return path[0].startswith("HD(") and d["firmware"].get("secure_boot") is not True


def boot(key):
    return lambda d: bool(d["boot"].get(key))


class Corpus(unittest.TestCase):
    """ht_always against the Test2 guests' own dumps (holt/tests/corpus), so that a guest added later isn't forgotten."""

    # A row's text: whether the runs of a guest with this dump always say it.  (Not the other way round: a dump
    # can be older than what the guest has now, as oi2610-bios's, of its one boot environment then.)
    HAS = {
        "crypttab's key files as on the source": key_file,
        "the restored disk booted through the source's NVRAM entry": nvram_entry,
        "proxmox-boot-tool's ESPs": boot("proxmox_boot"),
        "TrueNAS: every BE's config database": boot("truenas"),
        "ostree: the restored rollback boot": boot("ostree"),
        'abroot: the restored "': boot("abroot"),
        "guix: the restored disk boots generation": boot("store"),
        "transactional: slot": boot("transactional"),
        "steamos: the restored --reboot-other boot of slot": boot("steamos"),
        "ZFSBootMenu: the restored boot of": boot("zfsbootmenu"),
        "mtree: boot environment": lambda d: len((d["boot"].get("boot_environments") or "").split()) > 1,
    }
    # No uefi-vars.fd: the entry is one their own system made in that boot's fresh NVRAM.
    FRESH = {"kinoite44": "Fedora's bootupd", "omarchy": "Limine's updater"}
    # A guest with no dump there yet: the rows its kept HoltTest1 runs asked for (None: it has had no run).
    KEY, NVRAM = "crypttab's key files as on the source", "the restored disk booted through the source's NVRAM entry"
    NO_DUMP = {"debian14": (KEY, NVRAM), "sparky": (KEY, NVRAM), "peppermint": (KEY,), "lubuntu2604": (NVRAM,), "tuxedo": (NVRAM,),
               "ultramarine45": (NVRAM,), "kubuntu2604": None, "rocky10-thinlvm": None, "gentoo-btrfs": None, "gentoo-uki": None,
               "gentoo-luks": None, "gentoo-ugrd": None, "gentoo-sdboot": None, "dragonfly6-uefi": None,
               "openkylin": (NVRAM, "ostree: the restored rollback boot")}

    def test_each_guest_is_in_the_rows_its_dump_asks_for(self):
        spec = json.loads((TESTS.parent / "holt/spec.json").read_text())["entries"]
        listed = {t: {n for _p, _n, g, x in rows(HT1) + rows(BSD) if x == t for n in names(g)} for t in self.HAS}
        for guest, e in spec.items():
            if e["kind"] == "offline":   # (ht1-offline.sh has no such checks)
                continue
            src = CORPUS / guest / "src.json"
            if not src.exists():
                with self.subTest(guest=guest):
                    self.assertIn(guest, self.NO_DUMP, "no dump in holt/tests/corpus: say in NO_DUMP which of ht_always's rows its runs ask for")
                    for text in self.NO_DUMP[guest] or ():
                        self.assertIn(guest, listed[text], text)
                continue
            d = json.loads(src.read_text())
            for text, has in self.HAS.items():
                if text.endswith("NVRAM entry") and guest in self.FRESH:
                    continue
                with self.subTest(guest=guest, row=text):
                    self.assertTrue(guest in listed[text] or not has(d), "its dump has this, and ht_always's row lacks the guest")


class Records(Tmp):
    """The checks by a record of the source's and one of the restored guest's."""

    PRE = 'set -uo pipefail\nR={r} fails=0 hfails=0 HARNESS_WHY= gpass= G=fake VARIANT= TMO=\n: >"$R/report.txt"\n'

    def check(self, func, source, restored, name, needs=()):
        f = self.r / "logs" / f"source-{name}.txt"
        f.unlink(missing_ok=True)
        if source is not None:
            f.write_text(source)
        (self.t / "answer").write_text(restored)
        (self.r / "logs/restored-serial.log").write_text("")
        out = self.bash(self.PRE.format(r=self.r) + SAY + f"sshk() {{ cat {self.t}/answer; }}\nLVMID= KEYFILES= SNAPS=\n"
                        + "".join(function(HT1, x) for x in ("record_whole", *needs, func)) + f"{func} key").stdout.splitlines()
        hf = self.bash(f"cat {self.r}/report.txt").stdout.splitlines()
        self.assertEqual(out, hf)
        return out

    A, B = "EMBED /efi/EFI/BOOT/BOOTX64.EFI lvmid/VG/LV", "EMBED /efi/EFI/gentoo/grubx64.efi lvmid/VG/LV"
    LV = "GRUBLV lvmid/VG/LV vg0/root"

    def lvmid(self, source, restored):
        return self.check("lvmid_check", source, restored, "lvmid")

    def test_lvmid_as_the_source(self):
        rec = f"{self.A}\n{self.B}\n{self.LV}\n"
        self.assertRegex("\n".join(self.lvmid(rec, rec)), r"\APASS GRUB's embedded lvmid is /boot/grub's LV: .*in 2 EFI.*\(the source's UUIDs\)\Z")
        self.assertRegex("\n".join(self.lvmid(rec, rec.replace("LV vg0", "OTHER vg0"))), r"\AFAIL GRUB's embedded lvmid: [^\n]*\Z")

    def test_lvmid_nothing_to_check(self):
        self.assertEqual(self.lvmid("GRUBLV -\n", "GRUBLV -\n"), [])
        self.assertEqual(self.lvmid(f"{self.LV}\n", f"{self.LV}\n"), [])

    def test_lvmid_lost(self):
        # (Also where the restored system finds /boot/grub on no LV, or its lvs says nothing.)
        for restored in (f"{self.LV}\n", "GRUBLV -\n"):
            out = self.lvmid(f"{self.A}\n{self.B}\n{self.LV}\n", restored)
            self.assertRegex("\n".join(out), r"\AFAIL GRUB's embedded lvmid: the source has one in /efi/EFI/BOOT/BOOTX64.EFI /efi/EFI/gentoo/grubx64.efi , [^\n]*\Z")

    def test_lvmid_a_record_that_is_not_whole(self):
        whole = f"{self.A}\n{self.LV}\n"
        for source, restored, who in ((whole, "", "restored"), (whole, f"{self.A}\n", "restored"), ("GRUBLV -\n", "ssh: timed out\n", "restored"),
                                      (None, whole, "source"), ("", whole, "source"), ("ssh: timed out\n", "GRUBLV -\n", "source")):
            out = self.lvmid(source, restored)
            self.assertRegex("\n".join(out), rf"\AFAIL GRUB's embedded lvmid: not checked: no whole answer from the {who} system [^\n]*\Z")

    KF = "ok root: key file /k opens it\nok root: the passphrase opens it\n"

    def keyfiles(self, source, restored):
        return self.check("keyfiles_check", source, restored, "keyfiles", ["keyfiles_record"])

    def test_keyfiles(self):
        ini = "ok initramfs: asked nothing\n"
        self.assertEqual(self.keyfiles("end\n", "end\n"), [])
        self.assertRegex(self.keyfiles(self.KF + "end\n" + ini, self.KF + "end\n")[0],
                         "^PASS crypttab's key files as on the source: root: key file /k opens it; root: the passphrase opens it; initramfs: asked nothing$")
        out = self.keyfiles(self.KF + "end\n" + ini, "FAIL root: key file /k\nend\n")
        self.assertRegex(out[0], r"^FAIL crypttab's key files: .*not on the restored system \(FAIL root: key file /k \)$")
        for source, restored, who in ((self.KF + "end\n", "ok root: key file /k opens it\n", "restored"), ("", self.KF + "end\n", "source"),
                                      (None, "end\n", "source")):
            out = self.keyfiles(source, restored)
            self.assertRegex("\n".join(out), rf"\AFAIL crypttab's key files: not checked: no whole answer from the {who} system [^\n]*\Z")

    SN = "SNAP @snapshots/1 ro=true total=1000 excl=10 shared=990 bootx=0\n"

    def snaps(self, source, restored):
        return self.check("snaps_check", source, restored, "snaps")

    def test_snaps(self):
        self.assertEqual(self.snaps("end\n", "end\n"), [])
        self.assertRegex(self.snaps(self.SN + "end\n", self.SN + "end\n")[0], "^PASS btrfs read-only snapshots kept read-only")
        self.assertRegex(self.snaps(self.SN + "end\n", "end\n")[0], "^FAIL btrfs read-only snapshots: FAIL @snapshots/1 missing")
        for source, restored, who in ((self.SN + "end\n", "", "restored"), (self.SN, self.SN + "end\n", "source"), ("", "end\n", "source")):
            out = self.snaps(source, restored)
            self.assertRegex("\n".join(out), rf"\AFAIL btrfs read-only snapshots: not checked: no whole answer from the {who} system [^\n]*\Z")

    def script(self, name, stdin="", tools=(), etc=None):
        """NAME, the text ht1.sh runs in a guest, in sh with these stub TOOLS and crypttab."""
        text = re.search(rf"^{name}='(.*?)'$", HT1, re.M | re.S).group(1)
        d = self.t / "guest"
        (d / "bin").mkdir(parents=True, exist_ok=True)
        for t in (d / "bin").iterdir():
            t.unlink()
        for t, body in tools:
            (d / "bin" / t).write_text(f"#!/bin/sh\n{body}\n")
            (d / "bin" / t).chmod(0o755)
        if etc is not None:
            (d / "crypttab").write_text(etc)
        p = subprocess.run(["sh", "-c", text.replace("/etc/crypttab", f"{d}/crypttab").replace("/run/ht1-pass", f"{d}/pass")],
                           input=stdin, capture_output=True, text=True, env={"PATH": f"{d}/bin:/usr/bin:/bin"})
        self.assertFalse((d / "pass").exists())
        return p.returncode, p.stdout, p.stderr

    def test_the_guests_scripts_end_with_their_last_line(self):
        self.assertEqual(self.script("KEYFILES", "secret"), (0, "end\n", ""))
        key = self.t / "k"
        key.write_text("x")
        out = self.script("KEYFILES", "secret", [("cryptsetup", "exit 0")], f"# c\nroot /dev/vda2 {key} luks\nswap /dev/vda3 none\n")
        self.assertEqual(out, (0, f"ok root: key file {key} opens it\nok root: the passphrase opens it\nend\n", ""))
        self.assertEqual(self.script("SNAPS"), (0, "end\n", ""))
        self.assertEqual(self.script("SNAPS", tools=[("btrfs", "exit 1"), ("findmnt", "exit 1")]), (0, "end\n", ""))

    def test_the_snapshot_manager_gone(self):
        src = self.r / "logs/source-snapmgr.txt"
        run = (self.PRE.format(r=self.r) + SAY + "SNAPMGR=\nsshk() { :; }\n" + function(HT1, "snapmgr_record") + "snapmgr_record restored key")
        self.assertEqual(self.bash(run).stdout, "")
        src.write_text("== status --json\n{}\n")
        self.assertRegex(self.bash(run).stdout, "^note: harness: the snapshot manager's CLI said nothing on the restored system")


class BootEnvironments(Tmp):
    """An illumos source's dump against the source's own list (be_dump_judge, in the source phase)."""

    A, B, ON = "oi-2026:11:16;u1;;;9;static;10\n", "oi-2026:12:02;u2;;;9;static;20\n", "oi-2026:12:14;u3;NR;/;9;static;30\n"

    def judge(self, beadm, dumped, status=0):
        """What the source phase says after its dump: BEADM is the source's list (None: ssh is cut), DUMPED the BEs in the dump."""
        (self.r / "dumps").mkdir(exist_ok=True)
        srcs = [{"path": f"/var/run/bko-be/{n}", "source": f"rpool/ROOT/{n}", "mount": {"fstype": "zfs"}} for n in dumped]
        (self.r / "dumps/src.json").write_text(json.dumps({"storage": {"backup_sources": srcs}}))
        (self.t / "list").write_text(beadm or "")
        (self.r / "report.txt").unlink(missing_ok=True)
        ssh = "return 255" if beadm is None else 'bash -c "$2"'
        said = BSD[BSD.index('        ok "dump on the live source"\n'):]
        p = subprocess.run([BASH, "-c", f"""set -uo pipefail
R={self.r} PLAT=illumos gkey=k fails=0 hfails=0 HARNESS_WHY=
{SAY}{function(BSD, "ask")}. {HOLT}/ht1-illumos-be.sh
sleep() {{ :; }}
beadm() {{ [[ "$*" == "list -H" ]] && cat {self.t}/list; return {status}; }}
export -f beadm
sshk() {{ {ssh}; }}
{said[:said.index("    else")]}"""], capture_output=True, text=True, env={"PATH": os.environ["PATH"]})
        rep = (self.r / "report.txt").read_text().splitlines()
        self.assertEqual(rep.pop(0), "PASS dump on the live source", p.stderr)
        return rep

    def test_every_one_in_the_dump(self):
        self.assertEqual(self.judge(self.A + self.B + self.ON, ["oi-2026:12:02", "oi-2026:11:16"]),
                         ["PASS boot environments: the dump has the source's inactive ones, by beadm's list: oi-2026:11:16 oi-2026:12:02"])

    def test_one_of_two_lost(self):
        self.assertEqual(self.judge(self.A + self.B + self.ON, ["oi-2026:12:02"]),
                         ["FAIL boot environments: the dump lacks oi-2026:11:16, which the source's beadm lists: not backed up (logs/source-beadm.txt)"])
        self.assertRegex(self.judge(self.A + self.B + self.ON, [])[0], "^FAIL .* lacks oi-2026:11:16 oi-2026:12:02, ")

    def test_one_activated_and_not_booted_is_inactive(self):
        rep = self.judge(self.A + self.B.replace(";u2;;", ";u2;R;") + self.ON.replace("NR", "N"), ["oi-2026:11:16"])
        self.assertRegex("\n".join(rep), r"\AFAIL [^\n]* lacks oi-2026:12:02, [^\n]*\Z")

    def test_the_booted_one_alone_says_nothing(self):
        self.assertEqual(self.judge(self.ON, []), [])

    def test_a_list_that_could_not_be_read_is_the_harness_s(self):
        for beadm, status, why in ((None, 0, "no whole answer from the guest in 3 tries"), ("", 0, "beadm list -H gave none"),
                                   ("Unable to list boot environments\n", 1, "beadm list -H gave none"), (self.A, 0, "beadm list -H gave none"),
                                   (self.A + self.ON, 1, "beadm list -H gave none")):
            rep = self.judge(beadm, ["oi-2026:11:16"], status)
            self.assertRegex("\n".join(rep), rf"\AFAIL boot environments: the source's own list: {why}[^\n]*\Z")
            whole = HEAD.format("oi2610 (illumos)", "source") + "\n".join(rep) + f"\nRESULT: FAIL (1; harness: {rep[0][5:]})\n"
            self.assertEqual(rows_holt.classify(rows_holt.parse_report(whole), "fail: everything kept (exit 1)", 1, 1)[1], "harness")


class Slots(Tmp):
    """The boot state of a source's other slot, which the restored disk's is held to: no answer is the harness's."""

    # Each source's function, and what it calls before its other slot's boot state is asked.
    SLOTS = {
        "ostree_source": "", "guix_source": "",
        "abroot_source": "abroot_pick() { ABROOT_OTHER=B PICK_RE=B PICK_KEYS=x; }\nmountsys_check() { :; }",
        "kdelinux_source": "kdelinux_oneshot() { :; }\npython3() { echo 1; }",
        "gnomeos_source": "gnomeos_oneshot() { :; }\ngnomeos_sb_words() { :; }\npython3() { echo 1; }",
        "steamos_source": "steamos_state() { echo x > $R/logs/$1-steamos-$2.txt; }\nsteamos_reboot_other() { :; }\npython3() { echo A B; }",
        "zbm_source": function(HT1, "zbm_menu_boot") + "zbm_judge_boot() { :; }\nzbm_pick_keys() { :; }\n"
                      # (grep -P: GNU's)
                      "grep() { [[ $1 == -qP ]] || command grep \"$@\"; }\nzbm_list() {\n"
                      "    printf 'prompts 0\\nbe\\t0\\tvoid\\tz/void\\t1\\t1\\t7\\t\\nbe\\t1\\tvoid-6.18\\tz/old\\t0\\t0\\t6\\t\\n'\n}",
    }

    def source(self, name, answer):
        """NAME's exit status and report, the other slot's boot state being ANSWER."""
        (self.r / "report.txt").write_text("")
        p = subprocess.run([BASH, "-c", f"""set -uo pipefail
G=g R={self.r} HERE=/h fails=0 hfails=0 HARNESS_WHY= gkey=k ckey= GVARS= GTPM= ZBM_PICK_RE=s GUIX_PICK_RE=s GUIX_PICK_KEYS=s
OSTREE_STATE=STATE OSTREE_OTHER=x OSTREE_UNSET=x GUIX_STATE=STATE GUIX_GENS=GENS ABROOT_STATE=STATE ABROOT_MENU=x
KDELINUX_STATE=STATE GNOMEOS_STATE=STATE GNOMEOS_SB=x ZBM_STATE=STATE NVBOOT=x VFW=() fw=() svfw=() extra_src=() src=(s.qcow2)
{SAY}{function(HT1, "bootstate_known")}
sshk() {{ case $2 in STATE) printf 'deployment a\nroot a\nimage_version 2\n' ;; GENS) echo "2 1 /s" ;; *) echo 2 ;; esac; }}
bootstate() {{ echo '{answer}'; }}
gvars() {{ :; }}; vm_down() {{ :; }}; vm_wait() {{ :; }}; vm_reboot() {{ :; }}
vm_up() {{ echo 'console-keys.py: typed' > "$2"; }}
{self.SLOTS[name]}
{function(HT1, name)}{name}"""], capture_output=True, text=True, env={"PATH": os.environ["PATH"]})
        return p.returncode, [x for x in (self.r / "report.txt").read_text().splitlines() if "boot state" in x], p.stderr

    def test_no_answer_stops_the_source_phase(self):
        for name in self.SLOTS:
            with self.subTest(name):
                rc, rep, err = self.source(name, "")
                self.assertEqual((rc, len(rep)), (1, 1), (rep, err))
                self.assertRegex(rep[0], r"^FAIL the source's boot state: no answer \(logs/source-.+-bootstate\.txt\)$")
                self.assertRegex(self.source(name, "unknown init: x (/x)")[1][0], "^FAIL the source's boot state: unknown init: x")

    def test_an_answer_is_kept(self):
        for name in self.SLOTS:
            with self.subTest(name):
                self.assertEqual(self.source(name, "running")[1], [])
                kept = [f.read_text() for f in (self.r / "logs").glob("source-*-bootstate.txt")]
                self.assertEqual(kept, ["running\n"] * len(kept))
                self.assertTrue(kept)

    def test_every_record_of_a_source_s_is_held_to_it(self):
        found = re.findall(r'^ +bootstate "\$gkey" > ("\$(?:L|R/logs)/source-[^"]*")\n +(.*)$', HT1, re.M)
        self.assertGreater(len(found), 6)
        for f, then in found:
            self.assertTrue(then.startswith(f"bootstate_known {f} || "), (f, then))


class Mtree(Tmp):
    def test_a_verify_without_the_rescuer_does_not_pass(self):
        stubs = "\n".join(f"{n}() {{ :; }}" for n in sorted(set(re.findall(r"^(\w+)\(\) *{", BSD, re.M))))
        (self.r / "dumps").mkdir()
        p = self.bash(f"""set -uo pipefail
{stubs}
{SAY}{function(BSD, "phase_verify")}
ht_qemus() {{ :; }}
backup_failed() {{ return 1; }}
R={self.r} S=$R HERE=$R PLAT=freebsd G=freebsd15 VARIANT= RESC=$R/rescuer.qcow2 DST=$R/dst-0.qcow2 rkey=r gkey=g gpass= n=1 HOLT=x
EXTRA_BOOT_RE=x JSON_RUN= RESCUE_FAILED= BS2_RUN= fails=0 hfails=0 HARNESS_WHY= v_snap=() fw=() s_guest=() dst_more=()
python3() {{ :; }}
phase_verify""")
        fails = [x for x in p.stdout.splitlines() if x.startswith("FAIL")]
        self.assertEqual(fails, ["FAIL mtree: not compared: no rescuer.qcow2 (run the backup phase)"], p.stdout)


if __name__ == "__main__":
    unittest.main()
