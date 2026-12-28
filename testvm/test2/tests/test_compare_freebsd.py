"""compare/compare-freebsd.sh, run whole with ssh, scp, qemu-img, ss and vm-run stubs: no VM, no host.
A stub VM is a process that ends when it is told to power off."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import shtools  # noqa: E402

TESTVM = os.path.dirname(os.path.dirname(HERE))
BASH = shtools.bash(4, 4)

# vm-run: up until its port is told to power off (a file), or for good (stuck); TERM ends it, as it does vm-run.
VM_RUN = """#!/usr/bin/env bash
echo "$SSH_PORT $$ $*" >> "$STUB/vms"
trap 'echo "$SSH_PORT term" >> "$STUB/vms"; exit 0' TERM
until [[ -e $STUB/off-$SSH_PORT && ! -e $STUB/stuck-$SSH_PORT ]]; do /bin/sleep 0.05; done
echo "$SSH_PORT off" >> "$STUB/vms"
"""
# ssh: "PORT COMMAND" logged.  A script on stdin is kept and run by this machine's sh (it only reads); CUT is
# a connection that ends early.
SSH = """#!/usr/bin/env bash
while (($#)); do case $1 in -p) port=$2; shift 2 ;; -i|-o) shift 2 ;; -*) shift ;; *) shift; break ;; esac; done
echo "$port $*" >> "$STUB/ssh"
[[ ! -e $STUB/mute-$port ]] || exit 255
case "$*" in
*poweroff*) touch "$STUB/off-$port" ;;
*"/bin/sh -s"*) cat > "$STUB/script"; [[ ! -e $STUB/cut ]] || { echo "ssh: OK"; exit 255; }; sh -s < "$STUB/script" ;;
esac
"""
STUBS = {
    "ssh": SSH,
    "scp": '#!/usr/bin/env bash\necho "$*" >> "$STUB/scp"\n[[ $* != *" ." ]] || mkdir -p results\n',
    "qemu-img": '#!/usr/bin/env bash\necho "$*" >> "$STUB/qemu-img"\n',
    "ss": "#!/usr/bin/env bash\necho LISTEN\n",            # no process shown: vm_owns_port can't tell, and says yes
    "sleep": "#!/usr/bin/env bash\nexec /bin/sleep 0.02\n",
    "uname": "#!/usr/bin/env bash\necho MidnightBSD\n",
    "midnightbsd-version": "#!/usr/bin/env bash\necho 4.1.0\n",
}


@unittest.skipUnless(BASH and sys.platform.startswith("linux"), "needs Linux and bash 4.4")
class CompareFreebsd(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="cmp-freebsd-")
        self.addCleanup(shutil.rmtree, self.t)
        self.stub, self.work, copy = (os.path.join(self.t, d) for d in ("stub", "work", "wt/testvm"))
        for d in (self.stub, self.work, os.path.join(copy, "compare"), os.path.join(self.t, "bin")):
            os.makedirs(d)
        self.script = os.path.join(copy, "compare", "compare-freebsd.sh")
        shutil.copy(os.path.join(TESTVM, "compare", "compare-freebsd.sh"), self.script)
        shutil.copytree(os.path.join(TESTVM, "compare", "freebsd"), os.path.join(copy, "compare", "freebsd"))
        shutil.copy(os.path.join(TESTVM, "vm-lib.sh"), copy)
        self.exe(os.path.join(copy, "vm-run"), VM_RUN)
        for name, text in STUBS.items():
            self.exe(os.path.join(self.t, "bin", name), text)
        self.restic = os.path.join(self.t, "restic-bko")
        self.exe(self.restic, "")
        self.guest(os.path.join(self.work, "vms", "freebsd15-ufs"), "freebsd15.qcow2")
        self.dir = os.path.join(self.t, "elsewhere", "midnightbsd41-zfs")
        self.guest(self.dir, "midnightbsd41.qcow2")

    def exe(self, path, text):
        with open(path, "w") as f:
            f.write(text)
        os.chmod(path, 0o755)

    def guest(self, d, image):
        os.makedirs(d)
        for n in (image, "id_ed25519"):
            open(os.path.join(d, n), "w").close()

    def flag(self, name):
        open(os.path.join(self.stub, name), "w").close()

    def read(self, *name):
        with open(os.path.join(*name)) as f:
            return f.read()

    def run_it(self, guest="midnightbsd41-zfs", **env):
        e = {"PATH": os.path.join(self.t, "bin") + os.pathsep + os.environ["PATH"], "HOME": self.t, "STUB": self.stub,
             "BKO_WORK": self.work, "GUEST_DIR": self.dir, "RESTIC_BKO_FREEBSD": self.restic, **env}
        return subprocess.run([BASH, self.script, guest], env={k: v for k, v in e.items() if v is not None},
                              capture_output=True, text=True, timeout=60)

    def test_a_run(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        # The rescuer is BKO_WORK's, the guest GUEST_DIR's, and the results BKO_WORK's.
        vms = self.read(self.stub, "vms").splitlines()
        self.assertIn(self.work + "/vms/freebsd15-ufs/freebsd15.qcow2", vms[0])
        self.assertIn(self.dir + "/midnightbsd41.qcow2", self.read(self.stub, "qemu-img"))
        out = self.read(self.work, "compare-freebsd", "midnightbsd41-zfs", "boot-check.txt")
        self.assertEqual(out.splitlines()[:2], ["ssh: OK", "4.1.0"])
        self.assertEqual(out.splitlines()[-1], "-- end of the check")
        self.assertFalse(os.path.exists(os.path.join(self.t, "wt", "compare-freebsd")))
        # Both VMs powered off by their own command, none stopped by a signal.
        self.assertEqual([v for v in vms if v.endswith((" off", " term"))], ["2270 off", "2271 off"])

    def test_no_command_line_needs_root_s_shell_to_be_sh(self):
        """tcsh (MidnightBSD's root) gets nothing of sh's syntax but in /bin/sh -c's quotes: the check on stdin."""
        self.run_it()
        cmds = [ln.split(" ", 1) for ln in self.read(self.stub, "ssh").splitlines()]
        boot = [c for p, c in cmds if p == "2271"]
        self.assertEqual(boot[:2], ["true", "/bin/sh -c '/bin/sh -s'"])
        self.assertRegex(boot[2], r"\A/bin/sh -c '/sbin/poweroff \|\| ")
        self.assertEqual(len(boot), 3)
        for _, c in cmds:
            self.assertRegex(c, r"\A(true|sh /root/rescue\.sh /root/\S+ /root/\S+|/bin/sh -c '.*')\Z")
        script = self.read(self.stub, "script")
        self.assertIn('if [ "$(uname)" = MidnightBSD ]', script)
        self.assertIn('awk "{print \\$5, \\$9}"', script)
        self.assertNotIn("shutdown", script)

    def test_a_check_cut_short_fails(self):
        self.flag("cut")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("ssh: OK", r.stdout)
        self.assertIn("check didn't run to its end", r.stderr)
        self.assertIn("2271 off", self.read(self.stub, "vms"))     # shut down all the same

    def test_a_system_that_never_answers_fails(self):
        self.flag("mute-2271")
        # wait_ssh's 640 s, made short in the copy
        text = self.read(self.script)
        self.assertEqual(text.count("< 640"), 1)
        self.exe(self.script, text.replace("< 640", "< 1"))
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("ssh: no answer from the restored system", r.stdout)
        self.assertIn("2271 term", self.read(self.stub, "vms"))

    def test_a_vm_that_does_not_power_off_is_stopped(self):
        self.flag("stuck-2271")
        other = subprocess.Popen(["/bin/sleep", "60"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        vms = self.read(self.stub, "vms").splitlines()
        self.assertEqual([v for v in vms if v.endswith((" off", " term"))], ["2270 off", "2271 term"])
        for v in vms:
            if v.split()[1].isdigit():
                self.assertRaises(ProcessLookupError, os.kill, int(v.split()[1]), 0)
        self.assertIsNone(other.poll())

    def test_what_it_refuses(self):
        for want, guest, env in (
                ("an absolute path to a folder named midnightbsd41\n", "midnightbsd41", {}),
                ("an absolute path to a folder named midnightbsd41-zfs\n", "midnightbsd41-zfs", {"GUEST_DIR": "elsewhere/midnightbsd41-zfs"}),
                ("no disk image in " + self.work + "/vms/freebsd15\n", "freebsd15", {"GUEST_DIR": None}),
                ("no rescuer image in " + self.t + "/wt/vms/freebsd15-ufs", "midnightbsd41-zfs", {"BKO_WORK": None}),
                ("BKO_WORK=work: an absolute path\n", "midnightbsd41-zfs", {"BKO_WORK": "work"}),
                ("no FreeBSD build of restic", "midnightbsd41-zfs", {"RESTIC_BKO_FREEBSD": None})):
            r = self.run_it(guest, **env)
            self.assertEqual(r.returncode, 1, want)
            self.assertIn(want, r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.stub, "vms")))


if __name__ == "__main__":
    unittest.main()
