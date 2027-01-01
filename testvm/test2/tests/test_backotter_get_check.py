"""testvm/backotter-get-check.sh's guest part, and testvm/release-check.sh, with no guest (docs/design/distribution.md, "Built (DI4)" and "Built (DI6)").

Beside it are a stand-in vm-lib.sh, which keeps each step's script and runs none, and a stand-in ssh.
So this proves only that the driver goes through its steps for each kind of guest, and that sh can
read them.  Linux: the script uses ss.  A stand-in uname says which architecture the host has.
And make-test-release.sh's words, as far as they are read before it starts anything.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

TESTVM = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
VM_LIB = """seq=0
vm_boot() {
    VM_KEY=key VM_PORT=$2; echo "$* key=${VM_CONSOLE_KEY:-}" >"$STEPS/boot"
    case $* in *monitor*) mkdir -p "$3"; echo "Slot 0 opened" >"$3/serial.log"; until [ -s "$STEPS/keys" ]; do /bin/sleep 0.1; done ;; esac
}
vm_halt() { :; }
vm_put() { cp "$1" "$STEPS/lib"; }
vm_ssh() {
    case $1 in "cat >/root/get-step.sh"*) seq=$((seq + 1)); cat >"$STEPS/$(printf %02d $seq)"; echo "$1" >>"$STEPS/env" ;; esac
    case ${FAIL:-}:$seq in ?*:3) echo "the reason"; return 7 ;; esac
}
"""
SSH = ('#!/bin/sh\nin=$(cat)\necho "$*" >>"$STEPS/typed"\nprintf "%s\\n" "$SAYS"\n'
       'case $in in *"$(printf "\\003")"*) exit "${CUT:-130}" ;; esac\n')
UNAME = '#!/bin/sh\n[ "$1" = -m ] && echo "${MACHINE:-x86_64}" || echo testhost\n'
SAYS = "BackOtter: not installed. You are root in this shell. As root: installing BackOtter a .rpm package the plain programs Nothing was changed."


@unittest.skipUnless(sys.platform == "linux" and shutil.which("ss"), "needs Linux")
class GuestPart(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="bko-get-check.")
        self.addCleanup(shutil.rmtree, self.t)
        for d in ("testvm", "bin", "tmp", "rel/stranger", "rel/0.9.1", "rel/0.10.0", "rel/site/release/0.10.0"):
            os.makedirs(os.path.join(self.t, d))
        shutil.copy(os.path.join(TESTVM, "backotter-get-check.sh"), os.path.join(self.t, "testvm"))
        server = 'import sys, time\nopen(sys.argv[-1] if "--log" in sys.argv else "x", "w").write("%s")\nprint(4321, flush=True)\ntime.sleep(60)\n'
        for p, text in (("testvm/vm-lib.sh", VM_LIB), ("testvm/release-server.py", server % "".join(f"/backotter-live-linux-0.10.0-{a}.img bytes=2- 206 1\\n" for a in ("amd64", "arm64"))),
                        ("bin/ssh", SSH), ("bin/uname", UNAME), ("bin/sleep", "#!/bin/sh\n"), ("bin/qemu-img", "#!/bin/sh\n"),
                        ("rel/site/release/latest.json", ""), ("rel/stranger/latest.json.minisig", ""), ("rel/0.9.1/sh", ""), ("rel/0.10.0/sh", ""),
                        ("rel/site/release/0.10.0/sh", ""), *((f"rel/site/release/0.10.0/backotter-live-linux-0.10.0-{a}.img", "") for a in ("amd64", "arm64"))):
            with open(os.path.join(self.t, p), "w") as f:
                f.write(text)
            if p.startswith("bin/"):
                os.chmod(os.path.join(self.t, p), 0o755)

    def check(self, guest, **env):
        steps, work = os.path.join(self.t, "steps-" + guest), os.path.join(self.t, "work")
        os.makedirs(steps)
        os.makedirs(os.path.join(work, "vms", "debian13"), exist_ok=True)
        if guest != "nothere":
            os.makedirs(os.path.join(work, "vms", guest), exist_ok=True)
        r = subprocess.run(["bash", os.path.join(self.t, "testvm", "backotter-get-check.sh"), "t-" + guest, guest, os.path.join(self.t, "rel")],
                           env={**os.environ, "BKO_WORK": work, "TMPDIR": os.path.join(self.t, "tmp"), "STEPS": steps, "SAYS": SAYS,
                                "PATH": os.path.join(self.t, "bin") + os.pathsep + os.environ["PATH"], **env},
                           capture_output=True, text=True, timeout=120)
        self.assertEqual(os.listdir(os.path.join(self.t, "tmp")), [], "scratch left")
        for n in os.listdir(steps):
            if n not in ("env", "typed", "boot", "keys"):
                self.assertEqual(subprocess.run(["sh", "-n", os.path.join(steps, n)], capture_output=True, text=True).stderr, "", n)
        return r, steps

    def test_each_kind_of_guest(self):
        for guest, kind, steps in (("debian13-arm64", "deb", 18), ("fedora44-arm64", "rpm", 18), ("debian13", "deb", 18), ("ubuntu26-uefi", "deb", 20), ("fedora44", "rpm", 18), ("alpine325", "tar", 17),
                                   ("nixos2605", "try", 4), ("proxmox9", "tar", 2), ("tumbleweed", "rpm", 3), ("pclinuxos", "rpm", 3)):
            with self.subTest(guest=guest):
                arch, machine = ("arm64", "aarch64") if guest.endswith("-arm64") else ("amd64", "x86_64")
                r, at = self.check(guest, MACHINE=machine)
                self.assertEqual((r.returncode, r.stdout.splitlines()[-1], r.stderr), (0, "RESULT: PASS", ""), r.stdout)
                self.assertEqual(len([n for n in os.listdir(at) if n.isdigit()]), steps, r.stdout)
                with open(os.path.join(at, "env")) as f:
                    self.assertIn(f"V1=0.9.1 V2=0.10.0 ARCH={arch} KIND={kind} BASE=http://10.0.2.2:4321/release ", f.readline())

    def test_a_disk_passphrase_is_typed(self):
        os.makedirs(os.path.join(self.t, "testvm", "omarchy"))
        with open(os.path.join(self.t, "testvm", "omarchy", "type-luks-passphrase.py"), "w") as f:
            f.write("import os, sys, time\nopen(os.environ['STEPS'] + '/keys', 'w').write(' '.join(sys.argv[2:]))\ntime.sleep(60)\n")
        for guest, keys in (("deepin25", "25 55 "), ("openmamba", "20 40 ")):
            with self.subTest(guest=guest):
                key = os.path.join(self.t, "work", "vms", guest, "luks-passphrase")
                os.makedirs(os.path.dirname(key))
                open(key, "w").close()
                r, at = self.check(guest)
                self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
                self.assertIn("boots, its disk passphrase typed", r.stdout)
                with open(os.path.join(at, "keys")) as f:
                    self.assertTrue(f.read().startswith(f"{key} {keys}"))
                with open(os.path.join(at, "boot")) as f:
                    self.assertRegex(f.read(), "--qemu-options .*/monitor.opt" + (f" key={key}" if guest == "openmamba" else " key=$"))

    def test_a_step_that_fails_ends_it(self):
        r, _ = self.check("debian13", FAIL="1")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("exit 7: the reason", r.stdout)
        self.assertIn("RESULT: FAIL (1;", r.stdout.splitlines()[-1])

    def test_an_install_that_no_ctrl_c_met_is_no_proof(self):
        r, _ = self.check("debian13", CUT="0")
        self.assertEqual((r.returncode, r.stdout.count("8. Ctrl-C after")), (1, 4), r.stdout)
        self.assertIn("no Ctrl-C came while it worked: not proved", r.stdout)

    def test_usage(self):
        for guest, say in (("freebsd15", "no proof on freebsd15"), ("qubes43", "no proof on qubes43"), ("nothere", "no proof on nothere"),
                           ("debian13-arm64", "no proof on debian13-arm64 on amd64")):
            r, _ = self.check(guest)
            self.assertEqual((r.returncode, say in r.stderr), (2, True), r.stderr)
        r, _ = self.check("fedora44", MACHINE="aarch64")    # (an arm64 host runs arm64 guests alone)
        self.assertEqual((r.returncode, "no proof on fedora44 on arm64" in r.stderr), (2, True), r.stderr)
        os.remove(os.path.join(self.t, "rel/site/release/0.10.0/backotter-live-linux-0.10.0-arm64.img"))    # (as make-test-release.sh --arm64 leaves it)
        for guest in ("host", "fedora44-arm64"):
            r, _ = self.check(guest, MACHINE="aarch64")
            self.assertEqual((r.returncode, "has no rescue image for arm64, which this check needs" in r.stderr), (2, True), r.stderr)


@unittest.skipUnless(sys.platform == "linux" and shutil.which("ss") and shutil.which("gpg"), "needs Linux and gpg")
class ReleaseCheck(unittest.TestCase):
    """A guest that says yes to everything and does nothing: no case may pass."""

    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="bko-release-check.")
        self.addCleanup(shutil.rmtree, self.t)
        for d in ("testvm", "bin", "tmp", "docs/design", "stick", "rel/stranger"):
            os.makedirs(os.path.join(self.t, d))
        for f in ("testvm/release-check.sh", "testvm/release-server.py", "docs/design/distribution.md", "stick/backotter.sources", "stick/backotter.repo"):
            shutil.copy(os.path.join(os.path.dirname(TESTVM), f), os.path.join(self.t, f))
        keys = []
        home = os.path.join(self.t, "gpg")
        os.mkdir(home, 0o700)
        gpg = ["gpg", "--homedir", home, "--batch", "--passphrase", ""]
        for who in ("old@test.invalid", "new@test.invalid"):
            subprocess.run([*gpg, "--quick-generate-key", who, "ed25519", "sign", "never"], check=True, capture_output=True)
            keys.append(subprocess.run([*gpg, "--armor", "--export", who], check=True, capture_output=True, text=True).stdout)
        subprocess.run(["gpgconf", "--homedir", home, "--kill", "all"], check=True)
        old, new = keys
        files = {"bin/ssh": "#!/bin/sh\ncat >/dev/null\n", "bin/uname": UNAME, "bin/sleep": "#!/bin/sh\n", "rel/stranger/InRelease": "", "rel/stranger/latest.json.minisig": "", "rel/stranger/repomd-x86_64.xml.asc": "",
                 "testvm/vm-lib.sh": VM_LIB.replace("get-step", "rc-step").replace("FAIL:", "NONE:")}
        for n, (v, key) in enumerate((("0.9.1", old), ("0.9.2", old), ("0.9.3", new + old), ("0.9.4", new))):
            d, r = f"rel/{v}", f"rel/{v}/release/{v}"
            inner = f"{d}/deb/dists/stable/main/binary-amd64"
            files.update({f"{d}/sh": "", f"{d}/key/backotter-packages.asc": key, f"{d}/release/latest.json": f'"number": {n + 1}', f"{d}/release/latest.json.minisig": "", f"{r}/sh": "",
                          f"{d}/deb/dists/stable/InRelease": "Label: BackOtter\n", f"{inner}/Packages": "text", f"{inner}/by-hash/SHA256/1": "text", f"{d}/rpm/x86_64/repodata/repomd.xml": "<revision>1",
                          f"{d}/rpm/x86_64/repodata/repomd.xml.asc": "", f"{d}/rpm/x86_64/repodata/1-primary.xml": "text", f"{r}/backotter-live-linux-{v}-amd64.img": "image"})
            for name, at in ((f"backotter_{v}_amd64.deb", "deb/pool"), (f"backotter-{v}-1.x86_64.rpm", "rpm/x86_64")):
                files.update({f"{d}/{at}/{name}": "package", f"{r}/{name}": "package"})
            for f in ("deb/backotter.sources", "rpm/backotter.repo"):
                with open(os.path.join(self.t, "stick", os.path.basename(f))) as s:
                    files[f"{d}/{f}"] = s.read()
        for p, text in files.items():
            p = os.path.join(self.t, p)
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w") as f:
                f.write(text)
            os.chmod(p, 0o755 if "/bin/" in p else 0o644)
        os.symlink("0.9.4", os.path.join(self.t, "rel", "site"))

    def check(self, guest, *cases, script="release-check.sh", **env):
        steps, work = os.path.join(self.t, "steps-" + guest), os.path.join(self.t, "work")
        os.makedirs(steps, exist_ok=True)
        os.makedirs(os.path.join(work, "vms", guest), exist_ok=True)
        return subprocess.run(["bash", os.path.join(self.t, "testvm", script), f"{script}-{guest}", guest, os.path.join(self.t, "rel"), *cases],
                              env={**os.environ, "BKO_WORK": work, "TMPDIR": os.path.join(self.t, "tmp"), "STEPS": steps, "PATH": os.path.join(self.t, "bin") + os.pathsep + os.environ["PATH"], "MACHINE": "x86_64", **env},
                              capture_output=True, text=True, timeout=300), steps

    GUESTS = (("debian13", 20), ("debian12", 14), ("mint22", 3), ("fedora44", 23), ("ultramarine45", 23), ("rocky10", 22), ("leap16", 22), ("tumbleweed", 17))

    def test_no_case_passes_by_itself(self):
        os.mkdir(os.path.join(self.t, "rel", "thief"))
        for guest, cases in self.GUESTS:
            with self.subTest(guest=guest):
                r, _ = self.check(guest)
                lines = r.stdout.splitlines()
                self.assertEqual((r.returncode, r.stderr, sum(x.startswith("FAIL  ") for x in lines), sum(x.startswith("ok ") for x in lines)), (1, "", cases, 1), r.stdout)
                self.assertEqual(os.listdir(os.path.join(self.t, "tmp")), [], "scratch left")

    def test_each_step_can_be_read(self):
        """The same, with the looks at the server's log left out: so each case goes on to its end."""
        os.mkdir(os.path.join(self.t, "rel", "thief"))
        with open(os.path.join(self.t, "testvm", "release-check.sh")) as f, open(os.path.join(self.t, "testvm", "blind.sh"), "w") as to:
            text, n = re.subn(r"(?m)^(?=for CASE in )", "asked() { :; }; not_asked() { :; }; typed_said() { :; }\n", f.read())
            self.assertEqual(n, 1)
            to.write(text)
        for guest, cases in self.GUESTS:
            with self.subTest(guest=guest):
                r, steps = self.check(guest, script="blind.sh")
                self.assertEqual((r.returncode, r.stderr, r.stdout.count("\nok ")), (0, "", cases + 1), r.stdout)
                for n in os.listdir(steps):
                    if n.isdigit() or n == "lib":
                        self.assertEqual(subprocess.run(["sh", "-n", os.path.join(steps, n)], capture_output=True, text=True).stderr, "", n)

    def test_another_machine_is_refused(self):
        r, steps = self.check("debian13", MACHINE="aarch64")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (2, "", "release-check: this host is aarch64, not x86_64\n"))
        self.assertEqual(os.listdir(steps), [])

    def words(self, said, log=""):
        """Which of the library's judgements hold, when the package manager said that."""
        with open(os.path.join(self.t, "testvm", "release-check.sh")) as f:
            lib = re.findall(r"(?m)^(?:ours_bad|good|complains|skipped|fail)\(\) \{ .*\}$", f.read().split("cat <<'EOL'\n", 1)[1])
        self.assertEqual(len(lib), 5)
        for name, text in (("said", said), ("log", log)):
            with open(os.path.join(self.t, name), "w") as f:
                f.write(text + "\n")
        return [w for w in ("good", "complains", "skipped") if subprocess.run(
            ["sh", "-c", "\n".join([*lib, w])], env={**os.environ, "S": self.t, "DNF5LOG": os.path.join(self.t, "log"), "RC": "0"}, capture_output=True).returncode == 0]

    def test_words_about_our_source(self):
        for said in ("  backotter dmidecode libgpg-error0 libgpgme11", "(10/97) Installing: libgpg-error0-1.58-160100.3.1.x86_64 [..done]", "Nothing to do."):
            self.assertEqual(self.words(said), ["good"], said)
        for said in (">>> repomd.xml GPG signature verification error: Signing key not found", "Repository 'BackOtter' is invalid. libgpg-error0: error", "W: http://10.0.2.2:1/live: not signed"):
            self.assertEqual(self.words(said), ["complains"], said)
        log = 'WARNING Error loading repo "%s" (skipping due to "skip_if_unavailable=true"):'
        self.assertEqual(self.words("Nothing to do.", log % "backotter"), ["good", "skipped"])
        self.assertEqual(self.words("Nothing to do.", log % "updates"), ["good"])

    def test_a_head_request_gets_no_file(self):
        """`asked` needs the file itself; not_asked minds any request."""
        with open(os.path.join(self.t, "testvm", "release-check.sh")) as f:
            lib = re.search(r"(?ms)^asked_for\(\) \{.*?^not_asked\(\) [^\n]*$", f.read())[0]
        with open(os.path.join(self.t, "mark"), "w") as f:
            f.write("1\n")
        for line, want in (("/live/a HEAD 200 0", "no no"), ("/live/a - 200 4", "asked no"), ("/live/a bytes=2- 206 2", "asked no"), ("/live/b - 200 4", "no not_asked")):
            with open(os.path.join(self.t, "server.log"), "w") as f:
                f.write(f"/live/a - 200 4\n{line}\n")
            r = subprocess.run(["bash", "-c", 'fail() { exit 1; }\n' + lib + '\nfor w in asked not_asked; do ( $w /live/a ) && echo $w || echo no; done | xargs'],
                               env={**os.environ, "T_": self.t, "LOGS": self.t}, capture_output=True, text=True)
            self.assertEqual((r.stdout.strip(), r.stderr), (want, ""), line)

    def test_usage(self):
        for guest, cases, say in (("arch", (), "no proof on arch"), ("debian13", ("a2",), "no case a2 on debian13"), ("debian13", ("l",), "--new-key"), ("debian13", ("e", "k"), "--new-key")):
            r, _ = self.check(guest, *cases)
            self.assertEqual((r.returncode, say in r.stderr), (2, True), r.stderr)


class MakeTestRelease(unittest.TestCase):
    def test_usage(self):
        for args, say in ((["OUT"], "usage:"), (["--arm64"], "--arm64 HOST"), (["--arm64", "-oProxyCommand=x", "OUT", "0.9.1"], "--arm64 HOST"),
                          (["--arm64", "m@host; ls", "OUT", "0.9.1"], "--arm64 HOST"), (["--arm64", "m@host", "OUT"], "usage:"),
                          (["--image"], "--image FILE"), (["--image", "/nowhere.img", "OUT", "0.9.1"], "not '/nowhere.img'"),
                          (["--image", TESTVM, "OUT", "0.9.1"], "--image FILE"), (["--image", __file__, "OUT"], "usage:"),
                          (["--image", __file__, "--arm64", "x", "OUT", "0.9.1"], "--arm64 HOST"), (["--images", __file__, "OUT", "0.9.1"], "unknown: --images"),
                          (["--new-key"], "--new-key V"), (["--new-key", "0.9.2", "OUT", "0.9.1", "0.9.2"], "not the last"), (["--new-key", "0.9.3", "OUT", "0.9.1", "0.9.2"], "one of the versions")):
            if "--new-key" in args and len(args) > 1 and sys.platform != "linux":
                continue    # (macOS's realpath has no -m)
            r = subprocess.run(["bash", os.path.join(TESTVM, "make-test-release.sh"), *args], capture_output=True, text=True)
            self.assertEqual((r.returncode, say in r.stderr), (2, True), (args, r.stderr))


if __name__ == "__main__":
    unittest.main()
