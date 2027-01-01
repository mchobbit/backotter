"""PCLinuxOS's vm-update and GuestTest2 input (docs/design/pclinuxos.md PC3): in-guest.sh's
Linux.pclos, check-image.sh's S-dnf-pclos and K-pclos, guest_judge's rules, known-lines.json's
dnf-pclos; and PC4's: the rc.d-chkconfig boot state (compare/boot-state.sh, ht1.sh's BOOTSTATE), ht1.sh's
pclos_boot_check, the two SticTest1 directories, the specs' entries.  The formats and log lines are
pclinuxos's and pclinuxos-bios's (vm-update --try and the probes on Chopin, 2026-12-02), the file systems'
UUID made up."""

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

    def run_section(self, kernels, latest, running, saved=None, no_initrd=(), no_entry=(), default="GRUB_DEFAULT=saved", fail="",
                    esp=None):
        """(exit status, output, dnf's calls, the kernels left, grubenv's saved_entry).  KERNELS are
        installed, LATEST is what kernel-latest requires ("": nothing), SAVED is the kernel of
        grubenv's entry.  ESP: {path in /boot/EFI: content}, left in self.esp after the run."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            for x in ("boot/grub2", "etc/default", "bin"):
                (d / x).mkdir(parents=True)
            for rel, body in (esp or {}).items():
                (d / "boot/EFI" / rel).parent.mkdir(parents=True, exist_ok=True)
                (d / "boot/EFI" / rel).write_text(body)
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
            self.esp = {str(f.relative_to(d / "boot/EFI")): f.read_text()
                        for f in (d / "boot/EFI").rglob("*") if f.is_file()} if esp is not None else None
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

    def test_the_fallback_loader_follows_grubx64(self):
        """EFI/BOOT/BOOTX64.EFI becomes the updated EFI/pclinuxos/grubx64.efi (the 2026-12-06
        update left the install's), its names as the ESP has them; one equal already, or no ESP
        (pclinuxos-bios), is no step."""
        two = ["6.18.64-pclos1", "6.18.66-pclos1"]
        msg = "in-guest: step: EFI/BOOT/BOOTX64.EFI is EFI/pclinuxos/grubx64.efi again"
        rc, out, _, _, _ = self.run_section(two, "6.18.66-pclos1", "6.18.66-pclos1",
                                            esp={"EFI/pclinuxos/grubx64.efi": "new", "EFI/BOOT/BOOTX64.EFI": "old"})
        self.assertEqual(rc, 0, out)
        self.assertEqual(self.esp, {"EFI/pclinuxos/grubx64.efi": "new", "EFI/BOOT/BOOTX64.EFI": "new"})
        self.assertIn(msg, out)
        rc, out, _, _, _ = self.run_section(two, "6.18.66-pclos1", "6.18.66-pclos1",
                                            esp={"EFI/pclinuxos/grubx64.efi": "new", "EFI/BOOT/BOOTX64.EFI": "new"})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("step:", out)
        rc, out, _, _, _ = self.run_section(two, "6.18.66-pclos1", "6.18.66-pclos1", esp={"EFI/pclinuxos/grubx64.efi": "new"})
        self.assertEqual((rc, self.esp), (0, {"EFI/pclinuxos/grubx64.efi": "new"}), out)
        self.assertNotIn("step:", out)
        rc, out, _, _, _ = self.run_section(two, "6.18.66-pclos1", "6.18.66-pclos1")
        self.assertEqual(rc, 0, out)
        self.assertNotIn("step:", out)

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
        self.assertEqual(self.kernels(a + " unknown-maker", b + " no-initrd").lines, [J.PCLOS_NO_INITRD, J.PCLOS_UNKNOWN_MAKER])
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


class DracutsMounts(unittest.TestCase):
    """after:shadow over the update of 2026-12-31, which put dracut's initramfs in mkinitrd's place."""
    # pclinuxos's mount points in mount order, before and after (t2v-20261231T1624-089d-r2)
    BEFORE = "/ /dev /proc /sys /sys/kernel/debug /run /dev/pts /sys/firmware/efi/efivars /dev/shm /proc /boot/EFI /proc/sys/fs/binfmt_misc /proc/sys/fs/binfmt_misc"
    AFTER = "/proc /sys /dev /dev/pts /dev/shm /run / /sys/kernel/debug /run /dev/pts /sys/firmware/efi/efivars /dev/shm /boot/EFI /proc/sys/fs/binfmt_misc /proc/sys/fs/binfmt_misc"

    def shadow(self, after, classed):
        mounts = lambda s: sec(("cmd mounts", "\n".join(["format mount-p"] + [f"x {t} fs rw 0 0" for t in s.split()])))  # noqa: E731
        return J.judge_after(mounts(self.BEFORE), mounts(after), Judge.CHECKS, classed)["after:shadow"]

    def test_the_second_mounts_are_classed(self):
        limits = json.loads((TESTVM / "test2" / "guest" / "limits.json").read_text(encoding="utf-8"))
        self.assertEqual(self.shadow(self.AFTER, None).new,
                         [f"{p} is shadowed by a later mount on {p}" for p in ("/dev/pts", "/dev/shm", "/run")])
        for g in ("pclinuxos", "pclinuxos-bios"):
            self.assertEqual(self.shadow(self.AFTER, limits[g]).v, "LIMIT")
            self.assertEqual(self.shadow(self.AFTER + " /boot", limits[g]).new, ["/boot/EFI is shadowed by a later mount on /boot"])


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
            for k in ("1-ok", "2-sh", "3-none", "4-empty", "5-noinit", "6-dracut"):
                Path(d, "boot", f"vmlinuz-{k}").write_text("k")
            os.symlink("vmlinuz-1-ok", f"{d}/boot/vmlinuz-link")
            os.symlink("vmlinuz-1-ok", f"{d}/boot/vmlinuz")
            self.cpio(d, "initrd-1-ok.img", "#!/bin/nash\nmount -t proc /proc /proc\n")
            self.cpio(d, "initrd-2-sh.img", "#!/bin/sh\n")
            self.cpio(d, "initrd-5-noinit.img", None)
            Path(d, "boot", "initrd-4-empty.img").write_text("")
            Path(d, "boot", "initrd-6-dracut.img").write_text("not gzip\n")
            # dracut's lsinitrd, which lists any cpio but names modules only of its own images
            os.mkdir(f"{d}/bin")
            Path(d, "bin", "lsinitrd").write_text('#!/bin/sh\necho "Image: $1: 30M"\ncase $1 in *-dracut.img) printf "dracut modules:\\nbase\\n" ;; esac\n')
            os.chmod(f"{d}/bin/lsinitrd", 0o755)
            code = f'PATH={d}/bin:$PATH\nhas_rule() {{ [ "$1" = K-pclos ]; }}\n' + self.arm().replace("/boot/", f"{d}/boot/")
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True)
            self.assertEqual(r.stdout.replace(f"{d}/boot/", "").splitlines(),
                             ["vmlinuz-1-ok", "vmlinuz-2-sh unknown-maker", "vmlinuz-3-none no-initrd", "vmlinuz-4-empty no-initrd",
                              "vmlinuz-5-noinit unknown-maker", "vmlinuz-6-dracut"], r.stderr)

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
        "in-guest: step: GRUB's default entry is kernel 6.18.66-pclos1's",
        "in-guest: step: EFI/BOOT/BOOTX64.EFI is EFI/pclinuxos/grubx64.efi again"]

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


SPEC = json.loads((TESTVM / "test2" / "guest" / "spec.json").read_text(encoding="utf-8"))["entries"]
HT1 = (TESTVM / "holttest1d" / "ht1.sh").read_text(encoding="utf-8")


class RealHooks(unittest.TestCase):
    """The two guests' own hook output (fixtures/guest/*-before.out: the spec's rules, PC4's
    boot-state.sh, on Chopin 2026-12-02, after PC3's second update)."""

    def test_the_guests_pass(self):
        limits = json.loads((TESTVM / "test2" / "guest" / "limits.json").read_text(encoding="utf-8"))
        policy = json.loads((TESTVM / "test2" / "classes.json").read_text(encoding="utf-8"))["policy"]["guest"]["judge"]
        for g in ("pclinuxos", "pclinuxos-bios"):
            checks = SPEC[g]["checks"]
            sec = J.parse_sections((HERE / "fixtures" / "guest" / f"{g}-before.out").read_text(encoding="utf-8"))
            self.assertEqual(J.check_hook(sec, J.required_image(checks) + J.required_after(checks)), (True, None), g)
            img = J.judge_image(sec, checks, policy, updates=2)
            self.assertEqual({n: v.v for n, v in img.items()},
                             {"image:sources": "PASS", "image:loader": "PASS", "image:free": "PASS", "image:kernels": "PASS"}, g)
            after = J.judge_after(sec, sec, checks)
            self.assertEqual({n: v.v for n, v in after.items()},
                             {"after:boot-state": "PASS", "after:failed-units": "PASS", "after:fstab": "PASS",
                              "after:shadow": "LIMIT", "after:newest-kernel": "PASS"}, g)
            # (limits.json's other three lines came with dracut: DracutsMounts)
            self.assertEqual(after["after:shadow"].lines,
                             [f"{p} is shadowed by a later mount on {p}" for p in ("/proc", "/proc/sys/fs/binfmt_misc")], g)
            self.assertLessEqual(set(after["after:shadow"].lines), set(limits[g]["after:shadow"]["lines"]), g)
            self.assertEqual((sec.cmd("boot-state") or [])[:2], ["init rc.d-chkconfig", "state running"], g)


class BootState(unittest.TestCase):
    """The rc.d-chkconfig arm of compare/boot-state.sh and of ht1.sh's BOOTSTATE, over a stand-in /etc,
    /var/lock/subsys and /proc, and stub runlevel, chkconfig, ps and pgrep."""

    LINKS = ("S-1avahi-daemon S-1cups-browsed S08ufw S10network S12rsyslog S13irqbalance S14network-up S24openvpn "
             "S40wpa S53messagebus S54udev-post S55sshd S90crond S99rc-local K10seatd").split()
    LOCKS = "avahi-daemon ufw network rsyslog messagebus sshd crond local".split()
    PROCS = "avahi-daemon cups-browsed rsyslogd irqbalance dbus-daemon sshd crond".split()

    def run_script(self, text, locks=LOCKS, procs=PROCS, release=True, busy=0, level="N 3", env=None):
        """TEXT's output: BUSY, how many `ps` calls still show rc or prcsys; `sleep` moves /proc/uptime on."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            for x in ("etc/rc.d/rc3.d", "etc/rc.d/init.d", "etc/rcS.d", "var/lock/subsys", "proc/1", "run", "bin", "tmp"):
                (d / x).mkdir(parents=True)
            (d / "etc/rc.d/rc.sysinit").write_text("")
            if release:
                (d / "etc/pclinuxos-release").write_text("")
            (d / "proc/1/comm").write_text("init\n")
            (d / "proc/uptime").write_text("40.00 70.00\n")
            (d / "busy").write_text(str(busy))
            for n in self.LINKS:
                t = d / "etc/rc.d" / ("rc.local" if n == "S99rc-local" else f"init.d/{n[3:]}")
                t.write_text("#!/bin/sh\n")
                t.chmod(0o755)
                (d / "etc/rc.d/rc3.d" / n).symlink_to(t)
            # (a link to nothing is no service: rc skips it)
            (d / "etc/rc.d/rc3.d/S45gone").symlink_to(d / "etc/rc.d/init.d/gone")
            for n in locks:
                (d / "var/lock/subsys" / n).write_text("")
            stubs = {
                "runlevel": f"echo {level}", "chkconfig": "exit 0",
                "pgrep": 'case " %s " in *" $2 "*) exit 0 ;; esac; exit 1' % " ".join(procs),
                "ps": f'n=$(cat {d}/busy); [ "$n" -gt 0 ] || {{ echo /sbin/mingetty tty1; exit 0; }}; echo $((n - 1)) >{d}/busy; '
                      'if [ $((n % 2)) = 0 ]; then echo "/bin/bash /etc/rc.d/rc 3"; else echo "/sbin/prcsys S /etc/rc3.d/"; fi',
                "sleep": f'u=$(cut -d. -f1 {d}/proc/uptime); echo "$((u + $1)).00 1.00" >{d}/proc/uptime'}
            for n, body in stubs.items():
                (d / "bin" / n).write_text("#!/bin/sh\n" + body + "\n")
                (d / "bin" / n).chmod(0o755)
            text = re.sub(r"(?m)^PATH=.*$", "", text)
            # (the ps patterns name the guest's paths, which the stub prints)
            text = re.sub(r"(?<![\w.])/(etc|var/lock|proc|run)/(?!rc\\\.d)", lambda m: f"{d}/{m[1]}/", text)
            r = subprocess.run(["sh", "-c", text], capture_output=True, text=True,
                               env={"PATH": f"{d}/bin:/usr/bin:/bin:/usr/sbin:/sbin", "T": "60", "TMPDIR": f"{d}/tmp", **(env or {})})
            self.assertEqual(r.returncode, 0, r.stderr)
            self.err = r.stderr
            return r.stdout.splitlines()

    SH = (TESTVM / "compare" / "boot-state.sh").read_text(encoding="utf-8")
    HT = re.search(r"^BOOTSTATE='(.*?)'$", HT1, re.M | re.S)[1]

    def test_all_up(self):
        out = self.run_script(self.SH)
        self.assertEqual(out[:2], ["init rc.d-chkconfig", "state running"])
        self.assertEqual(out[2:], [f"service {n} up" for n in sorted("avahi-daemon cups-browsed crond irqbalance messagebus network rc-local rsyslog sshd ufw".split())])
        self.assertEqual(self.run_script(self.HT), ["rc.d-chkconfig runlevel 3"])
        self.assertEqual(self.err, "")

    def test_down_services(self):
        locks, procs = [x for x in self.LOCKS if x not in ("ufw", "local")], [x for x in self.PROCS if x not in ("crond", "cups-browsed")]
        down = ["crond", "cups-browsed", "rc-local", "ufw"]      # crond has its lock still: the daemon is what counts
        out = self.run_script(self.SH, locks, procs)
        self.assertEqual(out[:6], ["init rc.d-chkconfig", "state degraded"] + [f"failed {n}" for n in down])
        self.assertEqual([x for x in out if x.endswith(" down")], [f"service {n} down" for n in down])
        self.assertEqual(self.run_script(self.HT, locks, procs), ["rc.d-chkconfig runlevel 3"] + [f"down {n}" for n in down])

    def test_still_starting(self):
        out = self.run_script(self.SH, busy=99)
        self.assertEqual(out[:2], ["init rc.d-chkconfig", "state starting"])
        self.assertEqual(self.run_script(self.SH, level="unknown")[:2], ["init rc.d-chkconfig", "state starting"])
        self.assertEqual(self.run_script(self.SH, busy=2)[:2], ["init rc.d-chkconfig", "state running"])
        self.assertEqual(self.run_script(self.HT, busy=5), ["rc.d-chkconfig runlevel 3"])
        self.assertEqual(self.err, "bootstate: waited 5 s for rc\n")

    def test_another_system_is_not_it(self):
        self.assertEqual(self.run_script(self.SH, release=False)[0], "init sysv-rc")
        self.assertEqual(self.run_script(self.HT, release=False), ["sysv-rc runlevel 3"])

    def test_the_two_tables_are_one(self):
        table, none = re.search(r'^RCD_DAEMONS="(.*)"$', self.SH, re.M)[1], re.search(r'^RCD_NONE="(.*)"$', self.SH, re.M)[1]
        self.assertIn(f"for p in {table}; do", self.HT)
        self.assertIn(f'case " {none} " in', self.HT)


class Ht1Boot(unittest.TestCase):
    """ht1.sh's pclos_boot_check over PCLOS_BOOT's lines."""

    K = "6.18.66-pclos1"
    UEFI = [f"initrd /boot/initrd-{K}.img 200 new", "kernel-ctime 100", f"mkrootdev -t ext4 -o defaults,ro UUID={UUID}", "root ext4 rw",
            "grub-at (,gpt3)/boot/grub2", "prefix /boot/EFI/EFI/BOOT/BOOTX64.EFI (,gpt3)/boot/grub2",
            "prefix /boot/EFI/EFI/pclinuxos/grubx64.efi (,gpt3)/boot/grub2", "cmdline x"]
    BIOS = [f"initrd /boot/initrd-{K}.img 200 new", "kernel-ctime 100", f"mkrootdev -t xfs -o defaults,rw,ro UUID={UUID}", "root xfs rw",
            "module WANT xfs", "module HAVE xfs", "grub-at (,msdos1)/grub2", "cmdline x"]
    FUNC = re.search(r"^pclos_boot_check\(\) \{.*?^\}$", HT1, re.M | re.S)[0]

    def check(self, lines, source, uefi=True, reformat=""):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / "logs").mkdir()
            (d / "logs/source-pclos-boot.txt").write_text("\n".join(source) + "\n")
            (d / "lines").write_text("\n".join(lines) + "\n")
            r = subprocess.run(["bash", "-c", f'R={d} pclos=1 uefi={int(uefi)} HT_REFORMAT="{reformat}" PCLOS_BOOT=x\n'
                                'ok() { echo "ok $*"; }; bad() { echo "BAD $*"; }; sshk() { cat "$R/lines"; }\n'
                                + self.FUNC + "\npclos_boot_check KEY\n"], capture_output=True, text=True)
            self.assertEqual(r.stderr, "")
            return r.stdout.strip()

    @staticmethod
    def old(lines):
        return [x.replace(" 200 new", " 50 old") for x in lines]

    def test_passes(self):
        out = self.check(self.UEFI, self.old(self.UEFI))
        self.assertEqual(out, "ok pclinuxos: the running kernel's image remade (newer than the restored kernel's ctime), mkrootdev -t ext4; "
                              "2 GRUB on the ESP with the prefix (,gpt3)/boot/grub2, where /boot/grub2 is")
        self.assertEqual(self.check(self.BIOS, self.old(self.BIOS), uefi=False),
                         "ok pclinuxos: the running kernel's image remade (newer than the restored kernel's ctime), mkrootdev -t xfs, xfs's module in it")

    def test_a_prefix_elsewhere(self):
        bad = [x.replace("(,gpt3)", "(,gpt2)") if "grubx64" in x else x for x in self.UEFI]
        self.assertIn("BAD pclinuxos: the restored boot: /boot/EFI/EFI/pclinuxos/grubx64.efi's prefix is (,gpt2)/boot/grub2, /boot/grub2 is at (,gpt3)/boot/grub2",
                      self.check(bad, self.old(self.UEFI)))
        self.assertIn("no GRUB with a prefix on the ESP", self.check([x for x in self.UEFI if not x.startswith("prefix ")], self.old(self.UEFI)))
        self.assertIn("no prefix in EFI/pclinuxos/grubx64.efi", self.check([x for x in self.UEFI if "grubx64" not in x], self.old(self.UEFI)))

    def test_a_printf_template_is_no_prefix(self):
        # GRUB 2.16's loaders hold the format "(%s)/" beside the real prefix (run t2h-20261209T0427-7ba7):
        # not a prefix; the real ones still count, and still fail elsewhere
        tpl = self.UEFI + ["prefix /boot/EFI/EFI/BOOT/BOOTX64.EFI (%s)/", "prefix /boot/EFI/EFI/pclinuxos/grubx64.efi (%s)/"]
        self.assertTrue(self.check(tpl, self.old(tpl)).endswith("2 GRUB on the ESP with the prefix (,gpt3)/boot/grub2, where /boot/grub2 is"))
        bad = [x.replace("(,gpt3)", "(,gpt2)") if "grubx64" in x else x for x in tpl]
        self.assertIn("grubx64.efi's prefix is (,gpt2)/boot/grub2", self.check(bad, self.old(tpl)))
        self.assertIn("no prefix in EFI/pclinuxos/grubx64.efi", self.check([x for x in tpl if not ("grubx64" in x and "%s" not in x)], self.old(tpl)))

    def test_an_image_not_remade(self):
        same = [x.replace(" 200 new", " 50 old") for x in self.UEFI]
        self.assertIn(f"/boot/initrd-{self.K}.img wasn't remade", self.check(same, same))
        self.assertIn("remade (other bytes than the source's)", self.check([x.replace(" 200 new", " 50 new") for x in self.UEFI], same))
        self.assertIn(f"no /boot/initrd-{self.K}.img", self.check([f"initrd /boot/initrd-{self.K}.img none "] + self.UEFI[1:], same))
        self.assertIn("/boot/initramfs-x.img beside it", self.check(self.UEFI + ["initramfs /boot/initramfs-x.img"], same))

    def test_the_type_and_its_module(self):
        # --reformat /=ext4 on -bios: / and mkrootdev must be ext4's
        ext4 = [x.replace("xfs", "ext4") for x in self.BIOS if not x.startswith("module")]
        src = self.old(self.BIOS)
        self.assertIn("ok pclinuxos: the running kernel's image remade", self.check(ext4, src, uefi=False, reformat="/=ext4"))
        self.assertIn("/ is ext4, not xfs", self.check(ext4, src, uefi=False))
        stale = [x.replace("-t ext4 ", "-t xfs ") for x in ext4]
        self.assertIn("the image mounts another type: mkrootdev -t xfs ", self.check(stale, src, uefi=False, reformat="/=ext4"))
        self.assertIn("xfs is a module of the kernel and isn't in /boot/initrd-", self.check([x for x in self.BIOS if "HAVE" not in x], src, uefi=False))
        self.assertIn("no mkrootdev in the image's init", self.check([x for x in self.BIOS if "mkrootdev" not in x], src, uefi=False))

    def test_other_guests_have_no_line(self):
        r = subprocess.run(["bash", "-c", "pclos=0\n" + self.FUNC + "\npclos_boot_check KEY\n"], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))


class Ht1Rescuer(unittest.TestCase):
    """pclinuxos-bios's rescuer (PC6): the UEFI rescuer's system booted by SeaBIOS on its own kernel, the
    Debian 13 rescuer's 6.12 refusing an XFS with metadir ("unknown incompatible features (0x100)")."""

    PICK = re.search(r"^RKERN=0\n.*?^fi$", HT1, re.M | re.S)[0]
    FUNC = re.search(r"^rescuer_kernel\(\) \{.*?^\}$", HT1, re.M | re.S)[0]

    def pick(self, guest, variant="", img="", phases="source backup rebuild verify", have=True):
        with tempfile.TemporaryDirectory() as d:
            u = Path(d) / "rescuer-uefi.qcow2"
            if have:
                u.write_text("")
            r = subprocess.run(["bash", "-c", f"G={guest} VARIANT={variant} HT_RESCUER_IMG={img} PHASES=({phases}) W=/w\n"
                                f"RESCUER=debian13 RESCUER_IMG=/r/rescuer.qcow2 RESCUER_UEFI_IMG={u} rkey=k\n" + self.PICK
                                + '\necho "$RKERN $RESCUER ${RESCUER_IMG##*/} $rkey"'], capture_output=True, text=True)
            return r.returncode, r.stdout.strip()

    def test_which_guests(self):
        own = (0, "0 debian13 rescuer.qcow2 k")
        for v in ("", "reformat-ext4"):
            self.assertEqual(self.pick("pclinuxos-bios", v), (0, "1 ubuntu26-uefi rescuer-uefi.qcow2 /w/vms/ubuntu26-uefi/id_ed25519"))
        self.assertEqual(self.pick("debian13"), own)
        self.assertEqual(self.pick("pclinuxos"), own)          # (UEFI: the selection before it)
        self.assertEqual(self.pick("pclinuxos-bios", "img"), own)
        self.assertEqual(self.pick("pclinuxos-bios", "bs2"), own)
        self.assertEqual(self.pick("pclinuxos-bios", img="/x/mine.qcow2"), own)
        # without the image: a run with a rebuild refuses, a source phase doesn't
        self.assertEqual(self.pick("pclinuxos-bios", have=False), (2, ""))
        self.assertEqual(self.pick("pclinuxos-bios", phases="source", have=False)[0], 0)

    def kernel(self, root="/dev/disk/by-uuid/AB-CD", mounts=True, initrd=True, umounts=True):
        """(exit status, RKARGS' words, what was unmounted) over a stand-in vm-mount."""
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            for x in ("T", "R/logs", "tree/boot", "tree/etc"):
                (d / x).mkdir(parents=True)
            (d / "tree/etc/fstab").write_text(f"# / was on vda2\n{root} / ext4 defaults 0 1\nUUID=EF /boot/efi vfat defaults 0 1\n")
            (d / "tree/boot/vmlinuz-7").write_text("kernel")
            (d / "tree/boot/vmlinuz").symlink_to("vmlinuz-7")
            if initrd:
                (d / "tree/boot/initrd.img").write_text("initrd")
            for n, t in (("vm-mount", f'[ "$1" = --ro ] && {"ln -sfn" if mounts else "false"} {d}/tree "$3"'),
                         ("vm-umount", f'echo "$1" >>{d}/umounted; rm -f "$1"; exit {0 if umounts else 1}')):
                (d / "T" / n).write_text(f"#!/bin/sh\n{t}\n")
                (d / "T" / n).chmod(0o755)
            r = subprocess.run(["bash", "-c", f"R={d}/R T={d}/T DST_MP={d}/mp\n" + self.FUNC
                                + '\nrescuer_kernel; rc=$?; [ $rc = 0 ] && cat "$R/rescuer-vmlinuz" "$R/rescuer-initrd" && echo && printf "%s\\n" "${RKARGS[@]}"; exit $rc'],
                               capture_output=True, text=True)
            um = (d / "umounted").read_text() if (d / "umounted").exists() else ""
            return r.returncode, r.stdout.replace(str(d), "D"), um.replace(str(d), "D")

    def test_its_kernel_and_root(self):
        want = ("kernelinitrd\n-kernel\nD/R/rescuer-vmlinuz\n-initrd\nD/R/rescuer-initrd\n-append\n"
                "root=UUID=AB-CD ro console=tty0 console=ttyS0,115200n8\n")
        self.assertEqual(self.kernel(), (0, want, "D/mp\n"))
        self.assertEqual(self.kernel(root="UUID=AB-CD"), (0, want, "D/mp\n"))

    def test_what_fails(self):
        self.assertEqual(self.kernel(mounts=False), (1, "", ""))
        self.assertEqual(self.kernel(initrd=False), (1, "", "D/mp\n"))
        self.assertEqual(self.kernel(root="/dev/vda2"), (1, "", "D/mp\n"))
        self.assertEqual(self.kernel(umounts=False), (1, "", "D/mp\n"))


class Registered(unittest.TestCase):
    def test_the_stic_directories_are_the_same(self):
        a, b = TESTVM / "stictest1" / "pclinuxos", TESTVM / "stictest1" / "pclinuxos-bios"
        names = sorted(p.name for p in a.iterdir() if p.name != "__pycache__")
        self.assertEqual(names, ["check.sh", "fatattr.py", "inner.sh", "judge.py", "nracl.py"])
        self.assertEqual(sorted(p.name for p in b.iterdir() if p.name != "__pycache__"), names)
        for n in names:
            self.assertEqual((a / n).read_bytes(), (b / n).read_bytes(), n)
            self.assertEqual((a / n).stat().st_mode, (b / n).stat().st_mode, n)

    def test_the_stic_limits_are_judge_pys(self):
        limits = json.loads((TESTVM / "test2" / "stic" / "limits.json").read_text(encoding="utf-8"))
        for g, layout in (("pclinuxos", "ext4 1 0"), ("pclinuxos-bios", "xfs 0 1")):
            with tempfile.TemporaryDirectory() as d:
                for n in ("judge.py",):
                    (Path(d) / n).write_bytes((TESTVM / "stictest1" / g / n).read_bytes())
                (Path(d) / "fsmeta.py").write_bytes((TESTVM / "compare" / "fsmeta.py").read_bytes())
                (Path(d) / "layout").write_text(layout + "\n")
                r = subprocess.run([sys.executable, "-B", f"{d}/judge.py", d], capture_output=True, text=True)
            self.assertEqual(r.stderr, "", g)
            got = dict(x[len("LIMIT "):].split(": ", 1) for x in r.stdout.splitlines() if x.startswith("LIMIT "))
            self.assertEqual(got, limits[g], g)
            # (no record: every other need FAILs, and the judge says so)
            self.assertIn("FAIL check ran: no source record (src0.json)", r.stdout)
            self.assertNotIn("PASS Whole", r.stdout)

    def test_the_guest_spec(self):
        for g, fw in (("pclinuxos", "uefi"), ("pclinuxos-bios", "bios")):
            e = SPEC[g]
            self.assertEqual(e["checks"], {"pm": "dnf-pclos", "rules": {"source": "S-dnf-pclos", "loader": "L-grub", "kernel": "K-pclos",
                                                                       "boot": "B-lin", "mounts": "M-lin"}, "fw": fw, "established": False})
            for x in ("testvm/make-bootstrap.sh", "testvm/bootstrap/**", "testvm/pclinuxos/**", "testvm/update/in-guest.sh#Linux.pclos",
                      "testvm/compare/boot-state.sh"):
                self.assertIn(x, e["harness"])
            self.assertEqual(e["judge"], ["entry:testvm/test2/guest/known-lines.json#dnf-pclos"])


if __name__ == "__main__":
    unittest.main()
