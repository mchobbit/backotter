"""PCLinuxOS's vm-update and GuestTest2 input (docs/design/pclinuxos.md PC3): in-guest.sh's
Linux.pclos, check-image.sh's S-dnf-pclos and K-pclos, guest_judge's rules, known-lines.json's
dnf-pclos.  The formats and log lines are pclinuxos's and pclinuxos-bios's (vm-update --try on
Chopin, 2026-12-02), the file systems' UUID made up."""

import json
import os
import re
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

HERE = Path(os.path.realpath(__file__)).parent
TESTVM = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

from t2lib import guest_judge as J  # noqa: E402

TEXT = (TESTVM / "update" / "in-guest.sh").read_text(encoding="utf-8")
UUID = "01234567-89ab-cdef-0123-456789abcdef"


def section(name):
    """in-guest.sh's section NAME's lines, as one text."""
    out, cur = [], None
    for line in TEXT.splitlines():
        m = re.match(r"\s*# t2-section: (\S+)\s*$", line)
        if m:
            cur = m[1]
        elif cur == name:
            out.append(line)
    return "\n".join(out)


def entry_id(k):
    return f"gnulinux-{k}-advanced-{UUID}"


class InGuest(unittest.TestCase):
    """The Linux.pclos section over stand-ins for dnf, rpm, uname and grub2-*."""

    def run_section(self, kernels, latest, running, saved=None, no_initrd=(), no_entry=(), default="GRUB_DEFAULT=saved", fail=""):
        """(exit status, output, dnf's calls, the kernels left, grubenv's saved_entry).  KERNELS are
        installed, LATEST is what kernel-latest requires ("": nothing), SAVED is the kernel of
        grubenv's entry."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            for x in ("boot/grub2", "etc/default", "bin"):
                (d / x).mkdir(parents=True)
            (d / "kernels").write_text("".join(k + "\n" for k in kernels))
            (d / "saved").write_text(entry_id(saved or running) + "\n")
            (d / "etc/default/grub").write_text(default + "\n")
            (d / "no-initrd").write_text("".join(k + "\n" for k in no_initrd))
            (d / "no-entry").write_text("".join(k + "\n" for k in no_entry))
            (d / "calls").write_text("")
            # /boot and grub.cfg, as installkernel leaves them
            remake = textwrap.dedent(f"""\
                remake() {{
                    rm -f {d}/boot/vmlinuz-* {d}/boot/initrd-*.img; : >{d}/boot/grub2/grub.cfg
                    for k in $(cat {d}/kernels); do
                        echo k >{d}/boot/vmlinuz-$k
                        grep -qxF "$k" {d}/no-initrd || echo i >{d}/boot/initrd-$k.img
                        grep -qxF "$k" {d}/no-entry && continue
                        for e in advanced recovery; do
                            echo "menuentry 'PCLinuxOS, with Linux $k' --class os \\$menuentry_id_option 'gnulinux-$k-$e-{UUID}' {{" >>{d}/boot/grub2/grub.cfg
                        done
                    done
                    ln -sf vmlinuz-none {d}/boot/vmlinuz-link
                }}
                """)
            stubs = {
                "dnf": remake + textwrap.dedent(f"""\
                    echo "$*" >>{d}/calls
                    case "$*" in *"{fail or 'no such call'}"*) exit 1 ;; esac
                    case "$*" in
                    *"--requires kernel-latest"*) [ -z "{latest}" ] || echo "kernel-{latest}" ;;
                    "-y install kernel-"*) echo "${{3#kernel-}}" >>{d}/kernels; remake ;;
                    "-y remove kernel-"*) grep -vxF "${{3#kernel-}}" {d}/kernels >{d}/k2; mv {d}/k2 {d}/kernels; remake ;;
                    esac
                    exit 0
                    """),
                "rpm": textwrap.dedent(f"""\
                    case "$1" in
                    -qa) sort -r {d}/kernels | sed 's/^/kernel-/' ;;
                    -q) echo "$4"; exit 0 ;;
                    esac
                    """),
                "uname": f"echo {running}\n",
                "grub2-editenv": f'[ "$*" = "- list" ] && echo "saved_entry=$(cat {d}/saved)"\n',
                "grub2-set-default": f'echo "$1" >{d}/saved\n',
            }
            for n, body in stubs.items():
                p = d / "bin" / n
                p.write_text("#!/bin/sh\n" + body)
                p.chmod(p.stat().st_mode | stat.S_IXUSR)
            code = (f'PATH={d}/bin:$PATH\nsay() {{ echo "in-guest: $*"; }}\nstep() {{ echo "in-guest: step: $*"; }}\n' + remake
                    + "remake\n(\n" + section("Linux.pclos").replace("/boot/", f"{d}/boot/").replace("/etc/", f"{d}/etc/")
                    + '\n); echo "rc=$?"\n')
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True)
            self.assertNotIn("not found", r.stderr)
            return (int(re.search(r"rc=(\d+)", r.stdout)[1]), r.stdout, (d / "calls").read_text().splitlines(),
                    (d / "kernels").read_text().split(), (d / "saved").read_text().strip())

    STEP = "in-guest: step: GRUB's default entry is kernel %s's"

    def test_picked_by_its_id_before_dnfs_fedora_steps(self):
        self.assertIn("elif grep -qs '^ID=pclinuxos$' /etc/os-release && has dnf; then", TEXT)
        self.assertLess(TEXT.index("'^ID=pclinuxos$'"), TEXT.index("elif has dnf && "))
        self.assertNotIn("mcelog", section("Linux.pclos"))

    def test_a_new_kernel_comes_by_name_and_is_grubs_default(self):
        rc, out, calls, kernels, saved = self.run_section(["6.18.64-pclos1"], "6.18.66-pclos1", "6.18.64-pclos1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, ["-y distro-sync --refresh", "-q repoquery --latest-limit=1 --requires kernel-latest",
                                 "-y install kernel-6.18.66-pclos1", "clean all"])
        self.assertEqual(sorted(kernels), ["6.18.64-pclos1", "6.18.66-pclos1"])
        self.assertEqual(saved, entry_id("6.18.66-pclos1"))
        self.assertIn(self.STEP % "6.18.66-pclos1", out)

    def test_nothing_to_do_is_no_step(self):
        """A step fires only when it changed something: one on every run would merge every run."""
        two = ["6.18.64-pclos1", "6.18.66-pclos1"]
        for running, saved in (("6.18.66-pclos1", None), ("6.18.64-pclos1", "6.18.66-pclos1")):
            rc, out, calls, kernels, _ = self.run_section(two, "6.18.66-pclos1", running, saved)
            self.assertEqual((rc, kernels), (0, two), out)
            self.assertNotIn("step:", out)
            self.assertFalse([c for c in calls if "install" in c or "remove" in c])

    def test_at_most_two_kernels_by_version_and_never_the_running_one(self):
        # 6.9 is older than 6.18, whatever the order rpm lists them in
        rc, out, calls, kernels, saved = self.run_section(["6.9.99-pclos1", "6.18.64-pclos1"], "6.18.66-pclos1", "6.18.64-pclos1")
        self.assertEqual((rc, sorted(kernels)), (0, ["6.18.64-pclos1", "6.18.66-pclos1"]), out)
        self.assertIn("-y remove kernel-6.9.99-pclos1 kernel-devel-6.9.99-pclos1", calls)
        rc, out, calls, kernels, saved = self.run_section(["6.9.99-pclos1", "6.18.64-pclos1"], "6.18.66-pclos1", "6.9.99-pclos1")
        self.assertEqual((rc, len(kernels)), (0, 3), out)
        self.assertFalse([c for c in calls if "remove" in c])
        self.assertEqual(saved, entry_id("6.18.66-pclos1"))

    def test_a_kernel_latest_older_than_what_is_installed(self):
        rc, out, calls, kernels, _ = self.run_section(["6.18.66-pclos1", "7.1.2-pclos1"], "6.18.64-pclos1", "7.1.2-pclos1")
        self.assertEqual((rc, kernels), (0, ["6.18.66-pclos1", "7.1.2-pclos1"]), out)
        self.assertFalse([c for c in calls if "install" in c])

    def test_what_stops_it(self):
        one, new = ["6.18.64-pclos1"], "6.18.66-pclos1"
        for kw, why in (({"fail": "distro-sync"}, None), ({"fail": "-y install"}, None),
                        ({"no_initrd": [new]}, f"has no initrd-{new}.img"),
                        ({"no_entry": [new]}, f"in-guest: grub.cfg has no entry for kernel {new}")):
            rc, out, calls, _, saved = self.run_section(one, new, one[0], **kw)
            self.assertEqual(rc, 1, (kw, out))
            self.assertIn(why or "", out)
            self.assertEqual(saved, entry_id(one[0]))
            self.assertNotIn("clean all", calls)
        rc, out, *_ = self.run_section(one, "", one[0])
        self.assertEqual((rc, "kernel-latest names no kernel" in out), (1, True))

    def test_a_grub_that_boots_the_first_entry_is_left(self):
        rc, out, _, _, saved = self.run_section(["6.18.64-pclos1"], "6.18.66-pclos1", "6.18.64-pclos1", default="GRUB_DEFAULT=0")
        self.assertEqual((rc, saved), (0, entry_id("6.18.64-pclos1")), out)
        self.assertNotIn("step:", out)


def sec(*parts):
    """Sections from (head, body) pairs; their order is kept."""
    return J.parse_sections("".join(f"=== {h}\n{b}\n" for h, b in parts) + "=== end\n")


class Judge(unittest.TestCase):
    CHECKS = {"pm": "dnf-pclos", "fw": "uefi", "established": True,
              "rules": {"source": "S-dnf-pclos", "loader": "L-grub", "kernel": "K-pclos", "boot": "B-lin", "mounts": "M-lin"}}

    @staticmethod
    def repo(*names, on=("x86_64", "kde6"), url="https://mirror.math.princeton.edu/pub/pclinuxos/apt/pclinuxos/64bit/RPMS."):
        return "\n".join(f"[{n}]\nname=\"PCLinuxOS {n} Repo\"\nbaseurl={url}{n}\ngpgcheck=0\ntype=rpm-md\nenabled={int(n in on)}\n"
                         for n in names or ("kde6", "kernel", "x86_64", "test", "unstable"))

    def sources(self, *parts):
        return J.s_dnf_pclos(sec(*parts))

    def test_sources(self):
        f = "file /etc/repo.d/default.repo"
        self.assertEqual(self.sources((f, self.repo())), [])
        self.assertEqual(self.sources(("cmd x", "")), [J.PCLOS_NO_REPO])
        self.assertEqual(self.sources((f, self.repo(on=("kde6",)))), [J.PCLOS_NO_MAIN])
        self.assertEqual(self.sources((f, self.repo("kde6"))), [J.PCLOS_NO_MAIN])
        for t in ("test", "unstable"):
            self.assertEqual(self.sources((f, self.repo(on=("x86_64", t)))), [J.PCLOS_TESTING])
        self.assertEqual(self.sources((f, self.repo(url="http://x/RPMS."))), [J.PCLOS_NOT_HTTPS])
        # a repository that is off may be anything; one in another file counts
        self.assertEqual(self.sources((f, self.repo() + "[old]\nbaseurl=file:///mnt\nenabled=0\n")), [])
        self.assertEqual(self.sources((f, self.repo()), ("file /etc/repo.d/dvd.repo", "[dvd]\nbaseurl=file:///mnt\nenabled=1")),
                         [J.PCLOS_NOT_HTTPS])
        self.assertEqual(self.sources((f, self.repo()), ("file /etc/apt/sources.list", "# none")), [])
        self.assertEqual(self.sources((f, self.repo()), ("file /etc/apt/sources.list", "rpm http://x pclinuxos main")), [J.PCLOS_APT])

    def kernels(self, *lines):
        return J.judge_kernels(sec(("cmd kernels", "\n".join(lines))), self.CHECKS)

    def test_kernels(self):
        a, b = "/boot/vmlinuz-6.18.64-pclos1", "/boot/vmlinuz-6.18.66-pclos1"
        ok = self.kernels(a, b)
        self.assertEqual((ok.v, ok.why), ("PASS", "2 kernels"))
        self.assertEqual(self.kernels(a, b, "/boot/vmlinuz-6.12.120-pclos1").lines, ["more kernels than the updater keeps"])
        self.assertEqual(self.kernels(a, b + " no-initrd").lines, [J.PCLOS_NO_INITRD])
        self.assertEqual(self.kernels(a + " not-nash", b + " no-initrd").lines, [J.PCLOS_NO_INITRD, J.PCLOS_NOT_NASH])
        self.assertEqual(self.kernels().lines, ["no kernel found"])

    def grub(self, saved):
        cfg = "set default=\"${saved_entry}\"\n" + "".join(
            f"menuentry 'PCLinuxOS, with Linux {k}' $menuentry_id_option '{entry_id(k)}' {{\n\tlinux\t/boot/vmlinuz-{k} ro\n}}\n"
            for k in ("6.18.66-pclos1", "6.18.64-pclos1"))
        return J.l_grub(sec(("file /boot/grub2/grub.cfg", cfg), ("file /boot/grub2/grubenv", "saved_entry=" + entry_id(saved)),
                            ("file /etc/default/grub", "GRUB_DEFAULT=saved")))

    def test_the_default_is_the_newest_kernels(self):
        """L-grub's: GRUB_SAVEDEFAULT keeps the old kernel's entry until another is chosen."""
        self.assertEqual(self.grub("6.18.66-pclos1"), [])
        self.assertEqual(self.grub("6.18.64-pclos1"), ["GRUB's saved default isn't the newest kernel"])

    def test_the_reboot_runs_the_newest_kernel(self):
        two = ["installed 6.18.64-pclos1", "installed 6.18.66-pclos1"]
        self.assertEqual(J.newest_kernel_lines(["running 6.18.66-pclos1"] + two, "K-pclos"), [])
        self.assertEqual(J.newest_kernel_lines(["running 6.18.64-pclos1"] + two, "K-pclos"), [J.NOT_NEWEST])
        self.assertEqual(J.newest_kernel_lines(["running 6.18.66-pclos1"] + two[:1], "K-pclos"), [J.NO_MODULES])


class Hooks(unittest.TestCase):
    """check-image.sh's K-pclos arm on a made /boot."""

    def arm(self):
        t = (TESTVM / "test2" / "guest" / "check-image.sh").read_text(encoding="utf-8")
        m = re.search(r"^    if has_rule K-pclos; then\n.*?^    fi\n", t, re.M | re.S)
        self.assertIsNotNone(m)
        return m[0]

    def cpio(self, d, name, init):
        """D/NAME: a gzip newc cpio with /init (no init: None)."""
        src = Path(d, "src")
        src.mkdir(exist_ok=True)
        for f in src.iterdir():
            f.unlink()
        (src / "rc").write_text("x\n")
        if init is not None:
            (src / "init").write_text(init)
        subprocess.run(f"cd {src} && ls | cpio -o -H newc 2>/dev/null | gzip >{d}/boot/{name}", shell=True, check=True)

    def test_each_kernels_image(self):
        # (GNU cpio's options, which PCLinuxOS's cpio has; macOS's is bsdcpio)
        if b"GNU" not in subprocess.run(["sh", "-c", "cpio --version 2>&1"], capture_output=True).stdout:
            self.skipTest("no GNU cpio")
        with tempfile.TemporaryDirectory() as d:
            os.mkdir(f"{d}/boot")
            for k in ("1-ok", "2-sh", "3-none", "4-empty", "5-noinit"):
                Path(d, "boot", f"vmlinuz-{k}").write_text("k")
            os.symlink("vmlinuz-1-ok", f"{d}/boot/vmlinuz-link")
            os.symlink("vmlinuz-1-ok", f"{d}/boot/vmlinuz")
            self.cpio(d, "initrd-1-ok.img", "#!/bin/nash\nmount -t proc /proc /proc\n")
            self.cpio(d, "initrd-2-sh.img", "#!/bin/sh\n")
            self.cpio(d, "initrd-5-noinit.img", None)
            Path(d, "boot", "initrd-4-empty.img").write_text("")
            code = 'has_rule() { [ "$1" = K-pclos ]; }\n' + self.arm().replace("/boot/", f"{d}/boot/")
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True)
            self.assertEqual(r.stdout.replace(f"{d}/boot/", "").splitlines(),
                             ["vmlinuz-1-ok", "vmlinuz-2-sh not-nash", "vmlinuz-3-none no-initrd", "vmlinuz-4-empty no-initrd",
                              "vmlinuz-5-noinit not-nash"], r.stderr)

    def test_the_rules_are_emitted(self):
        t = (TESTVM / "test2" / "guest" / "check-image.sh").read_text(encoding="utf-8")
        self.assertIn("has_rule S-dnf-pclos && emit /etc/repo.d/*.repo /etc/apt/sources.list", t)
        self.assertIn("has_rule K-pclos; then", (TESTVM / "test2" / "guest" / "check-after.sh").read_text(encoding="utf-8"))


class KnownLines(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.known = json.loads((TESTVM / "test2" / "guest" / "known-lines.json").read_text(encoding="utf-8"))

    def left(self, pm, *raw):
        return [x["line"] for x in J.sweep_lines({"update": "\n".join(raw) + "\n"}, J.known_filter(self.known, pm), [])]

    CHATTER = [
        "Updating and loading repositories:", " PCLinuxOS KDE 6 Repo                   100% | 212.6 KiB/s | 245.6 KiB |  00m01s",
        "Repositories loaded.", "Package                                Arch   Version                     Repository      Size",
        "Reinstalling:", " lib64xvid4                            x86_64 0:1.3.2-1pclos2012          x86_64     725.6 KiB",
        "   replacing lib64xvid4                x86_64 0:1.3.2-1pclos2012          <unknown>  725.6 KiB",
        " yt-dlp                                noarch 0:2026.11.23-1pclos2026     x86_64      18.5 MiB", "Installing dependencies:",
        "Transaction Summary:", " Upgrading:         41 packages", " Replacing:         42 packages",
        "Total size of inbound packages is 201 MiB. Need to download 201 MiB.",
        "After this operation, 16 MiB extra will be used (install 771 MiB, remove 756 MiB).",
        "After this operation, 160 MiB will be freed (install 0 B, remove 160 MiB).",
        "[ 1/43] cpupower-0:6.18.66.pclos1-1pclo 100% | 134.8 KiB/s | 162.6 KiB |  00m01s", "-" * 80,
        "[43/43] Total                           100% |   6.3 MiB/s | 200.6 MiB |  00m32s", "Running transaction",
        "[ 1/86] Prepare transaction             100% | 429.0   B/s |  85.0   B |  00m00s",
        ">>> Running %post scriptlet: pipewire-pulseaudio-0:1.6.12-1pclos2026.x86_64", ">>> Scriptlet output:",
        ">>> A reboot is recommended to start the pipewire sound system.",
        ">>> A reboot is recommended after updating udisk2.", ">>> ", ">>> make clean.....(bad exit status: 2)",
        ">>> 'make' -j4 -C /lib/modules/6.18.66-pclos1/build M=$(pwd).....", ">>> DKMS: install Completed.",
        ">>>    - Installing to /lib/modules/6.18.66-pclos1/kernel/3rdparty/broadcom-wl/", ">>> depmod....(bad exit status: 1)",
        "Warning: skipped OpenPGP checks for 43 packages from repository: x86_64", "Complete!", "Nothing to do.",
        "Last metadata expiration check: 0:01:44 ago on 2026-12-02 05:39:07.",
        "Removed 12 files, 13 directories (total of 12 MiB). 0 errors occurred.",
        "in-guest: step: GRUB's default entry is kernel 6.18.66-pclos1's"]

    def test_chatter_goes(self):
        self.assertEqual(self.left("dnf-pclos", *self.CHATTER), [])

    def test_what_must_stay(self):
        for x in (">>> 'make' -j4 -C /lib/modules/6.18.66-pclos1/build M=$(pwd).....(bad exit status: 2)",
                  "Error: Failed to download metadata (baseurl: \"https://x/RPMS.x86_64\") for repository \"x86_64\"",
                  "Removed 12 files, 13 directories (total of 12 MiB). 2 errors occurred.",
                  "Warning: skipped OpenPGP checks for 43 packages from repository: elsewhere",
                  "in-guest: kernel-latest names no kernel", "in-guest: /boot/vmlinuz-6.18.66-pclos1 has no initrd-6.18.66-pclos1.img",
                  ">>> [RPM] %post(kernel-6.18.66-pclos1-1-1pclos2026.x86_64) scriptlet failed, exit status 1"):
            self.assertEqual(len(self.left("dnf-pclos", x)), 1, x)
        self.assertEqual(self.left("dnf", "in-guest: step: GRUB's default entry is kernel 6.18.66-pclos1's"),
                         ["in-guest: step: GRUB's default entry is kernel N.N.N-pclosN's"])


if __name__ == "__main__":
    unittest.main()
