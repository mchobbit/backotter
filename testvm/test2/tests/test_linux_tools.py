"""The Linux rescue image's tools for whoever sits at the console (docs/design/rescue-tui.md,
"More tools"): build-backotter-layer.sh's package lists, tame_tools and check_tools on a fake
root, and the same promises in stick/linux/checks.sh, its manifest and stick/layer's rule masks."""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

STICK = Path(__file__).resolve().parents[3] / "stick"
TEXT = (STICK / "build-backotter-layer.sh").read_text()
EXCLUDES = STICK / "layer" / "etc" / "dpkg" / "dpkg.cfg.d" / "50-backotter-tools"
DOC = (STICK.parent / "docs" / "design" / "rescue-tui.md").read_text()
CHECKS = (STICK / "linux" / "checks.sh").read_text().splitlines()
BASH = shtools.bash()

EIGHT = ("smartmontools gddrescue cifs-utils nfs-common nvme-cli ntfs-3g exfatprogs acl attr psmisc lsof "
         "parted hdparm").split()
# What the packages bring that matters here, as Ubuntu 26.10's do.
FILES = {
    "usr/bin/ntfs-3g": 0o4755, "usr/sbin/mount.nfs": 0o4755, "usr/sbin/mount.cifs": 0o4755,
    "usr/sbin/hdparm": 0o755, "usr/sbin/mount.fuse3": 0o755,
    "usr/lib/systemd/system-sleep/hdparm": 0o755,
    "usr/lib/udev/rules.d/85-hdparm.rules": 0o644, "usr/lib/udev/rules.d/70-nvmf-autoconnect.rules": 0o644,
    "usr/lib/udev/rules.d/71-nvmf-hpe.rules": 0o644, "usr/lib/udev/rules.d/99-nfs.rules": 0o644,
    "usr/lib/systemd/system/smartmontools.service": 0o644, "usr/lib/systemd/system/rpcbind.socket": 0o644,
    "usr/share/man/man8/mount.ntfs.8.gz": 0o644,
}
LINKS = {"usr/sbin/mount.ntfs": "mount.ntfs-3g", "usr/sbin/mount.ntfs-3g": "../bin/ntfs-3g",
         "usr/sbin/mount.lowntfs-3g": "../bin/lowntfs-3g", "usr/sbin/mount.nfs4": "mount.nfs",
         "usr/sbin/mount.smb3": "mount.cifs"}


def function(name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", TEXT, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


def assignment(name, op="="):
    """NAME=(...) over as many lines as it has."""
    m = re.search(rf"^{name}{re.escape(op)}\(.*?\)$", TEXT, re.M | re.S)
    assert m, f"no {name}{op}("
    return m.group(0) + "\n"


def words(name):
    """NAME's words, as bash reads the script's own assignments."""
    s = (assignment("ARCHIVE_PACKAGES") + assignment("TOOL_PACKAGES") + assignment("ARCHIVE_PACKAGES", "+=")
         + assignment("TOOL_NEEDS") + re.search(r"^MASK_UNITS=\(.*?^\)\n", TEXT, re.M | re.S).group(0)
         + assignment("TOOL_MASK_UNITS") + assignment("MASK_UNITS", "+=") + assignment("MASK_RULES")
         + assignment("DISABLE_UNITS"))
    r = subprocess.run([BASH, "-c", s + f'printf "%s\\n" "${{{name}[@]}}"'], capture_output=True, text=True, check=True)
    return r.stdout.split()


def check_line(name):
    found = [x for x in CHECKS if x.startswith(f"check {name} ")]
    assert len(found) == 1, (name, len(found))
    return found[0]


@unittest.skipUnless(BASH, "no bash 4.4 or later")
class Lists(unittest.TestCase):

    def test_the_packages(self):
        tools, archive = words("TOOL_PACKAGES"), words("ARCHIVE_PACKAGES")
        for p in EIGHT:
            self.assertIn(p, tools)
        self.assertTrue(set(tools) <= set(archive))
        self.assertEqual(len(archive), len(set(archive)))

    def test_what_they_need_is_let_through_but_not_asked_for(self):
        """Names of one Ubuntu release alone would stop the other's install."""
        needs = words("TOOL_NEEDS")
        self.assertFalse(set(needs) & set(words("ARCHIVE_PACKAGES")))
        self.assertIn("libntfs-3g90", needs)
        self.assertIn("libntfs-3g89t64", needs)
        self.assertIn("Package: ${ARCHIVE_PACKAGES[*]} ${TOOL_NEEDS[*]}\n", TEXT)
        install = TEXT[TEXT.index("-y -q --no-install-recommends install"):]
        self.assertNotIn("TOOL_NEEDS", install[:install.index(">/dev/null")])

    def test_the_rule_masks(self):
        """One file each in stick/layer, with no rule in it, and the image's check names them all.
        Beside them only BackOtter's own rules, each named here."""
        own = ["62-backotter-force-screen.rules"]   # turns the picture on when no display is found
        rules = words("MASK_RULES")
        self.assertLessEqual({"85-hdparm.rules", "70-nvmf-autoconnect.rules"}, set(rules))
        d = STICK / "layer" / "etc" / "udev" / "rules.d"
        self.assertFalse(set(own) & set(rules))
        self.assertEqual(sorted(rules + own), sorted(os.listdir(d)))
        for r in own:
            self.assertTrue([x for x in (d / r).read_text().splitlines() if x.strip() and not x.startswith("#")], r)
        for r in rules:
            for x in (d / r).read_text().splitlines():
                self.assertTrue(x.startswith("#"), (r, x))
            self.assertTrue((d / r).read_text().startswith(f"# Masks /usr/lib/udev/rules.d/{r}: "))
        line = check_line("ro-boot-udev-masked")
        self.assertEqual(re.search(r"for r in (.*?);", line).group(1).split(), rules)
        self.assertIn(f'echo "{len(rules)} empty', line)

    def test_the_units_and_the_images_check(self):
        masked, off = words("TOOL_MASK_UNITS"), words("DISABLE_UNITS")
        self.assertLessEqual(set(masked), set(words("MASK_UNITS")))
        for u in ("rpcbind.socket", "rpcbind.service", "nfs-client.target", "uuidd.socket"):
            self.assertIn(u, off)
            self.assertNotIn(u, words("MASK_UNITS"))     # an NFS 3 mount starts rpcbind
        line = check_line("user-tools-off")
        self.assertEqual(re.findall(r"masked:(\S+?)[ ;]", line), masked)
        self.assertLessEqual(set(re.findall(r"disabled:(\S+?)[ ;]", line)), set(off))
        # Disabled before they are masked: a link left would still name smartd's unit.
        self.assertLess(TEXT.index('systemctl disable "${TOOL_MASK_UNITS[@]}"'), TEXT.index('systemctl mask "${MASK_UNITS[@]}"'))


@unittest.skipUnless(BASH, "no bash 4.4 or later")
class TameAndCheck(unittest.TestCase):
    """tame_tools, then check_tools, with chroot's programs played by in_root."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-linux-tools-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root = self.t / "root"
        for f, mode in FILES.items():
            self.put(f, mode)
        for f, to in LINKS.items():
            os.symlink(to, self.root / f)
        for n in ("hostnqn", "hostid"):     # the postinst's: in no package's list
            (self.root / "etc/nvme").mkdir(parents=True, exist_ok=True)
            (self.root / "etc/nvme" / n).write_text("x\n")
        (self.root / EXCLUDES.parent.relative_to(STICK / "layer")).mkdir(parents=True)
        self.excludes = self.root / EXCLUDES.relative_to(STICK / "layer")
        shutil.copy(EXCLUDES, self.excludes)        # stick/layer's files are in before tame_tools
        self.files = [*FILES, *LINKS]
        self.states = {}
        self.fails = "-"

    def put(self, f, mode):
        p = self.root / f
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("x\n")
        p.chmod(mode)

    def run_it(self, tame=True):
        (self.t / "files").write_text("".join(f"/{f}\n" for f in self.files))
        (self.t / "states").write_text("".join(f"{u} {s}\n" for u, s in self.states.items()))
        script = (
            "set -euo pipefail\n"
            'die() { echo "build-backotter-layer: $*" >&2; exit 1; }\n'
            f'root={self.root} upper={self.root} t={self.t} fails="{self.fails}"\n'
            'in_root() {\n'
            '    case "$*" in\n'
            '        "$fails"*) return 1 ;;\n'
            '        "dpkg -L "*) cat "$t/files" ;;\n'
            '        "dpkg-query "*) echo rpcbind; return 1 ;;\n'
            '        "dpkg-statoverride --update --add root root "*) chmod "$6" "$root$7"; echo "$7" >>"$t/overrides" ;;\n'
            '        "systemctl is-enabled "*) grep "^$3 " "$t/states" | cut -d" " -f2 ;;\n'
            '    esac\n'
            '}\n'
            + assignment("TOOL_PACKAGES") + assignment("TOOL_NEEDS") + assignment("MASK_RULES")
            + re.search(r"^tool_excludes\(\) .*\n", TEXT, re.M).group(0) + function("tame_tools") + function("check_tools")
            + ("tame_tools\n" if tame else "") + "check_tools\necho done\n")
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True)

    def ok(self, **kw):
        r = self.run_it(**kw)
        self.assertEqual((r.returncode, r.stdout), (0, "done\n"), r.stderr)

    def dies(self, what, **kw):
        r = self.run_it(**kw)
        self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)
        self.assertIn(what, r.stderr)

    def test_tamed(self):
        self.ok()
        for f in ("usr/sbin/mount.ntfs", "usr/sbin/mount.ntfs-3g", "usr/sbin/mount.lowntfs-3g",
                  "usr/lib/systemd/system-sleep/hdparm", "etc/nvme/hostnqn", "etc/nvme/hostid"):
            self.assertFalse(os.path.lexists(self.root / f), f)
        for f in ("usr/bin/ntfs-3g", "usr/sbin/mount.nfs", "usr/sbin/mount.cifs"):
            self.assertEqual((self.root / f).stat().st_mode & 0o7777, 0o755, f)
        for f in ("usr/sbin/mount.nfs4", "usr/sbin/mount.smb3"):     # NFS and SMB mounts need them
            self.assertTrue((self.root / f).exists(), f)

    def test_a_layers_own_fusermount3(self):
        """arm64's base has no fuse3, so there it comes with ntfs-3g, setuid root."""
        self.put("usr/bin/fusermount3", 0o4755)
        self.files.append("usr/bin/fusermount3")
        self.ok()
        self.assertEqual((self.root / "usr/bin/fusermount3").stat().st_mode & 0o7777, 0o755)
        self.assertIn("/usr/bin/fusermount3", (self.t / "overrides").read_text().split())

    def test_an_upgrade_on_the_running_stick_brings_nothing_back(self):
        """dpkg itself is told: what to leave out, by the packages' own names, and the modes."""
        self.ok()
        self.assertEqual((self.t / "overrides").read_text().split(),
                         ["/usr/bin/ntfs-3g", "/usr/sbin/mount.nfs", "/usr/sbin/mount.cifs"])
        # dpkg stops on a line it doesn't know, and would then install nothing.
        rules = [x for x in EXCLUDES.read_text().splitlines() if not x.startswith("#")]
        self.assertEqual(len(rules), 4)
        for x in rules:
            self.assertRegex(x, r"^path-exclude=/usr/[a-z0-9./-]+$")
        self.assertRegex(EXCLUDES.name, r"^[A-Za-z0-9_-]+$")     # dpkg skips any other name
        self.files.remove("usr/sbin/mount.lowntfs-3g")
        self.dies("no package has the file /usr/sbin/mount.lowntfs-3g", tame=False)

    def test_a_file_that_is_gone_stops_the_build(self):
        os.remove(self.root / "usr/lib/systemd/system-sleep/hdparm")
        self.dies("")
        self.setUp()
        os.remove(self.excludes)
        self.dies("no list of the files")

    def test_untamed_stops_the_build(self):
        self.dies("", tame=False)

    def test_each_fault_stops_the_build(self):
        self.ok()
        for what, f, mode in (("setuid or setgid: /usr/bin/new", "usr/bin/new", 0o4755),
                              ("setuid or setgid: /usr/bin/new", "usr/bin/new", 0o2755),
                              ("/usr/sbin/mount.exfat would change", "usr/sbin/mount.exfat", 0o755),
                              ("/usr/lib/systemd/system-sleep/new would run", "usr/lib/systemd/system-sleep/new", 0o755),
                              ("/usr/lib/udev/rules.d/86-new.rules is new", "usr/lib/udev/rules.d/86-new.rules", 0o644),
                              ("a package starts a unit", "usr/lib/systemd/system/x.target.wants/new.service", 0o644)):
            with self.subTest(f=f, mode=mode):
                was = list(self.files)
                self.put(f, mode)
                self.files.append(f)
                self.dies(what, tame=False)
                os.remove(self.root / f)
                self.files = was
        (self.root / "etc/nvme/hostid").write_text("x\n")
        self.dies("/etc/nvme/hostid is the build host's", tame=False)

    def test_an_enabled_unit_stops_the_build(self):
        for state, good in (("masked", True), ("disabled", True), ("static", True), ("enabled", False),
                            ("enabled-runtime", False)):
            with self.subTest(state):
                self.setUp()
                self.states = {"rpcbind.socket": state, "smartmontools.service": "masked"}
                if good:
                    self.ok()
                else:
                    self.dies("rpcbind.socket is enabled")

    def test_a_tool_that_does_not_run_stops_the_build(self):
        for c, what in (("ddrescue --version", "ddrescue --version fails"), ("mount.nfs -V", "mount.nfs -V fails"),
                        ("sh -c truncate", "mkfs.exfat or fsck.exfat fails"), ("dpkg -L", "can't list the files")):
            with self.subTest(c):
                self.setUp()
                self.fails = c
                self.dies(what)


class Image(unittest.TestCase):

    def test_the_checks_name_every_tool(self):
        line = check_line("user-tools")
        for c in ("smartctl", "ddrescue", "mount.cifs", "mount.nfs", "nvme", "ntfs-3g", "getfacl", "setfacl",
                  "getfattr", "setfattr", "killall", "pstree", "fuser", "lsof", "parted", "hdparm"):
            self.assertIn(f'"{c} ', line)
        self.assertIn("mkfs.exfat ", check_line("user-tools-mounts"))
        off = check_line("user-tools-off")
        for f in ("/usr/bin/ntfs-3g", "/usr/sbin/mount.nfs", "/usr/sbin/mount.cifs", "/etc/nvme/hostnqn",
                  "/etc/nvme/hostid"):
            self.assertIn(f, off)
        self.assertEqual(len([x for x in CHECKS if x.startswith("[arm64] check user-tools-fuse ")]), 1)

    def test_the_off_check_finds_a_setuid_file_and_the_build_hosts_names(self):
        """The line itself, its paths and its systemctl and ss moved to a fake system."""
        text = check_line("user-tools-off")
        with tempfile.TemporaryDirectory() as d:
            t = Path(d)
            for f in ("usr/bin/ntfs-3g", "usr/sbin/mount.nfs", "usr/sbin/mount.cifs", "etc/nvme/x"):
                (t / f).parent.mkdir(parents=True, exist_ok=True)
                (t / f).write_text("")
                (t / f).chmod(0o755)
            for p in ("/usr/bin/", "/usr/sbin/", "/usr/lib/", "/etc/nvme/"):
                text = text.replace(" " + p, f" {d}{p}")
            masked = "|".join(re.findall(r"masked:(\S+?)[ ;]", text))
            fake = (f'systemctl() {{ case $1 in is-active) return 1;; esac; case $2 in {masked}) echo masked;; *) echo disabled;; esac; }}\n'
                    'ss() { :; }\n')
            inner = re.match(r"check user-tools-off '(.*)'$", text).group(1)

            def run():
                r = subprocess.run(["sh", "-c", fake + inner], capture_output=True, text=True)
                return r.returncode, r.stdout.strip()

            self.assertEqual(run(), (0, "9 units off, port 111 closed, none setuid"))
            for f in ("usr/bin/ntfs-3g", "usr/sbin/mount.nfs", "usr/sbin/mount.cifs"):
                (t / f).chmod(0o4755)
                self.assertEqual(run(), (1, f"{d}/{f} is setuid"))
                (t / f).chmod(0o755)
            for f in ("etc/nvme/hostnqn", "etc/nvme/hostid"):
                (t / f).write_text("x")
                self.assertEqual(run(), (1, f"{d}/{f} is there"))
                (t / f).unlink()

    def test_the_checks_are_good_shell_and_fail_without_the_tools(self):
        text = (STICK / "boot-test.py").read_text()
        func = text[text.index("check() { n=$1;"):]
        func = func[:func.index('"""')]
        names = ("user-tools", "user-tools-off", "user-tools-mounts", "ro-boot-udev-masked")
        with tempfile.TemporaryDirectory() as d:
            for c in ("sh", "tr", "cut"):
                os.symlink(shutil.which(c), os.path.join(d, c))
            for n in names:
                self.assertEqual(subprocess.run(["sh", "-n"], input=check_line(n), text=True).returncode, 0, n)
            r = subprocess.run([shutil.which("sh")], input=func + "\n".join(map(check_line, names[:3])) + "\n",
                               text=True, capture_output=True, env={"PATH": d})
        self.assertEqual([x.split()[1:3] for x in r.stdout.splitlines()], [[n, "FAIL"] for n in names[:3]], r.stderr)

    def test_the_manifest_has_every_package(self):
        text = (STICK / "linux" / "manifest.sh").read_text()
        got = []
        for k in ("user-tools", "disk-tools", "file-tools"):
            m = re.findall(rf"(?m)^mf {k} 'dpkg-query .*\" (.*)'$", text)
            self.assertEqual(len(m), 1, k)
            got += m[0].split()
        for p in EIGHT:
            self.assertEqual(got.count(p), 1, p)


class Doc(unittest.TestCase):

    def test_no_example_mounts_on_mnt_itself(self):
        """BackOtter's programs make /mnt/bko-target and the like: a share there is in their way."""
        part = DOC[DOC.index("**More tools**"):DOC.index("**The menu stays.**")]
        got = re.findall(r"(?:^|`)((?:mount|umount|ntfs-3g|findmnt) [^`\n]*)", part, re.M)
        self.assertGreaterEqual(len([x for x in got if "/run/" in x]), 4)
        for x in got:
            self.assertNotRegex(x, r"/mnt(?![/\w])")


if __name__ == "__main__":
    unittest.main()
