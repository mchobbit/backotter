"""BackShot1 on deepin 25's immutable system (docs/design/deepin.md, "The
plan: full support", 7 to 10): bs1-common's is_deepin (and is_ostree false
there), the wait for deepin's cleanup job and the hold; bs1-deepin's
preflight refusals, busy, record, state, fsck, comparison and boot check;
bs1-manifest's deepin rules (the default deployment's layers matched as /etc,
/usr and /opt, everything else held, link counts, lastore's token never
read); bs1-backup's dump flags; bs1-luks's automatic unlock, off unless
BS1_DEEPIN_UNLOCK=no; and the wiring.  No VM, no root, no deepin: fakes
after the files of runs r6 and x13."""

import contextlib
import copy
import errno
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# The fakes stand in for Linux tools with GNU's stat -c (BSD's has -f instead).  On a
# Mac, Homebrew's gstat first.
shtools.gnu_first("stat")

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH44 = subprocess.run(["bash", "-c", "(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 ))"]).returncode == 0


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(m)
    return m


D = load("bs1_deepin_under_test", BS1 / "bs1-deepin")
M = load("bs1_manifest_deepin_under_test", BS1 / "bs1-manifest")

NEW, OLD = "1a" * 32 + ".0", "2b" * 32 + ".0"           # the default, the rollback
BASE, OLDBASE = "3c" * 32 + ".1", "4d" * 32 + ".0"
LAYER, NEWLAYER = "53ea1757dfff98a8", "b44a1dd7887908a1"   # the rollback's layer and the default's: 16 digits, as run r7's
REL = "6.18.56-amd64-desktop-rolling"
ROOTU, DATAU, LUKSU = "dbfc991c-3954-4117-aa4d-77b2e49cbfc7", "0d0d0d0d-0000-4000-8000-000000000002", "0d0d0d0d-0000-4000-8000-000000000003"
OPTS = f"root=UUID={ROOTU} ostree=auto video=efifb:nobgrt splash quiet loglevel=0 locales=en_US.UTF-8 DEEPIN_GFXMODE=$DEEPIN_GFXMODE efi-pstore.pstore_disable=N luks.crypttab=n"
GRUB = f"""set timeout=1
menuentry 'Deepin 25 Community' --class gnu-linux --class gnu --class os  {{
\tlinux /boot/vmlinuz-{REL} {OPTS}
\tinitrd /boot/initrd.img-{REL}
}}
menuentry 'Rollback to Deepin 25 Community (2026/12/13 22:14:40)' --class gnu-linux  {{
\tlinux /boot/immutable/{OLD}/vmlinuz-{REL} {OPTS}
\tinitrd /boot/immutable/{OLD}/initrd.img-{REL}
}}
submenu 'Advanced options for Deepin 25 Community' {{
menuentry 'Deepin 25 Community, with Linux {REL}' --class gnu-linux  {{
\tlinux /boot/vmlinuz-{REL} {OPTS}
\tinitrd /boot/initrd.img-{REL}
}}
}}
menuentry 'System Setup' $menuentry_id_option 'uefi-firmware' {{
\tfwsetup
}}
"""
TOKEN = "Acquire::SmartMirrors::Token not-a-real-token-but-secret"
META = {"keyslots": {"0": {"type": "luks2", "key_size": 64, "af": {"type": "luks1"},
                           "area": {"type": "raw", "encryption": "aes-xts-plain64"},
                           "kdf": {"type": "argon2id", "time": 4, "memory": 1048576, "cpus": 4, "salt": "U0FMVA=="}}},
        "tokens": {"0": {"type": "usec-full-crypt", "keyslots": ["0"]}},
        "segments": {"0": {"type": "crypt", "offset": "16777216", "encryption": "aes-xts-plain64", "sector_size": 512}},
        "digests": {"0": {"type": "pbkdf2", "digest": "RElHRVNU"}}, "config": {}}
DUMP = f"LUKS header information\nVersion:       \t2\nUUID:          \t{LUKSU}\nLabel:         \t(no label)\n"


def put(root, path, data=""):
    p = Path(root) / path.lstrip("/")
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(data)
    return p


def mkdir(root, path):
    (Path(root) / path.lstrip("/")).mkdir(parents=True, exist_ok=True)


def functions(path, *names):
    """PATH's shell functions NAMES."""
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{ [^\n]*}}\n", text, re.M) or re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def assignments(path, prefix):
    return "\n".join(re.findall(rf"^{prefix}[A-Z_]*=.*$", Path(path).read_text(), re.M))


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def overlay(mount, ext, base):
    return [f"/root/persistent/ostree/data/{ext}/checkout{mount}", f"/root/ostree/deploy/deepin/deploy/{base}{mount}"]


C3_DDE = """# Written by org.deepin.dde.Grub2
DEEPIN_GFXMODE_ADJUSTED=
DEEPIN_GFXMODE_DETECT=1
GRUB_BACKGROUND=/boot/grub/themes/deepin-fallback/background.jpg
GRUB_DEFAULT=0
GRUB_GFXMODE=2560x1080,1920x1440,1920x1200,1920x1080,1024x768,auto
GRUB_THEME=/boot/grub/themes/deepin-fallback/theme.txt
GRUB_TIMEOUT=1
"""


# deepin-power-control's files, cut down, and what its 2.0.8 itself made of
# them (run with a made-up /sys): a desktop, then a laptop with EPP, an
# 1002:699f card, on battery and with --dev-idle.
POWER = {
    "configs/00-deepin-power-control-base.conf": """# base
TLP_ENABLE=1
# two disks
DISK_DEVICES="nvme0n1 sda"
CPU_SCALING_GOVERNOR_ON_AC=ondemand
PCIE_ASPM_ON_BAT=default
RADEON_DPM_PERF_LEVEL_ON_AC=auto
WOL_DISABLE=N
""",
    "configs/10-deepin-power-control-mode.conf": """# modes

[performance]
CPU_SCALING_GOVERNOR_ON_AC=performance

[balance]
DISK_IDLE_SECS_ON_AC=2

[saving]
CPU_SCALING_GOVERNOR_ON_AC=powersave
DISK_APM_LEVEL_ON_AC="128 128"

[lowbat]
CPU_SCALING_GOVERNOR_ON_AC=powersave
DISK_IDLE_SECS_ON_AC=6
""",
    "configs/sample.yaml": "#wifi_threshold: 100     # KB/s",
    "rules/11-dev-idle.yaml": """# on battery
- match:
    feature: dev-idle-on
  config:
    USB_AUTOSUSPEND: "1"
    # links
    PCIE_ASPM_ON_BAT: powersave
""",
    "rules/15-amd-gpu-dpm.yaml": """- match:
    feature:
      pci: ["1002:6611", "1002:699f"]
  config:
    RADEON_DPM_PERF_LEVEL_ON_AC: high
""",
    "rules/15-epp.yaml": """- match:
    mode: balance
    feature: epp
  config:
    CPU_SCALING_GOVERNOR_ON_AC: powersave
""",
    "rules/15-wol-portable.yaml": """- match:
    feature: portable
  config:
    WOL_DISABLE: Y
""",
    "rules/15-zhaoxin-xhci.yaml": """- match:
    feature: zhaoxin
  config:
    RUNTIME_PM_BLACKLIST: '"00:12.0"'
""",
    "rules/sample.yaml": "# nothing but comments\n# - match:\n",
}
POWER_MADE = {
    "balance": ("0608d2078d72a9edebf8bdbe21d2526f91b5782e8707a5ab2f1d1363e41a89bd",
                "aec3d0ff8bf02349a945dea52532561d59759049e02e6426a72835189f80f574"),
    "saving": ("c646c30b1c953fecf3ee13fee46d5edba465fa48e5d227c511099501f88bfba4",
               "ff8374a470b2afab589853483bf5d2f44464e79b84fd2b4bf9f7d878d8745f39"),
    "performance": ("d9efcb7c9f8e72c517d67555f8cef5bb77e8d5e6755937f97a675de9792e76bc",
                    "23ad100eb2ce72eb991d4818feaf5d1fafca9ca563e858afede01359fc559990"),
    "lowbat": ("477aa0e9c04cbc42271eb3e4572b818f1f623bd7d4a3c0ddd661c0384cbafd0e",
               "7a680772352c435b61feef28dcdcbb3f681c09b686233f5b4ed8b9b248110463"),
}


class Tmp(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)


class System(Tmp):
    """A fake deepin under self.r, as D.ROOT."""

    def setUp(self):
        super().setUp()
        self.r = self.t / "r"
        r = self.r
        put(r, D.DATA + "/status.list", f"{NEW}\n{OLD}\nexpired:{'6f' * 32}.0\n")
        # As run r7's: the rollback was never booted, so it has no directory
        # for its layer yet, and of its own only a var-upper.
        for ext, base, conf in ((NEW, BASE, f"upper={NEWLAYER}\nlower=default\n"),
                                (OLD, OLDBASE, f"upper={LAYER}\nlower=default\nopt_upper={NEWLAYER}\nopt_lower=default:{NEW}\n")):
            put(r, f"{D.DATA}/{ext}/config", conf)
            put(r, f"{D.DATA}/{ext}/{D.PARENT}", base + "\n")
            mkdir(r, f"{D.BASES}/{base}")
        mkdir(r, f"{D.OVERLAY}/{NEW}/etc-upper")
        mkdir(r, f"{D.OVERLAY}/layer-{NEWLAYER}")
        mkdir(r, f"{D.OVERLAY}/{OLD}/var-upper")
        put(r, "/boot/grub/grub.cfg", GRUB)
        for d in ("/boot", f"/boot/immutable/{OLD}"):
            for n in ("vmlinuz", "initrd.img", "System.map", "config"):
                put(r, f"{d}/{n}-{REL}", f"{n} in {d}")
        (r / "boot/boot").symlink_to(".")
        put(r, D.PERSISTENT_CONF, f"PERSISTENT=UUID={DATAU}\n")
        put(r, "/etc/crypttab", f"luks_crypt0 UUID={LUKSU} none luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass\n")
        put(r, "/etc/apt/apt.conf.d/99lastore-token.conf", TOKEN)
        D.ROOT = str(r)
        self.addCleanup(setattr, D, "ROOT", "")
        self.live = self.boot(NEW, BASE)
        self.layout = {"boot": {"deepin": {"immutable": True, "refusals": []}},
                       "storage": {"backup_sources": [{"path": p, "from": p} for p in ("/", "/persistent", "/boot", "/boot/efi")],
                                   "disks": [{"partitions": [{"content": {"type": "vfat"}}, {"content": {"type": "crypto_LUKS"}}]}],
                                   "luks_headers": [{"file": "luks2-header.img"}]}}

    def boot(self, ext, base, image=None):
        image = image or ("/boot/vmlinuz-" if ext == NEW else f"/boot/immutable/{ext}/vmlinuz-") + REL
        low = {m: overlay(m, ext, base) for m in ("/usr", "/etc", "/opt")}
        if ext != NEW:
            low["/var"] = ["/root/persistent/var"]
        return {"os": {"ID": "deepin", "VERSION_ID": "25"}, "immutable": True, "lowers": low,
                "admin": [{"index": 0, "ext": NEW, "base": BASE, "booted": ext == NEW}, {"index": 1, "ext": OLD, "base": OLDBASE, "booted": ext == OLD}],
                "flags": {"MergeModification": False, "PendingClean": False},
                "cmdline": f"BOOT_IMAGE={image} " + OPTS.replace("$DEEPIN_GFXMODE", "1920x1200,auto"), "release": REL,
                "luks": D.luks_lines("luks_crypt0", META, DUMP), "fs": {"/": ROOTU, "/persistent": DATAU}, "workers": [], "jobs": []}

    def pre(self):
        p = self.t / "layout.json"
        p.write_text(json.dumps(self.layout))
        return D.preflight(str(p), self.live)

    def refused(self, *words):
        got = self.pre()
        for w in words:
            self.assertTrue(any(w in g for g in got), f"{w!r} not in {got}")
        return got


class Preflight(System):
    def test_clean(self):
        self.assertEqual(self.pre(), [])

    def test_the_dump(self):
        self.layout["boot"]["deepin"]["refusals"] = ["deepin: a merge waits"]
        self.refused("bko-holt dump refuses: deepin: a merge waits")
        self.layout["boot"] = {"ostree": {}}
        self.refused("no boot.deepin", "took this deepin for an ostree system")

    def test_a_filesystem_left_out(self):
        del self.layout["storage"]["backup_sources"][1]
        self.refused("don't have /persistent")

    def test_a_header_not_kept(self):
        self.layout["storage"]["luks_headers"] = []
        self.refused("keeps 0 of the 1 LUKS2 headers")

    def test_modes(self):
        self.live["immutable"] = False
        put(self.r, D.WRITABLE, '{"enable": true, "booted": false}')
        self.refused("doesn't say \"Immutable mode:true\"", "has enable on")

    def test_what_waits_for_a_boot(self):
        for path, want in ((f"{D.DATA}/{NEW}/merge_modification_flag", "a merge of the modification layers waits"),
                           (f"{D.DATA}/{NEW}/pending_clean_flag", "a clean-up of the modification layers is pending"),
                           (f"{D.OVERLAY}/{NEW}/var_upper_confirm_rollback_flag", "a confirmed rollback's /var waits"),
                           (f"{D.OVERLAY}/{NEW}/etc-upper.trash", "a merge's leftovers are still there")):
            with self.subTest(path=path):
                p = put(self.r, path)
                self.refused(want)
                p.unlink()
        self.live["flags"]["PendingClean"] = True
        self.refused("says PendingClean: true")

    def test_grubs_screen_mode(self):
        """Run c3's baseline: the source's login had started a search."""
        put(self.r, D.GRUB_DDE, C3_DDE)
        got = self.refused("still finding GRUB's screen mode", "reboot, log in to the desktop")
        self.assertEqual(len(got), 1)
        # Ended (run r7's settled file), failed, or never started.
        for s in ('# Written by org.deepin.dde.Grub2\nDEEPIN_GFXMODE_ADJUSTED=1\nDEEPIN_GFXMODE_DETECT=\nGRUB_GFXMODE=1920x1080\n', "DEEPIN_GFXMODE_DETECT=2\n", ""):
            put(self.r, D.GRUB_DDE, s)
            self.assertEqual(self.pre(), [])

    def test_the_rollback_entry_or_an_unbooted_deployment(self):
        self.live = self.boot(OLD, OLDBASE)
        self.refused(f"the booted deployment is {OLD}, and the default one is {NEW}")
        self.live["lowers"] = {}
        self.refused("can't tell which deployment is booted")

    def test_parts_gone(self):
        shutil.rmtree(self.r / D.BASES.lstrip("/") / OLDBASE)
        shutil.rmtree(self.r / D.OVERLAY.lstrip("/") / f"layer-{NEWLAYER}")
        (self.r / f"boot/immutable/{OLD}/initrd.img-{REL}").unlink()
        self.refused(f"deployment {OLD} lacks {D.BASES}/{OLDBASE}", f"deployment {NEW} lacks {D.OVERLAY}/layer-{NEWLAYER}", f"names /boot/immutable/{OLD}/initrd.img-{REL}, which isn't on /boot")
        (self.r / D.DATA.lstrip("/") / OLD / D.PARENT).unlink()
        self.refused(f"deployment {OLD} doesn't say its base")

    def test_a_rollback_never_booted(self):
        """Run c1: every normal deepin's rollback lacks its layer until its
        first boot; it isn't a fault, before that boot or after."""
        over = self.r / D.OVERLAY.lstrip("/")
        self.assertFalse((over / f"layer-{LAYER}").exists())
        self.assertEqual(self.pre(), [])
        shutil.rmtree(over / OLD)
        self.assertEqual(self.pre(), [])
        for d in (f"layer-{LAYER}/usr", f"layer-{LAYER}/etc", f"{OLD}/etc-upper", f"{OLD}/var-upper"):
            (over / d).mkdir(parents=True)
        self.assertEqual(self.pre(), [])

    def test_why_no_header_was_kept(self):
        why = "nvme0n1p3: can't make /mnt/x for its LUKS2 header (a directory above it, /mnt, is writable by its group or others (mode 0777))"
        self.layout["storage"]["luks_headers"] = []
        self.layout["warnings"] = ["something else", why]
        self.refused("keeps 0 of the 1 LUKS2 headers", why)

    def test_writable_json(self):
        """Run r7's file: the switches are under "conf"."""
        conf = {"enable": False, "booted": False, "whitelist": [], "overlayDirs": [], "overlayAllDirs": True, "clearAfterReboot": True, "cleanData": False}
        put(self.r, D.WRITABLE, json.dumps({"version": 5, "conf": conf}))
        self.assertEqual(self.pre(), [])
        for k in ("enable", "booted"):
            for j in ({"version": 5, "conf": dict(conf, **{k: True})}, {k: True}):
                put(self.r, D.WRITABLE, json.dumps(j))
                self.refused(f"{D.WRITABLE} has {k} on")
        for j in ([], {"conf": None}):
            put(self.r, D.WRITABLE, json.dumps(j))
            self.assertEqual(self.pre(), [])

    def test_at_work(self):
        self.live.update(workers=["99 dpkg.real"], jobs=["/org/deepin/dde/Lastore1/Job1"])
        self.refused("at work: 99 dpkg.real", "lastore (deepin's updater) has a job")
        self.assertEqual(len(D.busy(self.live)), 2)
        self.assertEqual(D.busy({"workers": [], "jobs": []}), [])

    def test_a_crash_is_exit_2(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(D.main(["preflight", str(self.t / "nothing.json")]), 2)
        self.assertIn("couldn't tell", out.getvalue())


class Parsing(System):
    def test_workers(self):
        for pid, argv in ((10, ["/usr/bin/dpkg", "-i"]), (11, ["/bin/bash", "/usr/sbin/update-initramfs", "-u"]), (12, ["deepin-immutable-ctl", "admin", "status"]),
                          (13, ["/usr/bin/deepin-immutable-ctl", "admin", "deploy", "--auto-refresh"]), (14, ["/usr/bin/aptly"])):
            put(self.r, f"/proc/{pid}/cmdline", "\0".join(argv) + "\0")
        self.assertEqual(D.workers(), ["10 dpkg", "11 update-initramfs", "13 deepin-immutable-ctl"])

    def test_mountinfo(self):
        low = ":".join(overlay("/usr", NEW, BASE))
        mi = (f"28 1 254:1 / / rw,relatime shared:1 - ext4 /dev/mapper/x rw\n"
              f"40 28 0:35 / /usr ro,relatime shared:5 - overlay usr-overlay ro,lowerdir={low}\n")
        self.assertEqual(D.booted_ext(D.lowerdirs(mi)), NEW)
        self.assertIsNone(D.booted_ext(D.lowerdirs("28 1 254:1 / / rw - ext4 /dev/x rw\n")))

    def test_admin_status(self):
        s = f"* (index: 0)\n  ExtCommitIdIdx: {NEW}\n  BaseCommitIdIdx: {BASE}\n  (index: 1)\n  ExtCommitIdIdx: {OLD}\n  BaseCommitIdIdx: {OLDBASE}\n"
        self.assertEqual(D.admin_status(s), self.live["admin"])
        self.assertEqual(D.booted_flags("MergeModification: true\nPendingClean: false\n"), {"MergeModification": True, "PendingClean": False})
        self.assertTrue(D.immutable("Immutable mode:true\n"))
        self.assertFalse(D.immutable("Immutable mode:false\n"))

    def test_status_list_skips_the_expired(self):
        self.assertEqual(D.status_list(), [NEW, OLD])

    def test_grub_entries_once_each(self):
        self.assertEqual(D.grub_entries(GRUB), [(f"/boot/vmlinuz-{REL}", f"/boot/initrd.img-{REL}"),
                                                (f"/boot/immutable/{OLD}/vmlinuz-{REL}", f"/boot/immutable/{OLD}/initrd.img-{REL}")])


class Record(System):
    def rec(self, name, live=None, tree=None):
        p = self.t / name
        p.write_text("\n".join(D.record(tree, live or self.live)) + "\n")
        return str(p)

    def test_what_it_says(self):
        t = Path(self.rec("a")).read_text()
        for ln in (f"booted {NEW}", f"status 0 {NEW}", f"status 1 {OLD}", f"deploy {OLD} base={OLDBASE} upper={LAYER} lower=default opt_upper={NEWLAYER} opt_lower=default:{NEW}",
                   f"persistent-uuid {DATAU}", f"fs / {ROOTU}", f"entry {OLD} linux=/boot/immutable/{OLD}/vmlinuz-{REL} initrd=/boot/immutable/{OLD}/initrd.img-{REL}",
                   "link /boot/boot .", 'luks luks_crypt0 token 0 {"keyslots":["0"],"type":"usec-full-crypt"}'):
            self.assertIn(ln, t.splitlines())
        self.assertEqual(sum(ln.startswith("boot ") for ln in t.splitlines()), 8)

    def test_no_secret_in_it(self):
        t = Path(self.rec("a")).read_text() + "\n".join(D.state(self.live))
        for s in ("not-a-real-token", "lastore", "U0FMVA", "RElHRVNU"):
            self.assertNotIn(s, t)
        self.assertNotIn("99lastore", (BS1 / "bs1-deepin").read_text().split('"""', 2)[2], "the tool's code never names lastore's token file")

    def test_another_kind_of_token_is_a_hash(self):
        m = copy.deepcopy(META)
        m["tokens"]["1"] = {"type": "systemd-tpm2", "keyslots": ["0"], "tpm2-blob": "QkxPQg=="}
        lines = D.luks_lines("x", m, DUMP)
        self.assertNotIn("QkxPQg", "\n".join(lines))
        self.assertTrue(any('"systemd-tpm2"} sha256=' in ln for ln in lines))

    def test_compare(self):
        a = self.rec("a")
        lines, ok = D.compare(a, a)
        self.assertTrue(ok, lines)
        # GRUB fills DEEPIN_GFXMODE in from the screen that's on.
        live = dict(self.live, cmdline=self.live["cmdline"].replace("1920x1200", "1024x768"))
        self.assertTrue(D.compare(a, self.rec("b", live))[1])

    def differs(self, want, live=None):
        lines, ok = D.compare(self.base, self.rec("b", live))
        self.assertFalse(ok)
        bad = [ln for ln in lines if ln.startswith("  FAIL")]
        self.assertTrue(any(want in ln for ln in bad), bad)
        return bad

    def test_compare_fails(self):
        self.base = self.rec("a")
        m = copy.deepcopy(META)
        m["tokens"] = {}
        bad = self.differs("the LUKS2 headers' tokens", dict(self.live, luks=D.luks_lines("luks_crypt0", m, DUMP)))
        self.assertFalse(any("key slots" in b for b in bad))
        m = copy.deepcopy(META)
        m["keyslots"]["0"]["kdf"]["memory"] = 7
        self.differs("the LUKS2 headers' key slots", dict(self.live, luks=D.luks_lines("luks_crypt0", m, DUMP)))
        self.differs("the kernel command line", dict(self.live, cmdline=self.live["cmdline"] + " single"))
        put(self.r, f"/boot/immutable/{OLD}/initrd.img-{REL}", "another")
        bad = self.differs("the kernels, initrds")
        self.assertEqual(len(bad), 1, bad)
        put(self.r, D.DATA + "/status.list", f"{OLD}\n{NEW}\n")
        self.differs("the deployments in status.list, in order")

    def test_links(self):
        tree = self.t / "tree"
        for d in D.LINK_DIRS:
            put(tree, f"{d}/a", "x")
        os.link(tree / "ostree/a", tree / "ostree/b")
        self.assertIn("links ostree files=2 linked=1 names=2", D.record(str(tree), self.live))
        # A hard-linked symlink is restored as separate ones: files alike.
        (tree / "ostree/s").symlink_to("a")
        os.link(tree / "ostree/s", tree / "ostree/t", follow_symlinks=False)
        self.assertEqual(os.lstat(tree / "ostree/s").st_nlink, 2)
        self.assertIn("links ostree files=4 linked=1 names=2", D.record(str(tree), self.live))
        self.base = self.rec("a", tree=str(tree))
        (tree / "ostree/t").unlink()
        (tree / "ostree/t").symlink_to("a")
        lines, ok = D.compare(self.base, self.rec("b", tree=str(tree)))
        self.assertTrue(ok, lines)
        (tree / "ostree/b").unlink()
        put(tree, "ostree/b", "x")
        lines, ok = D.compare(self.base, self.rec("b", tree=str(tree)))
        self.assertFalse(ok)
        self.assertTrue(any("FAIL  the hard links" in ln for ln in lines))

    def test_state_moves(self):
        a = D.state(self.live)
        self.assertEqual(a, D.state(self.live))
        put(self.r, f"{D.DATA}/{NEW}/merge_modification_flag")
        self.assertNotEqual(a, D.state(self.live))

    def test_fsck(self):
        lines, ok = D.fsck(lambda repo: (0, "Validating refs...\robject fsck of 9 refs completed successfully.\n"))
        self.assertTrue(ok)
        self.assertEqual(len(lines), 3)
        lines, ok = D.fsck(lambda repo: (1, "error: Object missing: x\n") if repo == "/persistent/ostree/repo" else (0, "fine\n"))
        self.assertFalse(ok)
        self.assertEqual([ln[:6] for ln in lines], ["  ok  ", "  FAIL", "  ok  "])
        self.assertIn("Object missing", lines[1])


class BootCheck(System):
    def setUp(self):
        super().setUp()
        self.base = self.t / "deepin.txt"
        self.base.write_text("\n".join(D.record(None, self.live)) + "\n")

    def test_default_and_rollback(self):
        for live, kind, ext in ((self.live, "default", NEW), (self.boot(OLD, OLDBASE), "rollback", OLD)):
            with self.subTest(kind=kind):
                got = D.boot_check(str(self.base), live)
                self.assertEqual(got[:2], (kind, ext))
                self.assertTrue(got[3], got[2])

    def fails(self, live, want):
        kind, _, lines, ok = D.boot_check(str(self.base), live)
        self.assertFalse(ok)
        self.assertTrue(any(ln.startswith("  FAIL") and want in ln for ln in lines), lines)
        return kind

    def test_wrong(self):
        other = "7a" * 32 + ".0"
        self.assertEqual(self.fails(self.boot(other, BASE), "one of the baseline's 2 deployments"), "unknown")
        self.fails(self.boot(OLD, BASE), "its base deployment " + OLDBASE)
        self.fails(self.boot(OLD, OLDBASE, f"/boot/vmlinuz-{REL}"), "GRUB started the rollback entry's kernel")
        self.fails(dict(self.live, fs={"/": "other", "/persistent": DATAU}), "by UUID")
        live = self.boot(OLD, OLDBASE)
        del live["lowers"]["/var"]
        self.fails(live, "/var is an overlay")
        put(self.r, f"/boot/initrd.img-{REL}", "another")
        self.fails(self.live, "its initrd on /boot is the baseline's bytes")

    def confirm(self):
        """The disk after a confirmed rollback, as run c4 left it."""
        r = self.r
        put(r, D.DATA + "/status.list", f"{OLD}\n{NEW}\n")
        put(r, "/boot/grub/grub.cfg", GRUB.replace(OLD, NEW))
        for n in ("vmlinuz", "initrd.img", "System.map", "config"):
            put(r, f"/boot/immutable/{NEW}/{n}-{REL}", f"{n} in /boot")
            put(r, f"/boot/{n}-{REL}", f"{n} in /boot/immutable/{OLD}")
        live = self.boot(OLD, OLDBASE, f"/boot/vmlinuz-{REL}")
        del live["lowers"]["/var"]
        live["admin"] = [{"index": 0, "ext": OLD, "base": OLDBASE, "booted": True}, {"index": 1, "ext": NEW, "base": BASE, "booted": False}]
        return live

    def visit(self, ext=NEW, pids=()):
        return D.visit(str(self.base), self.boot(ext, OLDBASE)["lowers"], list(pids))

    def test_visit(self):
        self.assertEqual(self.visit(), ("default", ""))
        self.assertEqual(self.visit(OLD), ("rollback", ""))
        self.assertEqual(self.visit("7a" * 32 + ".0"), ("unknown", ""))
        kind, why = self.visit(OLD, [1745])
        self.assertEqual(kind, "confirming")
        self.assertIn("pid 1745", why)
        # Whichever runs: before the reboot, after it, or the old default by
        # what is its GRUB entry now.
        self.confirm()
        for ext in (OLD, NEW):
            kind, why = self.visit(ext)
            self.assertEqual(kind, "confirmed")
            self.assertIn(f"{OLD} is the default now, and {NEW}, the backup's default, isn't", why)
            self.assertIn("not the restore", why)
            self.assertNotIn("\n", why)
        # A deployment more or less is no confirmed rollback: let it be compared.
        put(self.r, D.DATA + "/status.list", f"{'7a' * 32}.0\n{NEW}\n")
        self.assertEqual(self.visit()[0], "default")

    def test_confirming_is_not_the_question(self):
        for pid, argv in ((10, ["/usr/sbin/deepin-immutable-ctl", "admin", "rollback", "--can-rollback", "-j"]), (11, ["deepin-immutable-ctl", "admin", "status"]),
                          (12, ["/usr/sbin/deepin-immutable-ctl", "admin", "rollback", "-w"]), (13, ["grep", "admin", "rollback"])):
            put(self.r, f"/proc/{pid}/cmdline", "\0".join(argv) + "\0")
        self.assertEqual(D.confirming(), [12])

    def test_confirmed(self):
        live = self.confirm()
        lines, ok = D.confirmed_check(str(self.base), live)
        self.assertTrue(ok, lines)
        self.assertIn(f"  note  its initrd's bytes are the baseline's /boot/immutable/{OLD}/initrd.img-{REL}", lines)

        def wrong(want, live=live):
            lines, ok = D.confirmed_check(str(self.base), live)
            self.assertFalse(ok)
            self.assertTrue(any(ln.startswith("  FAIL") and want in ln for ln in lines), lines)
        wrong("rollback deployment is booted", self.boot(NEW, BASE))
        wrong("waits for the next boot", dict(live, flags={"MergeModification": True}))
        put(self.r, "/boot/grub/grub.cfg", GRUB)
        wrong("grub.cfg agrees with status.list")
        self.confirm()
        put(self.r, f"/boot/vmlinuz-{REL}", "another")
        wrong(f"the kernel of the entry /boot/vmlinuz-{REL}")
        self.confirm()
        (self.r / f"boot/immutable/{NEW}/initrd.img-{REL}").unlink()
        wrong("its initrd is there")
        self.confirm()
        put(self.r, D.DATA + "/status.list", f"{NEW}\n{OLD}\n")
        wrong("the rollback first now")

    def test_before_it_is_confirmed(self):
        self.assertFalse(D.confirmed_check(str(self.base), self.live)[1])


ROWS = ["0o100644", "0", "0", "3", "1000000000000000000", "aa", "-"]
DIR = ["0o40755", "0", "0", "-", "1", "-", "-"]


class Manifest(Tmp):
    UP = f"persistent/overlay/data/{NEW}"

    def setUp(self):
        super().setUp()
        if not hasattr(os, "getxattr"):
            # macOS's Python has no os.getxattr or os.listxattr (Linux's: bs1-manifest runs on the
            # rescue image).  The fake trees carry no extended attributes, so these answer as Linux
            # does for them: no overlay xattr (ENODATA), and "-" in the xattrs column.
            def none(p, name, **k):
                raise OSError(errno.ENODATA, os.strerror(errno.ENODATA), p)
            for target, attr, new in ((os, "getxattr", none), (M, "xattrs", lambda p: "-")):
                patch = mock.patch.object(target, attr, new, create=True)
                patch.start()
                self.addCleanup(patch.stop)
        first = {"ext": NEW, "etc": [f"{self.UP}/etc-upper"], "usr": [f"{self.UP}/usr-upper"], "opt": [f"{self.UP}/opt-upper"]}
        self.first = f"{M.DEEPIN_DEFAULT}\t{json.dumps(first)}\n"

    def cmp(self, old, new, first=None):
        def write(name, rows, head):
            p = self.t / name
            p.write_text(head + "".join("\t".join([k, *v]) + "\n" for k, v in sorted(rows.items())))
            return str(p)

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = M.compare(write("a.tsv", old, self.first), write("b.tsv", new, first or self.first))
        return rc, out.getvalue()

    def changed(self, path, passes, **cols):
        """Whether PATH's change of COLS (by index c0..c8) passes."""
        links = ["1", "0x0"] if any(M.under(path, t) for t in M.DEEPIN_LINKED) else ["-", "0x0"]
        a = ROWS + links
        b = list(a)
        for c, v in cols.items():
            b[int(c[1:])] = v
        rc, out = self.cmp({path: a}, {path: b})
        self.assertEqual(rc == 0, passes, f"{path} {cols}: {out}")

    def test_the_same(self):
        rc, out = self.cmp({"boot/x": ROWS}, {"boot/x": ROWS})
        self.assertEqual(rc, 0, out)
        self.assertIn(f"default deployment {NEW}", out)

    def test_held(self):
        kernel = f"boot/vmlinuz-{REL}"
        for p in (kernel, f"boot/immutable/{OLD}/initrd.img-{REL}", "boot/grub/grub.cfg", f"persistent/ostree/data/{NEW}/checkout/etc/machine-id",
                  f"persistent/overlay/data/{OLD}/etc-upper/machine-id", f"persistent/overlay/data/{OLD}/var-upper/lib/x", "ostree/repo/objects/00/x.file",
                  "persistent/ostree/data/status.list", "boot/efi/EFI/deepin/grubx64.efi", f"ostree/deploy/deepin/deploy/{BASE}/usr/bin/x"):
            with self.subTest(p=p):
                self.changed(p, False, c5="bb")
        for p in (kernel, "boot/grub/grub.cfg", f"boot/immutable/{OLD}/vmlinuz-{REL}"):
            self.changed(p, False, c4="2000000000000000000")
            self.changed(p, False, c0="0o100600")

    def test_a_boots_own(self):
        self.changed("boot/grub/grubenv", True, c5="bb", c4="2000000000000000000")
        self.changed("boot/immutable/lock", True, c4="2000000000000000000")
        self.changed("boot/immutable/lock", False, c5="bb")
        self.changed(f"{self.UP}/etc-upper/.updated", True, c5="bb", c4="2000000000000000000")
        self.changed("persistent/var/log/syslog", True, c5="bb", c3="4", c4="2000000000000000000")
        for p in M.DEEPIN_REMADE:
            real = f"{self.UP}/etc-upper/{p[4:]}" if p.startswith("etc/") else "persistent/" + p.replace("*", "user")
            self.changed(real, True, c4="2000000000000000000")
            self.changed(real, False, c0="0o100600")

    def test_power_mode(self):
        """deepin-power-control's two files, as run c3 had them."""
        top, lower = f"persistent/overlay/data/layer-{LAYER}/etc", f"{self.UP}/etc-upper"
        self.first = f"{M.DEEPIN_DEFAULT}\t{json.dumps({'ext': NEW, 'etc': [top, lower], 'usr': [], 'opt': []})}\n"
        bal, sav = (f"{top}/{n}" for n in M.DEEPIN_POWER[:2])

        def reg(sha, t="1000000000000000000", mode="0o100644"):
            return [mode, "0", "0", "1708", t, sha, "-", "1", "0x0"]

        def white(t):
            return ["0o20000", "0", "0", "0", t, "dev:0:0", "-"]

        low = {f"{lower}/{M.DEEPIN_POWER[0]}": reg("ba")}
        idle = {**low, bal: white("1"), sav: reg("5a")}
        for new, ok in (({bal: white("2"), sav: reg("5a", "2")}, True),       # idle again: c3
                        ({bal: reg("ba", "2")}, True),                        # in use: the baseline's lower layer has its bytes
                        ({bal: reg("ba", "2"), sav: reg("5a", "2")}, True),   # changed while the list was made
                        ({bal: white("2"), sav: reg("xx", "2")}, False),      # bytes nobody knows
                        ({bal: reg("xx", "2")}, False),
                        ({bal: white("2")}, False),                           # neither mode's file
                        ({sav: reg("5a", "2", "0o100600"), bal: white("2")}, False),
                        ({}, False)):
            with self.subTest(new=new):
                rc, out = self.cmp(idle, {**low, **new})
                self.assertEqual(rc == 0, ok, out)
        # From a desktop in use to an idle one: no bytes for saving, and a
        # list that didn't work them out.
        rc, out = self.cmp({**low, bal: reg("ba")}, {**low, bal: white("2"), sav: reg("5a", "2")})
        self.assertNotEqual(rc, 0)
        self.assertIn(f"added: {sav}", out)
        self.assertNotIn(f"changed: {bal}", out)
        self.assertIn("drop-ins are not worked out (this list has none)", out)
        # Nowhere else: a lower layer, a checkout, another tlp.d file.
        for p in (f"{lower}/{M.DEEPIN_POWER[0]}", f"persistent/ostree/data/{NEW}/checkout/etc/{M.DEEPIN_POWER[0]}", f"{top}/tlp.d/30_deepin-power-control_x.conf"):
            rc, out = self.cmp({**idle, p: reg("ba")}, {**idle, p: reg("ba", "2")})
            self.assertNotEqual(rc, 0, p)

    def test_the_file_managers_index(self):
        """segments_3 gone with a later commit there (lib-deepin-x13, 2027-01-01)."""
        top = "persistent/home/bko/.local/share/deepin/dde-file-manager/filename-index"
        row = ["0o100664", "1000", "1000", "186", "1", "aa", "-", "-", "0x0"]

        def at(*names, d=top, **cols):
            return {f"{d}/{n}": [cols.get(f"c{i}", v) for i, v in enumerate(row)] for n in names}

        was = at("segments_3", "segments.gen", "_0.cfs", "_1.cfs")
        rest = at("segments.gen", "_0.cfs", "_1.cfs")
        for new in (at("segments_4", "_2.cfs"), at("segments_10")):         # (base 36)
            rc, out = self.cmp(was, {**rest, **new})
            self.assertEqual(rc, 0, out)
        rc, out = self.cmp(at("segments_z"), at("segments_10"))
        self.assertEqual(rc, 0, out)
        for why, new in (("no later commit", {}),
                         ("an earlier one", at("segments_2")),
                         ("another index's", at("segments_4", d=top + "2")),
                         ("another user's", at("segments_4", d=top.replace("/bko/", "/eve/"))),
                         ("another owner's", at("segments_4", c1="0")),
                         ("a directory", at("segments_4", c0="0o40755")),
                         ("no commit's name", at("segments_4.tmp"))):
            with self.subTest(why=why):
                rc, out = self.cmp(was, {**rest, **new})
                self.assertNotEqual(rc, 0, out)
                self.assertIn(f"missing: {top}/segments_3", out)
        # Nothing else of the index, and no other program's.
        rc, out = self.cmp(was, {**at("segments.gen", "_1.cfs"), **at("segments_4")})
        self.assertNotEqual(rc, 0, out)
        self.assertIn(f"missing: {top}/_0.cfs", out)
        self.assertNotIn("segments_3", out)
        d = "persistent/home/bko/.local/share/other/filename-index"
        self.assertNotEqual(self.cmp(at("segments_3", d=d), at("segments_4", d=d))[0], 0)

    def power_tree(self, files=None):
        """A tree with deepin-power-control's FILES in the base deployment;
        (its root, where they are, a list's rows of them, its first row)."""
        r = Path(tempfile.mkdtemp(dir=self.t))
        base = f"ostree/deploy/deepin/deploy/{BASE}/usr/{M.DEEPIN_POWER_SRC}"
        put(r, f"persistent/ostree/data/{NEW}/checkout/usr/share/deepin-immutable-ctl/state/ostree-parent", BASE + "\n")
        for n, v in (files or POWER).items():
            put(r, f"{base}/{n}", v)
        first = {"ext": NEW, "etc": [f"{self.UP}/etc-upper"], "usr": [f"{self.UP}/usr-upper"], "opt": []}
        power = M.deepin_power(str(r), first)
        rows = {f"{base}/{n}": ["0o100644", "0", "0", str(len(v)), "0", hashlib.sha256(v.encode()).hexdigest(), "-", "3", "0x0"]
                for n, v in (files or POWER).items()}
        return r, base, rows, f"{M.DEEPIN_DEFAULT}\t{json.dumps({**first, 'power': power})}\n", power

    def test_power_files_as_the_tool_makes_them(self):
        _, base, _, _, power = self.power_tree()
        self.assertEqual(sorted(power["from"]), sorted(f"{base}/{n}" for n in POWER if n != "configs/sample.yaml"))
        self.assertEqual(list(power["sha256"]), list(M.DEEPIN_MODES))
        for mode, made in POWER_MADE.items():
            for sha in made:
                self.assertIn(sha, power["sha256"][mode])
                self.assertFalse(any(sha in v for m, v in power["sha256"].items() if m != mode))
        # A quoted YAML value, by its text (RUNTIME_PM_BLACKLIST).
        src = M.power_sources(POWER)
        self.assertIn('\n# >>> From File: rule: 15-zhaoxin-xhci.yaml\n# [saving]\nRUNTIME_PM_BLACKLIST=00:12.0\n\n',
                      M.power_file(src, "saving", [frozenset(["zhaoxin"])]))

    def test_power_mode_not_in_the_baseline(self):
        """Run c6: the baseline from a desktop in use, the restored one idle."""
        _, base, shipped, first, _ = self.power_tree()
        top = f"{self.UP}/etc-upper"
        names = dict(zip(M.DEEPIN_MODES, (f"{top}/{n}" for n in M.DEEPIN_POWER)))

        def reg(sha, t="2", mode="0o100644"):
            return [mode, "0", "0", "1708", t, sha, "-", "1", "0x0"]

        was = {**shipped, names["balance"]: reg(POWER_MADE["balance"][0], "1")}
        white = {names["balance"]: ["0o20000", "0", "0", "0", "2", "dev:0:0", "-"]}
        for mode, made in POWER_MADE.items():
            for sha in made:
                for gone in ({}, white) if mode != "balance" else ({},):
                    rc, out = self.cmp(was, {**shipped, **gone, names[mode]: reg(sha)}, first)
                    self.assertEqual(rc, 0, f"{mode}: {out}")
        self.assertIn("worked out from deepin-power-control's 8 files", out)
        good = POWER_MADE["saving"][0]
        for why, new in (("another file", {names["saving"]: reg("5a" * 32)}),
                         ("another mode's bytes", {names["saving"]: reg(POWER_MADE["lowbat"][0])}),
                         ("another mode of the file", {names["saving"]: reg(good, mode="0o100600")}),
                         ("no such mode", {f"{top}/tlp.d/30_deepin-power-control_x.conf": reg(good)}),
                         ("a lower layer", {names["saving"]: reg(good), f"persistent/overlay/data/{OLD}/etc-upper/{M.DEEPIN_POWER[1]}": reg(good)}),
                         ("no mode's file", {})):
            with self.subTest(why=why):
                self.assertNotEqual(self.cmp(was, {**shipped, **white, **new}, first)[0], 0)
        # The tool's own files another system's: what they make says nothing.
        mode = f"{base}/configs/10-deepin-power-control-mode.conf"
        rc, out = self.cmp({**was, mode: reg("aa" * 32)}, {**shipped, **white, names["saving"]: reg(good)}, first)
        self.assertNotEqual(rc, 0)
        self.assertIn(f"aren't the baseline's ({mode})", out)
        self.assertIn(f"added: {names['saving']}", out)

    def test_power_files_not_understood(self):
        conf, rule = "configs/00-deepin-power-control-base.conf", "rules/15-epp.yaml"
        for f, text in ((conf, "A=b # c\n"), (conf, "A\n"), (conf, "A=%(B)s\n"), (rule, "- match: {mode: balance}\n  config:\n    A: b\n"),
                        (rule, "- config: &x\n    A: b\n"), (rule, "- when: x\n  config:\n    A: b\n"), (rule, "match:\n  mode: x\n"),
                        (rule, "- match:\n    mode: x\n   config:\n    A: b\n"),
                        (rule, "".join(f"- match:\n    feature: f{i}\n  config:\n    A: b\n" for i in range(11)))):
            with self.subTest(text=text):
                power = self.power_tree({**POWER, f: text})[4]
                self.assertEqual(list(power), ["unknown"])
                known, why = M.deepin_power_known({"power": power}, {}, {})
                self.assertEqual(known, {})
                self.assertIn("not worked out (", why)
        # Without the package: nothing in the row.
        self.assertIsNone(self.power_tree({"x": ""})[4])

    def test_power_files_in_the_layers(self):
        """The overlay's: an upper layer's file instead of the base's, and
        its own besides; nothing from below an opaque directory."""
        r, base, *_ = self.power_tree()
        upper = f"{self.UP}/usr-upper/{M.DEEPIN_POWER_SRC}"
        put(r, f"{upper}/rules/15-epp.yaml", "- config:\n    A: b\n")
        put(r, f"{upper}/configs/20-oem/1.conf", "C=d\n")
        got = M.overlay_files(str(r), [f"{self.UP}/usr-upper", base[:-len("/" + M.DEEPIN_POWER_SRC)]], M.DEEPIN_POWER_SRC)
        self.assertEqual(got["rules/15-epp.yaml"], f"{upper}/rules/15-epp.yaml")
        self.assertEqual(got["configs/20-oem/1.conf"], f"{upper}/configs/20-oem/1.conf")
        self.assertEqual(got["rules/11-dev-idle.yaml"], f"{base}/rules/11-dev-idle.yaml")
        self.assertEqual(set(got), {*POWER, "configs/20-oem/1.conf"})
        (r / upper / "rules/x.yaml").symlink_to("15-epp.yaml")
        self.assertIn("neither a file nor a directory", M.deepin_power(str(r), {"ext": NEW, "usr": [f"{self.UP}/usr-upper"]})["unknown"])
        with mock.patch.object(M.os, "getxattr", side_effect=lambda p, n, **k: b"y" if n == M.OVL_OPAQUE else (_ for _ in ()).throw(OSError())):
            (r / upper / "rules/x.yaml").unlink()
            got = M.overlay_files(str(r), [f"{self.UP}/usr-upper", base[:-len("/" + M.DEEPIN_POWER_SRC)]], M.DEEPIN_POWER_SRC)
        self.assertEqual(set(got), {"rules/15-epp.yaml", "configs/20-oem/1.conf"})

    def test_power_in_a_list(self):
        r, *_ = self.power_tree()
        put(r, M.DEEPIN_SOURCE, f"{NEW}\n")
        put(r, f"persistent/ostree/data/{NEW}/config", "upper=default\nlower=none\n")
        M.write(str(r), str(self.t / "m.tsv"))
        self.assertIn(POWER_MADE["saving"][0], M.read_deepin(str(self.t / "m.tsv"))["power"]["sha256"]["saving"])

    def test_grubs_screen_mode_has_no_rule(self):
        """Run c3's other changes stay failures: the preflight (and the
        rehearsal's graphics card) keep them from happening."""
        for p in ("boot/grub/grub.cfg", "boot/grub/themes/deepin/theme.txt", "boot/grub/themes.bak/deepin-fallback/theme.txt", f"{self.UP}/etc-upper/default/grub.d/11_dde.cfg"):
            self.changed(p, False, c5="bb", c4="2000000000000000000")
        p = "boot/grub/themes.bak/deepin/theme.txt"
        self.assertNotEqual(self.cmp({"boot": DIR}, {"boot": DIR, p: ROWS})[0], 0)

    def test_no_rule_for_all_of_persistent(self):
        self.changed("persistent/var/anything", False, c5="bb")
        self.changed("persistent/home/user/Documents/x", False, c5="bb")
        self.changed("persistent/new-top/x", False, c5="bb")
        self.assertFalse([p for p in (*M.DEEPIN_REMADE, *M.DEEPIN_KEPT) if p.startswith(("persistent", "*"))])

    def test_work_directories(self):
        for ext, ok in ((NEW, True), (OLD, False)):
            p = f"persistent/overlay/data/{ext}/etc-work/work"
            rc, out = self.cmp({p: DIR}, {})
            self.assertEqual(rc == 0, ok, out)

    def test_media(self):
        old = {"media": DIR, "media/user": DIR, "media/user/DRIVE": DIR}
        self.assertEqual(self.cmp(old, {"media": DIR})[0], 0)
        self.assertEqual(self.cmp({"media": DIR}, old)[0], 0)
        rc, out = self.cmp(dict(old, **{"media/user/DRIVE/file": ROWS}), {"media": DIR})
        self.assertNotEqual(rc, 0, out)

    def test_origin(self):
        x, y = (f"{M.OVL_ORIGIN}={v}" for v in ("MDE=", "MDI="))
        self.assertIn(M.OVL_ORIGIN, M.parse_xattrs(x))
        for p, ok in ((f"persistent/overlay/data/{OLD}/etc-upper/x", True), ("ostree/x", False)):
            a, b = ROWS[:6] + [x], ROWS[:6] + [y]
            self.assertEqual(self.cmp({p: a}, {p: b})[0] == 0, ok)
            self.assertNotEqual(self.cmp({p: a}, {p: ROWS})[0], 0, "gone altogether isn't a new value")

    def test_link_counts(self):
        for p in ("ostree/repo/objects/00/x.file", "persistent/ostree/repo/objects/00/x.file", "boot/immutable/repo/objects/00/x.file"):
            self.changed(p, False, c7="2")

    def visit(self, unbooted=True, after=None):
        """compare over a rollback visit, as run r7's added things; AFTER
        is added to the later rows."""
        over = "persistent/overlay/data"
        first = json.loads(self.first.split("\t")[1])
        before = dict(first, unbooted={OLD: [f"{over}/layer-{LAYER}"]}) if unbooted else first
        old = {f"{over}/{OLD}": DIR, f"{over}/{OLD}/var-upper": DIR, f"{over}/{OLD}/var-upper/seen": ROWS, f"ostree/deploy/deepin/deploy/{OLDBASE}/usr/x": ROWS}
        new = dict(old)
        for d in (f"layer-{LAYER}", f"layer-{LAYER}/etc", f"layer-{LAYER}/usr", *(f"{OLD}/{x}" for x in ("etc-upper", "etc-work", "opt-work", "usr-upper", "usr-work", "var-work"))):
            new[f"{over}/{d}"] = DIR
        new[f"{over}/layer-{LAYER}/etc/resolv.conf"] = new[f"{over}/{OLD}/var-upper/log/new"] = ROWS
        for k, v in (after or {}).items():
            if v is None:
                del new[k]
            else:
                new[k] = v
        keep, self.first = self.first, f"{M.DEEPIN_DEFAULT}\t{json.dumps(before)}\n"
        try:
            return self.cmp(old, new, keep)
        finally:
            self.first = keep

    def test_a_rollback_visit(self):
        rc, out = self.visit()
        self.assertEqual(rc, 0, out)
        self.assertIn(f"deployment {OLD} was never booted before the backup and has been since", out)
        self.assertNotIn("moved", out)
        # One booted before the backup already gets no exception.
        rc, out = self.visit(unbooted=False)
        self.assertNotEqual(rc, 0, out)
        self.assertNotIn("has been since", out)

    def test_a_visit_excuses_only_what_it_adds(self):
        over = "persistent/overlay/data"
        for k, v in ((f"{over}/{OLD}/var-upper/seen", None), (f"{over}/{OLD}/var-upper/seen", ROWS[:5] + ["bb"] + ROWS[6:]),
                     (f"ostree/deploy/deepin/deploy/{OLDBASE}/usr/x", None), (f"{over}/layer-{NEWLAYER}/etc/x", ROWS),
                     (f"{over}/{NEW}/usr-upper/x", ROWS), (f"persistent/ostree/data/{OLD}/checkout/etc/x", ROWS)):
            with self.subTest(k=k, v=v):
                rc, out = self.visit(after={k: v})
                self.assertNotEqual(rc, 0, out)

    def test_the_unbooted(self):
        r = self.tree()
        mkdir(r, f"persistent/overlay/data/layer-{LAYER}")
        put(r, f"persistent/ostree/data/{OLD}/config", f"upper={LAYER}\nlower=default\nopt_upper={NEWLAYER}\nopt_lower=default:{NEW}\n")
        mkdir(r, f"persistent/overlay/data/layer-{NEWLAYER}")
        self.assertNotIn("unbooted", M.deepin_default(str(r)))
        (r / f"persistent/overlay/data/layer-{LAYER}").rmdir()
        self.assertEqual(M.deepin_default(str(r))["unbooted"], {OLD: [f"persistent/overlay/data/layer-{LAYER}"]})
        self.assertIn('"unbooted"', self.write(r, "u.tsv").splitlines()[0])

    def test_a_visit_from_trees(self):
        """write and compare over a tree, before and after the visit."""
        r = self.tree()
        put(r, f"persistent/ostree/data/{OLD}/config", f"upper={LAYER}\nlower=default\n")
        put(r, f"persistent/overlay/data/{OLD}/var-upper/lib/x", "x")
        self.write(r, "a.tsv")
        put(r, f"persistent/overlay/data/layer-{LAYER}/etc/.updated", "x")
        mkdir(r, f"persistent/overlay/data/layer-{LAYER}/usr")
        mkdir(r, f"persistent/overlay/data/{OLD}/etc-upper")
        put(r, f"persistent/overlay/data/{OLD}/var-upper/lib/y", "x")
        self.write(r, "b.tsv")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = M.compare(str(self.t / "a.tsv"), str(self.t / "b.tsv"))
        self.assertEqual(rc, 0, out.getvalue())

    def test_the_default_moved(self):
        rc, out = self.cmp({"boot/x": ROWS}, {"boot/x": ROWS}, self.first.replace(NEW, OLD))
        self.assertIn("the default deployment or its layers moved", out)

    def tree(self):
        r = self.t / "tree"
        put(r, M.DEEPIN_SOURCE, f"{NEW}\n{OLD}\n")
        put(r, f"persistent/ostree/data/{NEW}/config", f"upper=default\nlower={LAYER}\nopt_upper=none\n")
        put(r, f"{self.UP}/etc-upper/apt/apt.conf.d/99lastore-token.conf", TOKEN)
        put(r, f"persistent/ostree/data/{NEW}/checkout/etc/apt/apt.conf.d/99lastore-token.conf", TOKEN)
        put(r, f"{self.UP}/etc-upper/hostname", "x")
        put(r, "ostree/repo/a", "x")
        os.link(r / "ostree/repo/a", r / "ostree/repo/b")
        put(r, "boot/grub/grub.cfg", "x")
        return r

    def test_the_default_deployment(self):
        self.assertEqual(M.deepin_default(str(self.tree())),
                         {"ext": NEW, "etc": [f"{self.UP}/etc-upper", f"persistent/overlay/data/layer-{LAYER}/etc"],
                          "usr": [f"{self.UP}/usr-upper", f"persistent/overlay/data/layer-{LAYER}/usr"],
                          "opt": [f"persistent/overlay/data/layer-{LAYER}/opt"]})
        self.assertIsNone(M.deepin_default(str(self.t)))

    def write(self, root, name):
        out = self.t / name
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            M.write(str(root), str(out))
        return out.read_text()

    def test_write_never_reads_the_token(self):
        r = self.tree()
        os.chmod(r / f"{self.UP}/etc-upper/apt/apt.conf.d/99lastore-token.conf", 0)
        t = self.write(r, "m.tsv")
        rows = {ln.split("\t")[0]: ln.split("\t") for ln in t.splitlines()}
        self.assertEqual(t.splitlines()[0].split("\t")[0], M.DEEPIN_DEFAULT)
        secret = [v for k, v in rows.items() if k.endswith("99lastore-token.conf")]
        self.assertEqual(len(secret), 2)
        for v in secret:
            self.assertEqual((v[4], v[6]), ("-", "secret"))
        self.assertNotIn(hashlib.sha256(TOKEN.encode()).hexdigest()[:16], t)
        self.assertEqual(rows["ostree/repo/a"][8], "2")
        self.assertEqual(rows["boot/grub/grub.cfg"][8], "-")

    def test_the_tokens_row(self):
        p = f"{self.UP}/etc-upper/{M.DEEPIN_SECRET}"
        a = ["0o100600", "0", "0", "-", "1", "secret", "-", "1", "0x0"]
        self.assertEqual(self.cmp({p: a}, {p: a[:4] + ["2"] + a[5:]})[0], 0)
        self.assertEqual(self.cmp({p: a}, {})[0], 0, "lastore makes it again, or not yet")
        self.assertNotEqual(self.cmp({p: a}, {p: ["0o100644", *a[1:]]})[0], 0)
        q = p.replace(NEW, OLD)
        self.assertNotEqual(self.cmp({q: a}, {})[0], 0, "the rollback deployment's came back")


@unittest.skipUnless(BASH44, "needs bash 4.4")
class Common(Tmp):
    def setUp(self):
        super().setUp()
        self.bin = self.t / "bin"
        self.bin.mkdir()
        (self.t / "status.list").write_text(NEW)

    def sh(self, body, os_id="deepin", units=None, **env):
        """BODY with bs1-common's functions and a fake systemctl, whose
        `show -P PROPERTY UNIT` answers UNITS["PROPERTY UNIT"]."""
        answers = "".join(f'"{k}") echo "{v}" ;;\n' for k, v in (units or {}).items())
        exe(self.bin / "systemctl", f'#!/bin/sh\necho "$*" >>"{self.t}/calls"\ncase $1 in\nshow) case "$3 $4" in\n{answers}esac ;;\nis-active) exit 1 ;;\nesac\nexit 0\n')
        (self.t / "os-release").write_text(f"ID={os_id}\n")
        fns = functions(BS1 / "bs1-common", "is_deepin", "is_ostree", "deepin_settle", "deepin_hold_updates", "deepin_hold_rollback").replace("/etc/os-release", f"{self.t}/os-release")
        fns = fns.replace("/run/ostree-booted", str(self.t / "status.list"))
        script = (assignments(BS1 / "bs1-common", "DEEPIN_") + f'\nDEEPIN_STATUS={self.t}/status.list DEEPIN_SETTLED={self.t}/settled DEEPIN_POLL=1 DEEPIN_WAIT=2\n'
                  + "say() { echo \"$*\"; }\n" + fns + "\n" + body)
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}", **env})

    def test_which_system(self):
        ask = "is_deepin && echo deepin; is_ostree && echo ostree; true"
        self.assertEqual(self.sh(ask).stdout, "deepin\n")
        self.assertEqual(self.sh(ask, os_id="bazzite").stdout, "ostree\n")
        (self.t / "status.list").unlink()
        self.assertEqual(self.sh(ask).stdout, "", "a deepin that isn't immutable is neither")

    def units(self, state, ended="", status="0", timer="active"):
        s, t = "deepin-immutable-cleanup.service", "deepin-immutable-cleanup.timer"
        return {f"ActiveState {s}": state, f"ExecMainExitTimestampMonotonic {s}": ended, f"ExecMainStatus {s}": status, f"ActiveState {t}": timer}

    def test_settle(self):
        for units, rc, want in ((self.units("inactive", "400000000"), 0, "is done"),
                                (self.units("failed", "4", "1"), 1, "failed in this boot"),
                                (self.units("inactive", "4", "3"), 1, "ended with status 3"),
                                (self.units("inactive", "0", timer="inactive"), 1, "reboot, then run this again"),
                                (self.units("activating", "0"), 1, "isn't done after 2 s"),
                                (self.units("inactive", "0"), 1, "isn't done after 2 s"),
                                ({}, 1, "systemctl doesn't say")):
            with self.subTest(want=want):
                (self.t / "settled").unlink(missing_ok=True)
                r = self.sh("deepin_settle", units=units)
                self.assertEqual(r.returncode, rc, r.stdout)
                self.assertIn(want, r.stdout)
                self.assertEqual(len(r.stdout.splitlines()), 1, "why=$(deepin_settle) is one line")

    def test_settle_is_remembered_and_is_deepins_alone(self):
        self.sh("deepin_settle", units=self.units("inactive", "400000000"))
        self.assertEqual(self.sh("deepin_settle").returncode, 0, "the hold's mask makes systemd forget the unit")
        (self.t / "settled").unlink()
        r = self.sh("deepin_settle; deepin_hold_updates", os_id="debian")
        self.assertEqual((r.returncode, r.stdout), (0, ""))

    def test_hold_is_for_this_boot(self):
        (self.t / "calls").unlink(missing_ok=True)
        r = self.sh("deepin_hold_updates")
        self.assertEqual(r.returncode, 0, r.stderr)
        mask = [ln for ln in (self.t / "calls").read_text().splitlines() if ln.startswith("mask")]
        self.assertEqual(len(mask), 1)
        self.assertTrue(mask[0].startswith("mask --runtime "))
        for u in ("deepin-immutable-cleanup.timer", "deepin-immutable-cleanup.service", "lastore-daemon.service", "lastoreAutoCheck.timer",
                  "apt-daily-upgrade.timer", "dpkg-db-backup.timer"):
            self.assertIn(f" {u}", mask[0])

    def hold_rollback(self, check):
        (self.t / "calls").unlink(missing_ok=True)
        r = self.sh(f"ask() {{ systemctl ASKED; {check}; }}; deepin_hold_rollback ask")
        return r.returncode, (self.t / "calls").read_text().splitlines()

    def test_hold_rollback(self):
        """Masked, asked, and only then stopped: a confirmation under way is
        lastore-daemon's child."""
        mask = "mask --runtime lastore-daemon.service deepin-immutable-cleanup.timer"
        self.assertEqual(self.hold_rollback("true"), (0, [mask, "ASKED", "stop lastore-daemon.service deepin-immutable-cleanup.timer", "is-active -q lastore-daemon.service"]))
        self.assertEqual(self.hold_rollback("false"), (1, [mask, "ASKED"]))
        self.assertEqual(self.sh("deepin_hold_rollback false", os_id="debian").returncode, 0)

    def test_dump_flags(self):
        fn = functions(BS1 / "bs1-backup", "dump_flags", "kept_headers")
        for kind, want in (("deepin", "--keep-luks-header all --luks-header-dir /x"), ("sysupdate", "--luks-header-dir /x"), ("none", "")):
            r = subprocess.run(["bash", "-c", f"is_deepin() {{ [[ {kind} == deepin ]]; }}\nis_sysupdate() {{ [[ {kind} == sysupdate ]]; }}\n{fn}\ndump_flags /x"], capture_output=True, text=True)
            self.assertEqual(r.stdout.strip(), want)
        (self.t / "layout.json").write_text(json.dumps({"storage": {"luks_headers": [{"file": "h.img"}]}}))
        ask = ["bash", "-c", fn + f'\nkept_headers "{self.t}"']
        r = subprocess.run(ask, capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't beside the layout", r.stdout)
        (self.t / "h.img").write_text("x")
        self.assertEqual(subprocess.run(ask, capture_output=True, text=True).stdout, "h.img\n")

    def keep(self, heads, files):
        """keep_headers with dump's FILES in a private directory and HEADS
        in the layout: its exit code, what it says, and the run directory."""
        src, run = Path(tempfile.mkdtemp(dir=self.t)), Path(tempfile.mkdtemp(dir=self.t))
        os.chmod(run, 0o777)
        for n, b in files.items():
            (src / n).write_bytes(b)
        (run / "layout.json").write_text(json.dumps({"storage": {"luks_headers": heads} if heads is not None else {}}))
        r = subprocess.run(["bash", "-c", functions(BS1 / "bs1-backup", "keep_headers") + f'\nkeep_headers "{src}" "{run}"'], capture_output=True, text=True)
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout, run

    def test_keep_headers(self):
        b = os.urandom(3 << 20)
        good = {"file": "luks2-header-nvme0n1p3.img", "bytes": len(b), "sha256": hashlib.sha256(b).hexdigest()}
        n = good["file"]
        rc, out, run = self.keep([good], {n: b})
        self.assertEqual((rc, out), (0, ""))
        self.assertEqual((run / n).read_bytes(), b)
        self.assertEqual(stat.S_IMODE((run / n).stat().st_mode), 0o600)
        for heads in (None, []):
            rc, out, run = self.keep(heads, {})
            self.assertEqual((rc, out, os.listdir(run)), (0, "", ["layout.json"]))
        for head, files, want in ((dict(good, sha256="0" * 64), {n: b}, "isn't the one the layout lists"), (good, {n: b[:-1]}, "isn't the one the layout lists"),
                                  (dict(good, bytes=1), {n: b}, "isn't the one the layout lists"), (good, {}, "can't keep"),
                                  (dict(good, file="../x"), {n: b}, "isn't a file's name"), ({}, {n: b}, "isn't a file's name")):
            with self.subTest(head=head):
                rc, out, run = self.keep([head], files)
                self.assertEqual(rc, 1)
                self.assertIn(want, out)
                self.assertEqual(os.listdir(run), ["layout.json"])

    def test_phase_1s_headers_go_through_run(self):
        """Run c1: dump keeps no header below the backup drive's root, 0777."""
        t = (BS1 / "bs1-backup").read_text()
        self.assertNotIn('dump_flags "$RUN"', t)
        body = t[t.index("if [[ -n $(dump_flags x) ]]; then"):]
        body = body[:body.index("\nfi\n", body.index("keep_headers")) + 4]
        b = b"header"
        for d in ("hbin", "run", "drive"):
            (self.t / d).mkdir()
        head = {"file": "h.img", "bytes": len(b), "sha256": hashlib.sha256(b).hexdigest()}
        exe(self.t / "hbin/bko-holt", f"""#!/usr/bin/env bash
echo "$@" >>"{self.t}/args"
while [[ $# -gt 0 ]]; do [[ $1 != --luks-header-dir ]] || {{ stat -c %a "$2" >"{self.t}/mode"; printf header >"$2/h.img"; }}; shift; done
echo '{json.dumps({"storage": {"luks_headers": [head]}})}'
""")
        for deepin in ("true", "false"):
            for f in (*(self.t / "drive").iterdir(), self.t / "args"):
                f.unlink(missing_ok=True)
            sh = (f"set -u\ndie() {{ echo \"$@\"; exit 1; }}\nis_deepin() {{ {deepin}; }}\nis_sysupdate() {{ false; }}\nhdr= disk=nvme0n1 BIN={self.t}/hbin SYS_RUN={self.t}/run "
                  f"RUN={self.t}/drive LOG={self.t}/log\n{functions(BS1 / 'bs1-backup', 'dump_flags', 'keep_headers')}\n{body}\necho \"hdr=$hdr\"\n")
            r = subprocess.run(["bash", "-c", sh], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "hdr=\n", ""))
            self.assertEqual(os.listdir(self.t / "run"), [], "the private copy stays")
            if deepin == "true":
                self.assertEqual((self.t / "mode").read_text(), "700\n")
                self.assertEqual((self.t / "drive/h.img").read_bytes(), b)
                self.assertIn(f"--luks-header-dir {self.t}/run/bs1-hdr.", (self.t / "args").read_text())
            else:
                self.assertEqual(os.listdir(self.t / "drive"), ["layout.json"])
                self.assertNotIn("--luks-header-dir", (self.t / "args").read_text())


@unittest.skipUnless(BASH44, "needs bash 4.4")
class Unlock(Tmp):
    """bs1-luks's luks_adopt on a fake deepin: attended unless the switch."""

    TAB = f"luks_crypt0 UUID={LUKSU} none luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass\n"

    def setUp(self):
        super().setUp()
        t = self.t
        self.bin = t / "bin"
        here = t / "drive/backshot1"
        (here / "keys").mkdir(parents=True)
        self.bin.mkdir()
        (t / "boot/immutable").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", here / "bs1-unlock-key")
        (here / "keys/disk-passphrase").write_text("s3cret")
        (t / "crypttab").write_text(self.TAB)
        (t / "ostree-booted").write_text("")
        (t / "cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-{REL} {OPTS}\n")
        rel = str(t).lstrip("/")
        for name, body in {
                "findmnt": f'case "$1 $2" in "-nro SOURCE") echo /dev/mapper/vg-Roota ;; "-no TARGET") echo "{t}/drive" ;; "-no SOURCE") echo /dev/sdb1 ;; "-no FSTYPE") echo ext4 ;; esac',
                "blkid": "echo mybig512", "cryptsetup": "exit 0", "modinfo": "exit 1", "swapon": "exit 0", "lsblk": "exit 0",
                # (bs1-luks sleeps after the stamp its new images must be newer than: long enough here
                # for the file clock's tick, up to 10 ms, or a fake remake is as old as the stamp.)
                "sleep": f"exec {shutil.which('sleep')} 0.02",
                "update-initramfs": f'echo "$*" >>"{t}/remakes"; echo x >"{t}/boot/initrd.img-{REL}"',
                "lsinitramfs": f'printf "%s\\n" {rel}/unlock-key {rel}/etc/backshot1/luks-unlock usr/lib/modules/6/usb-storage.ko'}.items():
            exe(self.bin / name, f"#!/bin/sh\n{body}\n")

    def adopt(self, what="luks_adopt", deepin=True, **env):
        t = self.t
        script = f"""
            is_deepin() {{ {'true' if deepin else 'false'}; }}
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot" LK_ITH_HOOK="{t}/ith-hook" UNLOCK_KEY="{t}/unlock-key"
            LK_OSTREE_BOOTED="{t}/ostree-booted"
            here="{t}/drive/backshot1" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p4 {LUKSU} luks_crypt0"; }}
            lk_early() {{ true; }}
            lk_grub_luks() {{ :; }}
            {'' if deepin else 'lk_generator() { echo initramfs-tools; }; LK_OSTREE_BOOTED=/nonexistent'}
            {what}
            """
        clean = {k: v for k, v in os.environ.items() if k != "BS1_DEEPIN_UNLOCK"}
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env={**clean, "PATH": f"{self.bin}:{os.environ['PATH']}", **env})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def test_attended_when_told_so(self):
        self.adopt(BS1_DEEPIN_UNLOCK="no")
        self.assertIn("family=A\n", self.rec())
        self.assertIn("usec-askpass", self.rec())
        self.assertNotIn("ostree (bko-holt", self.rec())
        self.assertEqual((self.t / "crypttab").read_text(), self.TAB)
        self.assertFalse((self.t / "ith-hook").exists())
        self.assertFalse((self.t / "remakes").exists())
        # The switch holds for one bs1-adopt.
        self.adopt()
        self.assertIn("family=D\n", self.rec())

    def test_the_drive_by_default(self):
        out = self.adopt()
        self.assertIn("family=D\n", self.rec(), out)
        self.assertIn("generator=initramfs-tools\n", self.rec())
        self.assertIn(f"volumes='luks_crypt0:{LUKSU}:D'", self.rec())
        tab = (self.t / "crypttab").read_text()
        self.assertIn(f"keyscript={self.t}/unlock-key", tab)
        self.assertNotIn("usec-askpass", tab)
        self.assertEqual((self.t / "remakes").read_text(), "-u -k all\n", "deepin's own wrapper, by its name")
        self.assertIn("manual_add_modules", (self.t / "ith-hook").read_text())
        # A later bs1-adopt changes nothing; nor does "no" turn it off.
        for env in ({}, {"BS1_DEEPIN_UNLOCK": "yes"}, {"BS1_DEEPIN_UNLOCK": "no"}):
            self.adopt(**env)
            self.assertIn("family=D\n", self.rec())
            self.assertEqual((self.t / "remakes").read_text(), "-u -k all\n")
        self.adopt("luks_off")
        self.assertEqual((self.t / "crypttab").read_text(), self.TAB, "deepin's own keyscript is back")
        self.assertFalse((self.t / "ith-hook").exists())
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_nowhere_else(self):
        self.adopt(deepin=False)
        self.assertIn("family=A\n", self.rec())
        self.assertIn("keyscript of its own (/lib/usec-crypt-kit/usec-askpass)", self.rec())
        self.assertEqual((self.t / "crypttab").read_text(), self.TAB)

    def test_fedoras_ostree_is_as_it_was(self):
        r = self.adopt('is_deepin() { false; }\nunset -f lk_generator\n. "%s/bs1-luks"\nLK_OSTREE_BOOTED="%s/ostree-booted"\nlk_generator' % (BS1, self.t))
        self.assertEqual(r.strip(), "prebuilt")

    def test_the_command_is_written_down(self):
        cmd = "sudo BS1_DEEPIN_UNLOCK=no sh /PATH/TO/DRIVE/backshot1/bs1-adopt"
        for f in ("bs1-luks", "bs1-adopt", "README.md"):
            self.assertIn(cmd, (BS1 / f).read_text(), f)
            self.assertNotIn("shown yet", (BS1 / f).read_text(), f)


class Wiring(unittest.TestCase):
    def order(self, text, *parts):
        at = -1
        for p in parts:
            n = text.find(p, at + 1)
            self.assertGreater(n, at, p)
            at = n

    def test_backup(self):
        t = (BS1 / "bs1-backup").read_text()
        self.order(t, "    if is_deepin; then why=$(deepin_settle)", "why=$(deepin_preflight \"$tmp\")",
                   "\nif is_deepin; then\n", "deepin_settle", "deepin_busy) ||", "deepin_hold_updates", "deepin-before.txt", "keep_headers \"$hdr\" \"$RUN\"", "deepin_preflight \"$RUN/layout.json\"",
                   "kept_headers \"$RUN\"", "bs1-deepin\" fsck", "bs1-deepin\" record \"$TREE\"", "deepin-after.txt")

    def test_verify(self):
        t = (BS1 / "bs1-verify").read_text()
        self.order(t, "DEEPIN_TOOL=", "boot-check \"$RUN/baseline/deepin.txt\"", "step \"the checks\"", "deepin_settle", "\"$DEEPIN_TOOL\" busy", "hold_updates",
                   "\"$DEEPIN_TOOL\" record \"$TREE\"", "\"$DEEPIN_TOOL\" compare", "fsck >", "drop_tree", "boot-check \"$B/deepin.txt\"")

    def test_a_rollback_visit(self):
        """The hold comes before the wait for the boot's end, and the cleanup
        job isn't waited for."""
        t = (BS1 / "bs1-verify").read_text()
        self.order(t, "if [[ $BOOT_CHECK == yes ]] && is_deepin; then", "visit_before\n", "deepin_hold_rollback deepin_stays", "BOOT: $DEEPIN_VISIT: FAIL", "exit 1",
                   "state=$(system_settled)", "[[ -n $visit_state ]] || visit_before\n", "$DEEPIN_VISIT == rollback ]] && ! deepin_cleaning", "hold_updates\n    visit_units\n", "test -z \"$visit_bad\"", "boot-check \"$RUN/baseline/deepin.txt\"", "step \"the checks\"", "deepin_stays")

    def visit_block(self, kinds, boot="yes"):
        """bs1-verify's block, its bs1-deepin visit answering KINDS in turn."""
        t = (BS1 / "bs1-verify").read_text()
        block = t[t.index("DEEPIN_VISIT='' DEEPIN_WHY="):t.index("settled=0\nstate=")]
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "kinds").write_text("".join(k + "\n" for k in kinds))
            script = f"""
                python3() {{ head -n 1 {d}/kinds; tail -n +2 {d}/kinds >{d}/rest; mv {d}/rest {d}/kinds; echo WHY; }}
                say() {{ echo "$*"; }}
                check() {{ shift; if "$@"; then echo ok; else echo bad; fi; }}
                is_deepin() {{ true; }}
                visit_before() {{ echo state; }}
                deepin_hold_rollback() {{ echo mask; "$@" || return 1; echo stop; }}
                DEEPIN_TOOL=t DEEPIN_CLEAN=c RUN=r LOG={d}/boot-1.log ATTEMPT={d} BOOT_CHECK={boot}
                {block}
                echo checks"""
            r = subprocess.run(["bash", "-uc", script], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stderr, "")
            boots = Path(d) / "BOOTS"
            return r.returncode, r.stdout.split("\n")[:-1], boots.read_text() if boots.exists() else ""

    def test_a_visit_is_held_first(self):
        self.assertEqual(self.visit_block(["rollback"] * 3), (0, ["state", "mask", "stop", "ok", "checks"], ""))
        self.assertEqual(self.visit_block(["default"]), (0, ["checks"], ""))
        self.assertEqual(self.visit_block(["confirmed"], boot="no"), (0, ["checks"], ""))

    def test_a_confirmed_rollback_is_said(self):
        rc, out, boots = self.visit_block(["confirmed"])
        self.assertEqual((rc, out[0], boots), (1, "WHY", "boot-1 confirmed: FAIL: the rollback was confirmed, nothing compared\n"))
        self.assertNotIn("checks", out)
        self.assertNotIn("mask", out)
        # Pressed between the two looks: the daemon is left to finish.
        rc, out, _ = self.visit_block(["rollback", "confirming", "confirming"])
        self.assertEqual((rc, out[:4]), (1, ["state", "mask", "bad", "WHY"]))
        self.assertNotIn("stop", out)

    def visit_units(self, state, before, after, baseline=(), deepin=True):
        """visit_before, the hold, visit_units: what they say, and visit_bad.
        `systemctl --failed` gives BEFORE until something is stopped."""
        with tempfile.TemporaryDirectory() as d:
            # visit_before reads paste's stdin with no file: GNU paste.
            (Path(d) / "bin").mkdir()
            if not shtools.gnu_bin(Path(d) / "bin", "paste"):
                self.skipTest("bs1-verify's visit_before needs GNU paste (stdin with no file) (on a Mac, Homebrew's coreutils)")
            (Path(d) / "run/baseline").mkdir(parents=True)
            (Path(d) / "run/baseline/failed-units.txt").write_text("".join(u + "\n" for u in baseline))
            script = f"""
                say() {{ echo "$*"; }}
                is_puppy() {{ false; }}; is_easyos() {{ false; }}; is_dinit() {{ false; }}; is_systemd_booted() {{ true; }}
                is_deepin() {{ {"true" if deepin else "false"}; }}
                is_sysupdate() {{ false; }}
                touched=
                systemctl() {{
                    case $1 in
                        stop) touched=yes ;;
                        is-system-running) echo {state}; [[ {state} == running ]] ;;
                        --failed) printf '%s loaded failed failed X\\n' $(if [[ $touched ]]; then echo {" ".join(after)}; else echo {" ".join(before)}; fi) | grep -v '^ ' ;;
                    esac
                }}
                {assignments(BS1 / "bs1-common", "DEEPIN_")}
                {functions(BS1 / "bs1-common", "failed_units")}
                {functions(BS1 / "bs1-verify", "visit_before", "visit_units")}
                RUN={d}/run
                visit_before
                systemctl stop x
                visit_units
                echo "bad: $visit_bad" """
            r = subprocess.run(["bash", "-uc", script], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}"})
            self.assertEqual(r.stderr, "")
            *said, bad = r.stdout.splitlines()
            return said, bad[len("bad: "):]

    def test_whose_failed_units(self):
        lastore, x = "lastore-daemon.service", "x.service"
        # Cycle c7's rollback visit, if the stop leaves lastore-daemon failed.
        said, bad = self.visit_units("running", [], [lastore])
        self.assertEqual(bad, "")
        self.assertEqual([ln.strip() for ln in said], ["before this visit stopped or masked anything: system state running, failed units: none",
                                                       f"{lastore} failed by this visit, which stops or masks it: not the restore's"])
        # Failed before the visit touched it: the boot's, the held one too.
        for u in (x, lastore):
            said, bad = self.visit_units("degraded", [u], [u, lastore])
            self.assertEqual(bad, u)
            self.assertIn(f"system state degraded, failed units: {u}", said[0])
            self.assertTrue(any(f"{u} failed before this visit touched anything, and not before the backup" in ln for ln in said), said)
        # Before the backup too.
        said, bad = self.visit_units("degraded", [x], [x], baseline=[x])
        self.assertEqual(bad, "")
        self.assertIn(f"{x} failed before this visit touched anything, and before the backup too", said[1])
        # Another, during the visit: told, and the boot's unless it was over.
        said, bad = self.visit_units("running", [], [x])
        self.assertEqual(bad, "")
        self.assertIn(f"WARNING: {x} failed during this visit, with the boot already over, and not before the backup", said[1])
        said, bad = self.visit_units("starting", [], [x, lastore])
        self.assertEqual(bad, x)
        self.assertIn(f"{x} failed during this visit, with the boot not over when it began (starting)", said[2])
        # Elsewhere no unit is deepin's.
        self.assertIn("WARNING", self.visit_units("running", [], [lastore], deepin=False)[0][1])
        self.assertEqual(len(self.visit_units("running", [], [])[0]), 1)

    def test_the_tool_goes_along(self):
        t = (BS1 / "backshot1").read_text()
        self.assertRegex(t, r'(?m)^ *cp "\$here"/bs1-\{[^}]*\} "\$here/bs1-deepin" .* "\$t/"$')
        self.assertRegex(t, r'(?m)^ *scp -q "\$\{OPTS\[@\]\}" "\$here/bs1-deepin" "root@\$HOST:\$d/backshot1/"')
        self.assertTrue(os.access(BS1 / "bs1-deepin", os.X_OK))

    def test_adopt_installs_by_apt_there(self):
        self.assertIn('if [[ -e /run/ostree-booted ]] && ! (. "$here/bs1-common" && is_deepin); then', (BS1 / "bs1-adopt").read_text())


if __name__ == "__main__":
    unittest.main()
