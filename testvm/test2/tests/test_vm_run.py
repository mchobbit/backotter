"""testvm/vm-run's machines (docs/design/arm64.md A1), with QEMU, uname, hostname, sudo, taskset and
swtpm stubbed and the firmware, sysfs and /proc paths moved into a temporary tree: the x86 machine
as before, the aarch64 one (virt, AAVMF, romfile=, tpm-tis-device, a SCSI CD, --bios and --q35
refused), the pinning to one kind of core, and the start again in the host's job_slice.

vm-run needs bash 4 or newer: under the Mac's 3.2 these are skipped (run them on a host)."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(T2)
VM_RUN = os.path.join(TESTVM, "vm-run")

sys.path.insert(0, HERE)
import shtools  # noqa: E402

# vm-run's --tpm takes GNU's realpath -m (the state file need not exist yet;
# BSD's has no -m), and its overlay GNU's mktemp --suffix: Homebrew's on a Mac.
shtools.gnu_first("realpath", "mktemp")


def bash_major():
    try:
        out = subprocess.run(["bash", "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10).stdout
        return int(out.strip() or 0)
    except (OSError, ValueError, subprocess.SubprocessError):
        return 0


STUBS = {
    # info --backing-chain: FAKE_CHAIN, else the image alone (as qemu-img: the top first)
    "qemu-img": '#!/bin/bash\nfor a; do last=$a; done\ncase $1 in info) if [[ " $* " == *" --backing-chain "* ]]; then '
                'one="[{\\"filename\\": \\"$last\\"}]"; echo "${FAKE_CHAIN:-$one}"; else echo \'{"format": "qcow2"}\'; fi ;; '
                'create) : >"$last" ;; map) echo "[]" ;; esac\n',
    "uname": '#!/bin/bash\n[[ ${1:-} == -m ]] && { echo "$FAKE_M"; exit 0; }\nexec /usr/bin/uname "$@"\n',
    "hostname": '#!/bin/bash\necho "$FAKE_HOST"\n',
    "swtpm": '#!/bin/bash\nwhile [[ $# -gt 0 ]]; do [[ $1 == --pid ]] && { sleep 30 </dev/null >/dev/null 2>&1 & '
             'echo $! >"${2#file=}"; }; shift; done\n',
    "taskset": '#!/bin/bash\necho "$1 $2" >"$W/taskset"\nshift 2\nexec "$@"\n',
    # sudo: its words to W/sudo, the scope's cgroup (unless FAKE_SCOPE_MISSES), then the job after setpriv's --
    "sudo": '#!/bin/bash\nprintf "%s\\n" "$@" >"$W/sudo"\n[[ -n ${FAKE_SCOPE_MISSES:-} ]] || '
            'echo "0::/bko.slice/run-p1.scope" >"$W/cgroup"\nwhile [[ $# -gt 0 && $1 != --reset-env ]]; do shift; done\n'
            'shift 2\nexec "$@"\n',
}
for q in ("qemu-system-x86_64", "qemu-system-aarch64"):
    STUBS[q] = f'#!/bin/bash\n{{ echo {q}; printf "%s\\n" "$@"; }} >"$W/qemu"\npwd >"$W/qemu.cwd"\n'


@unittest.skipUnless(bash_major() >= 4, "vm-run needs bash 4 or newer")
class VmRun(unittest.TestCase):
    def setUp(self):
        # realpath: on macOS /var is a link to /private/var, and the scripts see the latter.
        self.w = os.path.realpath(tempfile.mkdtemp(prefix="t2-vm-run-"))
        self.addCleanup(shutil.rmtree, self.w, True)
        w = self.w
        for d in ("stub", "fw/OVMF", "fw/AAVMF", "vm/test2/t2lib", "imgs", "ram", "sys"):
            os.makedirs(os.path.join(w, d))
        with open(VM_RUN, encoding="utf-8") as f:
            code = f.read()
        for a, b in (("/usr/share/OVMF", f"{w}/fw/OVMF"), ("/usr/share/AAVMF", f"{w}/fw/AAVMF"),
                     ("/sys/devices/system/cpu", f"{w}/sys"), ("/proc/self/status", f"{w}/status"),
                     ("/proc/self/cgroup", f"{w}/cgroup")):
            self.assertIn(a, code)
            code = code.replace(a, b)
        self.vr = os.path.join(w, "vm", "vm-run")
        with open(self.vr, "w") as f:
            f.write(code)
        os.chmod(self.vr, 0o755)
        shutil.copy(os.path.join(T2, "t2lib", "hosts.py"), os.path.join(w, "vm", "test2", "t2lib", "hosts.py"))
        with open(os.path.join(TESTVM, "hosts.json")) as f:
            self.table = json.load(f)
        self.write_table()
        for n, text in STUBS.items():
            p = os.path.join(w, "stub", n)
            with open(p, "w") as f:
                f.write(text)
            os.chmod(p, 0o755)
        for f in ("OVMF/OVMF_CODE_4M.secboot.fd", "OVMF/OVMF_VARS_4M.ms.fd", "OVMF/OVMF_CODE_4M.fd", "OVMF/OVMF_VARS_4M.fd",
                  "AAVMF/AAVMF_CODE.ms.fd", "AAVMF/AAVMF_CODE.no-secboot.fd", "AAVMF/AAVMF_VARS.fd"):
            self.put(f"fw/{f}", f + "\n")
        self.put("fw/AAVMF/AAVMF_VARS.ms.fd", "ms vars\n")
        for i in ("a.qcow2", "b.qcow2", "cd.iso"):
            self.put(f"imgs/{i}", "")
        self.cores({c: 0xd81 for c in (0, 1, 6, 7, 8, 9, 10, 11)} | {c: 0xd80 for c in (2, 3, 4, 5)})
        self.put("status", "Name:\tvm-run\nCpus_allowed_list:\t0-11\n")
        self.put("cgroup", "0::/user.slice/user-1000.slice/session-1.scope\n")

    def put(self, rel, text):
        with open(os.path.join(self.w, rel), "w") as f:
            f.write(text)

    def get(self, rel):
        p = os.path.join(self.w, rel)
        if not os.path.exists(p):
            return None
        with open(p) as f:
            return f.read()

    def cores(self, parts):
        for c, part in parts.items():
            d = os.path.join(self.w, "sys", f"cpu{c}", "regs", "identification")
            os.makedirs(d, exist_ok=True)
            with open(os.path.join(d, "midr_el1"), "w") as f:
                f.write(f"0x00000000410f{part:03x}{1:01x}\n")

    def write_table(self):
        with open(os.path.join(self.w, "vm", "hosts.json"), "w") as f:
            json.dump(self.table, f)

    def run_vm(self, *args, m="aarch64", host="nosuchhost", env=None):
        e = {k: v for k, v in os.environ.items() if k not in ("TMPDIR", "BKO_HOSTS_JSON", "BKO_VM_RUN_SLICED")}
        e.update(PATH=os.path.join(self.w, "stub") + os.pathsep + e["PATH"], W=self.w, FAKE_M=m, FAKE_HOST=host,
                 RAM_DIR=os.path.join(self.w, "ram"), TMPDIR=os.path.join(self.w, "ram"), SSH_PORT="3201", RT_RAM="0",
                 **(env or {}))
        for f in ("qemu", "taskset", "sudo"):
            if os.path.exists(os.path.join(self.w, f)):
                os.remove(os.path.join(self.w, f))
        r = subprocess.run([self.vr] + list(args), capture_output=True, text=True, env=e, cwd=os.path.join(self.w, "imgs"),
                           stdin=subprocess.DEVNULL, timeout=60)
        q = self.get("qemu")
        return r, (q.splitlines() if q is not None else None)

    def opt(self, argv, name):
        """The values after each NAME in argv."""
        return [argv[i + 1] for i, a in enumerate(argv) if a == name]

    def test_x86_as_before(self):
        img = os.path.join(self.w, "imgs", "a.qcow2")
        r, q = self.run_vm("a.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(q, ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "2048", "-drive",
                             f"file={img},format=qcow2,if=virtio", "-nic",
                             "user,ipv6=off,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:3201-:22", "-nographic",
                             "-machine", "pc"])
        r, q = self.run_vm("--uefi", "--tpm", "tpm", "a.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("q35,smm=on", self.opt(q, "-machine"))
        self.assertIn(f"if=pflash,format=raw,unit=0,readonly=on,file={self.w}/fw/OVMF/OVMF_CODE_4M.secboot.fd",
                      self.opt(q, "-drive"))
        self.assertIn("tpm-tis,tpmdev=tpm0", self.opt(q, "-device"))
        self.assertIsNone(self.get("taskset"))
        r, _ = self.run_vm("--bios", "a.qcow2", m="x86_64")
        self.assertEqual((r.returncode, r.stderr), (1, "vm-run: unknown option --bios\n"))

    def test_aarch64_machine(self):
        img = os.path.join(self.w, "imgs", "a.qcow2")
        r, q = self.run_vm("a.qcow2")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(q[0], "qemu-system-aarch64")
        self.assertEqual(q[1:9], ["-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "2048", "-drive"])
        self.assertEqual(self.opt(q, "-machine"), ["virt,gic-version=host"])
        self.assertNotIn("-nic", q)
        self.assertEqual(self.opt(q, "-netdev"), ["user,id=net0,ipv6=off,hostfwd=tcp:127.0.0.1:3201-:22"])
        self.assertEqual(self.opt(q, "-device"), ["virtio-net-pci,netdev=net0,romfile="])
        d = self.opt(q, "-drive")
        self.assertEqual(d[0], f"file={img},format=qcow2,if=virtio")
        self.assertEqual(d[1], f"if=pflash,format=raw,unit=0,readonly=on,file={self.w}/fw/AAVMF/AAVMF_CODE.no-secboot.fd")
        self.assertRegex(d[2], r"^if=pflash,format=raw,unit=1,file=.*/vars\.fd$")
        self.assertNotIn("-vga", q)
        self.assertNotIn("-boot", q)

    def test_aarch64_secure_boot_only_with_uefi(self):
        for args, code in ((["--uefi"], "AAVMF_CODE.ms.fd"), (["--uefi", "--no-secure-boot"], "AAVMF_CODE.no-secboot.fd"),
                           (["--no-secure-boot"], "AAVMF_CODE.no-secboot.fd"), ([], "AAVMF_CODE.no-secboot.fd")):
            r, q = self.run_vm(*args, "a.qcow2")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn(f"if=pflash,format=raw,unit=0,readonly=on,file={self.w}/fw/AAVMF/{code}", self.opt(q, "-drive"),
                          args)
            self.assertNotIn("smm", " ".join(q))
        r, q = self.run_vm("--uefi", "--uefi-vars", "kept.fd", "a.qcow2")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.get("imgs/kept.fd"), "ms vars\n")   # made from AAVMF_VARS.ms.fd
        self.assertIn("if=pflash,format=raw,unit=1,file=kept.fd", self.opt(q, "-drive"))

    def test_aarch64_refusals(self):
        for args, msg in ((["--bios"], "vm-run: --bios: an aarch64 host's VMs boot with UEFI (AAVMF) only: virt has no SeaBIOS"),
                          (["--q35"], "vm-run: --q35: an aarch64 host's VMs are QEMU's virt machine (UEFI), never q35"),
                          (["--uefi", "--q35"], "vm-run: --q35: an aarch64 host's VMs are QEMU's virt machine"),
                          (["--disk-ports", "5", "--disk-bus", "scsi"], "vm-run: --disk-ports needs virtio disks")):
            r, q = self.run_vm(*args, "a.qcow2")
            self.assertEqual(r.returncode, 1, args)
            self.assertIn(msg, r.stderr, args)
            self.assertIsNone(q)

    def test_aarch64_devices(self):
        r, q = self.run_vm("--tpm", "tpm", "--cdrom", "cd.iso", "--no-vga", "--nic", "e1000e", "--mac", "52:54:00:00:00:02",
                           "--disk-bus", "sata", "--disk", "b.qcow2", "--disk-ports", "-", "a.qcow2")
        self.assertEqual(r.returncode, 1)   # --disk-ports with sata
        r, q = self.run_vm("--tpm", "tpm", "--cdrom", "cd.iso", "--no-vga", "--nic", "e1000e", "--mac", "52:54:00:00:00:02",
                           "--disk-bus", "sata", "--disk", "b.qcow2", "a.qcow2")
        self.assertEqual(r.returncode, 0, r.stderr)
        dev = self.opt(q, "-device")
        self.assertIn("tpm-tis-device,tpmdev=tpm0", dev)
        self.assertIn("e1000e,netdev=net0,romfile=,mac=52:54:00:00:00:02", dev)
        self.assertIn("ich9-ahci,id=ahci0", dev)
        self.assertIn("ide-hd,drive=disk1,bus=ahci0.1", dev)
        self.assertIn("scsi-cd,drive=cd0,bus=scsicd.0,bootindex=0", dev)
        self.assertIn(f"if=none,id=cd0,file={self.w}/imgs/cd.iso,media=cdrom,readonly=on", self.opt(q, "-drive"))
        self.assertNotIn("-vga", q)
        self.assertNotIn("-boot", q)
        r, q = self.run_vm("--disk-ports", "5,-", "--disk", "b.qcow2", "a.qcow2")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("pcie-root-port,id=vmrp0,bus=pcie.0,chassis=20,addr=0x5,io-reserve=0", self.opt(q, "-device"))

    def test_pinning_to_one_kind_of_core(self):
        r, q = self.run_vm("a.qcow2")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.get("taskset"), "-c 0,1,6,7,8,9,10,11\n")
        self.assertIn("vm-run: cores of 2 kinds (MIDR parts ", r.stderr)
        self.assertIn("QEMU pinned to part 0xd81's, CPUs 0,1,6,7,8,9,10,11", r.stderr)
        for allowed in ("0-1,6-11", "2-5", "3"):   # already one kind (bko.slice's AllowedCPUs): not pinned
            self.put("status", f"Cpus_allowed_list:\t{allowed}\n")
            r, q = self.run_vm("a.qcow2")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIsNone(self.get("taskset"), allowed)
            self.assertNotIn("pinned", r.stderr)
        self.put("status", "Cpus_allowed_list:\t1-3\n")   # 1 of d81, 2 of d80: the more numerous
        r, q = self.run_vm("a.qcow2")
        self.assertEqual(self.get("taskset"), "-c 2,3\n")
        self.put("status", "Cpus_allowed_list:\t0-11\n")
        self.cores({c: 0xd81 for c in range(12)})
        r, q = self.run_vm("a.qcow2")
        self.assertIsNone(self.get("taskset"))
        r, q = self.run_vm("a.qcow2", m="x86_64")   # never on x86
        self.assertIsNone(self.get("taskset"))

    def test_guest_tpm(self):
        """--guest-tpm DIR: DIR itself beside the IMAGE a boot writes, a copy in a throwaway boot (--ram,
        --snapshot), found beside IMAGE as named; --tpm wins; no DIR, refused."""
        # swtpm records the state directory it was given, and what was in it.
        self.put("stub/swtpm", '#!/bin/bash\nwhile [[ $# -gt 0 ]]; do case $1 in --tpmstate) d=${2#dir=}; '
                 'echo "$d" >"$W/swtpm.dir"; ls "$d" >"$W/swtpm.ls"; shift ;; --pid) sleep 30 </dev/null >/dev/null 2>&1 & '
                 'echo $! >"${2#file=}"; shift ;; esac; shift; done\n')
        os.makedirs(os.path.join(self.w, "imgs", "sub", "t.tpm"))
        self.put("imgs/sub/b.qcow2", "")
        self.put("imgs/sub/t.tpm/tpm2-00.permall", "state\n")
        master = os.path.join(self.w, "imgs", "sub", "t.tpm")
        r, q = self.run_vm("--uefi", "--guest-tpm", "t.tpm", "sub/b.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.get("swtpm.dir"), master + "\n")
        self.assertIn("tpm-tis,tpmdev=tpm0", self.opt(q, "-device"))
        for throwaway in ("--ram", "--snapshot"):
            os.remove(os.path.join(self.w, "swtpm.dir"))
            r, _ = self.run_vm("--uefi", throwaway, "--guest-tpm", "t.tpm", "sub/b.qcow2", m="x86_64")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertNotEqual(self.get("swtpm.dir"), master + "\n")
            self.assertTrue(self.get("swtpm.dir").rstrip().endswith("/guest-tpm"), self.get("swtpm.dir"))
            self.assertEqual(self.get("swtpm.ls"), "tpm2-00.permall\n")
        r, _ = self.run_vm("--uefi", "--tpm", "own", "--guest-tpm", "t.tpm", "sub/b.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.get("swtpm.dir"), os.path.join(self.w, "imgs", "own") + "\n")
        r, _ = self.run_vm("--uefi", "--guest-tpm", "none.tpm", "sub/b.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 1)
        self.assertIn("--guest-tpm: no none.tpm here", r.stderr)

    BALLOON = "virtio-balloon-pci,id=balloon0,free-page-reporting=on,deflate-on-oom=on,addr=0x1e"

    def spec(self):
        """A guest table (test2/guest/spec.json) beside the copy of vm-run, and guest folders."""
        os.makedirs(os.path.join(self.w, "vm", "test2", "guest"))
        rows = {"deb": {"plat": "linux"}, "deb-luks": {"plat": "linux"}, "fbsd": {"plat": "freebsd"},
                "slackware15": {"plat": "linux"}, "ubuntu26-uefi": {"plat": "linux"}, "armdeb": {"plat": "linux-arm64"},
                "oi": {"plat": "illumos"}}
        with open(os.path.join(self.w, "vm", "test2", "guest", "spec.json"), "w") as f:
            json.dump({"v": 1, "entries": rows}, f)
        for g in rows:
            os.makedirs(os.path.join(self.w, "imgs", g))
            self.put(f"imgs/{g}/{g}.qcow2", "")

    def balloons(self, q):
        return [d for d in self.opt(q, "-device") if d.startswith("virtio-balloon")]

    def test_balloon_by_guest(self):
        """Free page reporting: a Linux guest of spec.json gets the balloon, pinned to slot 30 and appended
        to the command line as before; others (another plat, no row, slackware15, a TPM, no spec.json) don't."""
        img = os.path.join(self.w, "imgs", "deb", "deb.qcow2")
        self.spec()
        spec = os.path.join(self.w, "vm", "test2", "guest", "spec.json")
        os.rename(spec, spec + ".off")
        r, before = self.run_vm("deb/deb.qcow2", m="x86_64")   # no spec.json: as ever
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.balloons(before), [])
        os.rename(spec + ".off", spec)
        r, q = self.run_vm("deb/deb.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        i = q.index(self.BALLOON)
        self.assertEqual(q[i - 1], "-device")
        self.assertEqual(q[:i - 1] + q[i + 1:], before)   # the one device more, nothing else changed
        self.assertEqual(q[:12], ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "2048", "-drive",
                                  f"file={img},format=qcow2,if=virtio", "-nic",
                                  "user,ipv6=off,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:3201-:22"])
        for args, want in ((["deb-luks/deb-luks.qcow2"], 1), (["armdeb/armdeb.qcow2"], 1), (["fbsd/fbsd.qcow2"], 0),
                           (["oi/oi.qcow2"], 0), (["a.qcow2"], 0), (["slackware15/slackware15.qcow2"], 0),
                           (["--tpm", "t", "deb/deb.qcow2"], 0), (["--uefi", "--guest-tpm", "t", "deb/deb.qcow2"], 0)):
            if "--guest-tpm" in args:
                os.makedirs(os.path.join(self.w, "imgs", "t"), exist_ok=True)
            r, q = self.run_vm(*args, m="x86_64")
            self.assertEqual(r.returncode, 0, (args, r.stderr))
            self.assertEqual(len(self.balloons(q)), want, args)
        r, q = self.run_vm("--snapshot", "deb/deb.qcow2")   # aarch64's virt too
        self.assertEqual(self.balloons(q), [self.BALLOON])

    def test_balloon_overrides(self):
        self.spec()
        for env, image, want in (({"BKO_BALLOON": "0"}, "deb/deb.qcow2", 0), ({"BKO_BALLOON": "1"}, "a.qcow2", 1),
                                 ({"BKO_BALLOON": "1"}, "fbsd/fbsd.qcow2", 1), ({"BKO_GUEST": "fbsd"}, "deb/deb.qcow2", 0),
                                 ({"BKO_GUEST": "deb"}, "a.qcow2", 1), ({"BKO_GUEST": "nosuch"}, "deb/deb.qcow2", 0)):
            r, q = self.run_vm(image, m="x86_64", env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(len(self.balloons(q)), want, (env, image))

    def test_balloon_backing_chain_and_slot(self):
        """The base of the chain first: a run folder's overlay of fbsd's disk is fbsd's, whatever the
        folder is called; a blank disk in a run folder GUEST-VARIANT is GUEST's; make-rescuer.sh's copies
        are their Linux guests'.  Slot 30 taken by --disk-ports: 29."""
        self.spec()
        os.makedirs(os.path.join(self.w, "imgs", "deb-img"))
        os.makedirs(os.path.join(self.w, "imgs", "rescuer"))
        for f in ("deb-img/src-0.qcow2", "deb-img/dst-0.qcow2", "deb-img/rescuer.qcow2", "rescuer/rescuer-uefi.qcow2"):
            self.put(f"imgs/{f}", "")
        top = os.path.join(self.w, "imgs", "deb-img")
        chain = lambda *fs: json.dumps([{"filename": f} for f in fs])
        for image, fake, want in (
                ("deb-img/src-0.qcow2", chain(f"{top}/src-0.qcow2", f"{self.w}/imgs/fbsd/fbsd.qcow2"), 0),
                ("deb-img/dst-0.qcow2", None, 1),
                ("deb-img/rescuer.qcow2", chain(f"{top}/rescuer.qcow2", f"{self.w}/imgs/rescuer/rescuer-uefi.qcow2"), 1),
                ("deb-img/rescuer.qcow2", chain(f"{top}/rescuer.qcow2", f"{self.w}/imgs/fbsd/fbsd.qcow2"), 0),
                ("deb-img/src-0.qcow2", "not json", 1)):   # no chain: the image alone (its folder deb-img)
            r, q = self.run_vm(image, m="x86_64", env={"FAKE_CHAIN": fake} if fake else None)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(len(self.balloons(q)), want, (image, fake))
        r, q = self.run_vm("--uefi", "--disk-ports", "30,5", "--disk", "a.qcow2", "deb/deb.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.balloons(q), [self.BALLOON.replace("0x1e", "0x1d")])
        r, q = self.run_vm("--disk-slots", "30,29", "--disk", "a.qcow2", "deb/deb.qcow2", m="x86_64")
        self.assertEqual(self.balloons(q), [self.BALLOON.replace("0x1e", "0x1c")])

    def test_job_slice(self):
        row = next(r for r in self.table["hosts"] if r["name"] == "bigfoot")
        self.assertEqual(row["job_slice"], "bko.slice")
        user = subprocess.run(["id", "-un"], capture_output=True, text=True).stdout.strip()
        r, q = self.run_vm("a.qcow2", host="bigfoot", env={"MEMORY": "3072"})
        self.assertEqual(r.returncode, 0, r.stderr)
        sudo = self.get("sudo").splitlines()
        self.assertEqual(sudo[:13], ["-n", "systemd-run", "--scope", "--quiet", "--slice=bko.slice", "--", "setpriv",
                                     f"--reuid={user}", f"--regid={user}", "--init-groups", "--reset-env", "--", "env"])
        self.assertEqual(sudo[13], "-i")
        self.assertIn("MEMORY=3072", sudo)
        self.assertIn("BKO_VM_RUN_SLICED=1", sudo)
        self.assertEqual(sudo[-2:], [self.vr, "a.qcow2"])
        self.assertIn("-m", q)
        self.assertEqual(self.opt(q, "-m"), ["3072"])      # its environment came along
        self.assertEqual(self.get("qemu.cwd").strip(), os.path.realpath(os.path.join(self.w, "imgs")))
        # Already in the slice: no sudo.
        r, q = self.run_vm("a.qcow2", host="bigfoot")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(self.get("sudo"))
        self.put("cgroup", "0::/user.slice/user-1000.slice/session-1.scope\n")
        # The scope didn't land in the slice: no loop, an error.
        r, q = self.run_vm("a.qcow2", host="bigfoot", env={"FAKE_SCOPE_MISSES": "1"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("vm-run: started again in bko.slice, but /proc/self/cgroup says 0::/user.slice", r.stderr.replace(
            f"{self.w}/cgroup", "/proc/self/cgroup"))
        self.assertIsNone(q)
        # A host without a job_slice, or no row: as ever.
        for h in ("chopin", "nosuchhost"):
            r, q = self.run_vm("a.qcow2", host=h)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIsNone(self.get("sudo"), h)

    def test_disk_block_sizes(self):
        """--disk-block-sizes: every disk a virtio-blk device of its own, in order (vda first), a
        size of 512 ("-", empty) adding nothing; a bad size, too many, or a sata disk refused."""
        img = os.path.join(self.w, "imgs", "a.qcow2")
        b4k = ",logical_block_size=4096,physical_block_size=4096"
        r, q = self.run_vm("--uefi", "--disk-block-sizes", "4096", "a.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"virtio-blk-pci,drive=disk0{b4k}", self.opt(q, "-device"))
        self.assertIn(f"file={img},format=qcow2,if=none,id=disk0", self.opt(q, "-drive"))
        r, q = self.run_vm("--disk-block-sizes", "512,4096,-", "--disk", "a.qcow2", "--disk", "a.qcow2", "a.qcow2",
                           m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([d for d in self.opt(q, "-device") if d.startswith("virtio-blk-pci")],
                         ["virtio-blk-pci,drive=disk0", f"virtio-blk-pci,drive=disk1{b4k}", "virtio-blk-pci,drive=disk2"])
        self.assertFalse(any("if=virtio" in d for d in self.opt(q, "-drive")))
        r, q = self.run_vm("--disk-bus", "scsi", "--disk-block-sizes", "4096", "a.qcow2", m="x86_64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"scsi-hd,drive=disk0,bus=scsi0.0{b4k}", self.opt(q, "-device"))
        for args, err in ((("--disk-block-sizes", "8192"), "a block size is 512, 1024, 2048 or 4096"),
                          (("--disk-block-sizes", "4096,4096"), "2 sizes for 1 disks"),
                          (("--disk-bus", "sata", "--disk-block-sizes", "4096"), "a sata disk has 512-byte sectors")):
            r, q = self.run_vm(*args, "a.qcow2", m="x86_64")
            self.assertEqual(r.returncode, 1, args)
            self.assertIn(err, r.stderr, args)


if __name__ == "__main__":
    unittest.main()
