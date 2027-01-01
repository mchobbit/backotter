"""testvm/backotter-get-check.sh's guest part, with no guest (docs/design/distribution.md, "Built (DI4)").

Beside it are a stand-in vm-lib.sh, which keeps each step's script and runs none, and a stand-in ssh.
So this proves only that the driver goes through its steps for each kind of guest, and that sh can
read them.  Linux: the script uses ss.  A stand-in uname says which architecture the host has.
And make-test-release.sh's words, as far as they are read before it starts anything.
"""

import os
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
        for d in ("testvm", "bin", "tmp", "rel/stranger", "rel/0.9.1", "rel/0.10.0"):
            os.makedirs(os.path.join(self.t, d))
        shutil.copy(os.path.join(TESTVM, "backotter-get-check.sh"), os.path.join(self.t, "testvm"))
        server = 'import sys, time\nopen(sys.argv[-1] if "--log" in sys.argv else "x", "w").write("%s")\nprint(4321, flush=True)\ntime.sleep(60)\n'
        for p, text in (("testvm/vm-lib.sh", VM_LIB), ("testvm/release-server.py", server % "".join(f"/backotter-live-linux-0.10.0-{a}.img bytes=2- 206 1\\n" for a in ("amd64", "arm64"))),
                        ("bin/ssh", SSH), ("bin/uname", UNAME), ("bin/sleep", "#!/bin/sh\n"), ("bin/qemu-img", "#!/bin/sh\n"),
                        ("rel/latest.json", ""), ("rel/stranger/latest.json.minisig", ""), ("rel/0.9.1/sh", ""), ("rel/0.10.0/sh", "")):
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
                    self.assertIn(f"V1=0.9.1 V2=0.10.0 ARCH={arch} KIND={kind} BASE=http://10.0.2.2:4321 ", f.readline())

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


class MakeTestRelease(unittest.TestCase):
    def test_usage(self):
        for args, say in ((["OUT"], "usage:"), (["--arm64"], "--arm64 HOST"), (["--arm64", "-oProxyCommand=x", "OUT", "0.9.1"], "--arm64 HOST"),
                          (["--arm64", "m@host; ls", "OUT", "0.9.1"], "--arm64 HOST"), (["--arm64", "m@host", "OUT"], "usage:"),
                          (["--image"], "--image FILE"), (["--image", "/nowhere.img", "OUT", "0.9.1"], "not '/nowhere.img'"),
                          (["--image", TESTVM, "OUT", "0.9.1"], "--image FILE"), (["--image", __file__, "OUT"], "usage:"),
                          (["--image", __file__, "--arm64", "x", "OUT", "0.9.1"], "--arm64 HOST"), (["--images", __file__, "OUT", "0.9.1"], "unknown: --images")):
            r = subprocess.run(["bash", os.path.join(TESTVM, "make-test-release.sh"), *args], capture_output=True, text=True)
            self.assertEqual((r.returncode, say in r.stderr), (2, True), (args, r.stderr))


if __name__ == "__main__":
    unittest.main()
