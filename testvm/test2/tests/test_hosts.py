"""The KVM test hosts: chopin, cinqcent, copland, cage, czerny and choubox are default hosts,
so every run without --hosts uses the small hosts too -- copland and cage
since 2026-11-14, choubox since 2026-11-17 (its trial runs waived by the user: its two
HostTest2 loop cells can never fit its 3 GiB RAM disk), czerny since 2026-11-19 (the
user's choice).  bigfoot (the arm64 host) is a known, selectable host that no default
list holds yet (a host joins the defaults only after
HostTest2 and one representative per family pass on it,
docs/design/test2/design-classes.md).  What only a big host can run stays there by each
cell's ceiling and caps, never by a host's name (test_small_hosts.py, test_host_caps.py):
the checks here are that nothing names the hosts itself.  sync-hosts.sh, which only copies
code, has bigfoot too."""

import contextlib
import importlib.machinery
import importlib.util
import io
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

# The farm these tests model: the host table as it was on 2026-11-28 (testvm/test2/tests/
# farm/hosts.json), not the live testvm/hosts.json, whose hosts come and go (copland out
# from 2026-11-29); before t2lib reads it.  A BKO_HOSTS_JSON already set wins.
FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(T2)
REPO = os.path.dirname(TESTVM)
sys.path.insert(0, T2)

import t2lib  # noqa: E402
from t2lib import gate, guest, leakscan, plan  # noqa: E402


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, path)
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


def read(*parts):
    with open(os.path.join(REPO, *parts), encoding="utf-8") as f:
        return f.read()


def bash_major(bash="bash"):
    try:
        out = subprocess.run([bash, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10).stdout
        return int(out.strip() or 0)
    except (OSError, ValueError, subprocess.SubprocessError):
        return 0


# run-all.sh's binaries check (${t^^}) needs bash 4: under the Mac's /bin/bash 3.2 it ends
# the loop unchecked, so a dry run there says nothing about the binaries (test_arm64_a6.py).
BASH4 = bash_major() >= 4


def write_bins(d, oses=("linux",)):
    """BIN for a run-all.sh dry run: each OS's restic-bko and rustic-bko, and the commit files
    run-all.sh refuses to run without (restic's source digest, rustic's rustic_core line)."""
    for o in oses:
        os.makedirs(os.path.join(d, o), exist_ok=True)
        for t in ("restic", "rustic"):
            with open(os.path.join(d, o, f"{t}-bko"), "w") as f:
                f.write("x\n")
            with open(os.path.join(d, o, f"{t}-commit"), "w") as f:
                f.write("a" * 40 + "\n" + ("source digest x\n" if t == "restic" else "rustic_core " + "b" * 40 + "\n"))


class Hosts(unittest.TestCase):
    def test_known_and_default(self):
        self.assertEqual(t2lib.KNOWN_HOSTS,
                         ("chopin", "cinqcent", "copland", "cage", "czerny", "choubox", "bigfoot"))
        self.assertEqual(t2lib.DEFAULT_HOSTS, ("chopin", "cinqcent", "copland", "cage", "czerny", "choubox"))
        self.assertTrue(set(t2lib.DEFAULT_HOSTS) < set(t2lib.KNOWN_HOSTS))
        # The one enabled host that is not a default one: bigfoot (docs/design/arm64.md A6).
        self.assertEqual([h for h in t2lib.KNOWN_HOSTS if h not in t2lib.DEFAULT_HOSTS],
                         ["bigfoot"])

    def test_t2_hosts_option(self):
        with contextlib.redirect_stderr(io.StringIO()):
            t2 = load("t2cli_hosts", os.path.join(T2, "t2"))
        self.assertEqual(t2.hosts_opt({}), ["chopin", "cinqcent", "copland", "cage", "czerny", "choubox"])
        self.assertEqual(t2.hosts_opt({"--hosts": "copland"}), ["copland"])
        self.assertEqual(t2.hosts_opt({"--hosts": "chopin,copland,cinqcent"}), ["chopin", "copland", "cinqcent"])
        self.assertEqual(t2.hosts_opt({"--hosts": "cage,copland"}), ["cage", "copland"])
        self.assertEqual(t2.hosts_opt({"--hosts": "bigfoot"}), ["bigfoot"])
        self.assertEqual(t2.hosts_opt({"--hosts": "choubox"}), ["choubox"])
        self.assertEqual(t2.hosts_opt({"--hosts": "chopin,czerny"}), ["chopin", "czerny"])
        with self.assertRaisesRegex(t2.Usage,
                                    r"no such host liszt \(known: chopin, cinqcent, copland, cage, czerny, "
                                    r"choubox, bigfoot\)"):
            t2.hosts_opt({"--hosts": "chopin,liszt"})

    def test_plan_gate_and_guest_defaults(self):
        self.assertEqual(plan.Ctx.__init__.__defaults__[1], t2lib.DEFAULT_HOSTS)
        cells = gate.universe()
        # A per-host gate cell on every default host, the small ones too (they run the
        # loops with their class's smaller host_reserve, gate/layers.json).
        self.assertEqual([c for c in cells if "@" in c],
                         [f"gate:loop:{n}@{h}" for n in ("linux", "sparse") for h in t2lib.DEFAULT_HOSTS])
        self.assertEqual(gate.universe(hosts=["cage"]), cells)   # already a default host
        self.assertEqual([c for c in gate.universe(hosts=["bigfoot"]) if c.endswith("@bigfoot")],
                         ["gate:loop:linux@bigfoot", "gate:loop:sparse@bigfoot"])
        self.assertEqual(guest.hostjob_hosts(), t2lib.DEFAULT_HOSTS)
        self.assertEqual([n for n in plan.GATE_FALLBACK if "@" in n],
                         [f"loop:{n}@{h}" for n in ("linux", "sparse") for h in t2lib.DEFAULT_HOSTS])

    def test_leakscan_knows_every_host(self):
        self.assertEqual(leakscan.HOSTS, t2lib.KNOWN_HOSTS)
        self.assertEqual([c for c, _ in leakscan.pattern_findings("made on Copland, copied to copland.local")],
                         ["host", "host"])
        self.assertEqual(leakscan.pattern_findings("made on copland", True), [])
        self.assertEqual([c for c, _ in leakscan.pattern_findings("made on Cage, copied to cage.local")], ["host", "host"])
        self.assertEqual([c for c, _ in leakscan.pattern_findings("made on Bigfoot, copied to bigfoot.local")],
                         ["host", "host"])
        self.assertEqual([c for c, _ in leakscan.pattern_findings("made on Choubox, copied to choubox.local")],
                         ["host", "host"])
        self.assertEqual(leakscan.pattern_findings("cages, encaged, a birdcage"), [])   # cage counts as a word only

    def test_drive_hosts(self):
        drive = load("st1_drive_hosts", os.path.join(TESTVM, "stictest1", "drive.py"))
        self.assertEqual(drive.HOSTS["copland"],
                         dict(ssh="m@copland.local", slot_range="2800-2899", ports=(2880, 2899)))
        self.assertEqual(drive.HOSTS["cage"], dict(ssh="m@cage.local", slot_range="3000-3099", ports=(3080, 3099)))
        self.assertEqual(drive.HOSTS["czerny"],
                         dict(ssh="m@czerny.local", slot_range="3100-3199", ports=(3180, 3199)))
        self.assertEqual(drive.DEFAULT_HOSTS, ("chopin", "cinqcent", "copland", "cage", "czerny", "choubox"))
        err = io.StringIO()
        with mock.patch.object(sys, "argv", ["drive.py", "r1", "--hosts", "cage,liszt"]), \
                contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as cm:
            drive.main()
        self.assertEqual(cm.exception.code, 2)
        self.assertIn("unknown host liszt (known: chopin, cinqcent, copland, cage, czerny, choubox, bigfoot)",
                      err.getvalue())

    def test_guest_slot_ranges(self):
        gs = os.path.join(TESTVM, "compare", "guest-slot.sh")
        got = {h: subprocess.run(["bash", "-c", '. "$1"; slot_range_here "$2"', "-", gs, h],
                                 capture_output=True, text=True, check=True).stdout.strip()
               for h in ("chopin", "copland", "cinqcent", "copland.local", "cage", "cage.local", "czerny")}
        self.assertEqual(got, {"chopin": "2700-2799", "copland": "2800-2899", "cinqcent": "2900-2999",
                               "copland.local": "2800-2899", "cage": "3000-3099", "cage.local": "3000-3099",
                               "czerny": "3100-3199"})

    def run_all_dry(self, host, extra_env=None):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "work", "vms"))
            write_bins(os.path.join(d, "bin"))
            env = {k: v for k, v in os.environ.items()
                   if k not in ("LINUX_FS", "SPARSE_FS", "PORT_BASE", "MAX_GUESTS", "COUNT_OTHERS", "GUEST_PORTS",
                                "ANY_HOST", "STEP_TIMEOUT", "HOST_JOBS", "SPARSE_JOBS", "JOBS_CAP")}
            env.update(BKO_WORK=os.path.join(d, "work"), OLD_BIN="none", UNCHECKED_BINARIES="1", **(extra_env or {}))
            return subprocess.run(["bash", os.path.join(TESTVM, "compare", "run-all.sh"), "--host", host, "--dry-run",
                                   os.path.join(d, "bin"), os.path.join(d, "log")],
                                  capture_output=True, text=True, env=env, timeout=120)

    @unittest.skipUnless(BASH4, "run-all.sh needs bash 4 (run on a Linux host)")
    def test_run_all_small_profiles(self):
        for host, base, ports in (("copland", 2800, "2800-2899"), ("cage", 3000, "3000-3099"),
                                  ("czerny", 3100, "3100-3199"), ("choubox", 3300, "3300-3399")):
            r = self.run_all_dry(host, {"HOST_JOBS": "2"})   # as gate/loop.sh sets it
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            head = [x for x in r.stdout.splitlines() if x.startswith(f"== {host}: ")]
            self.assertEqual(len(head), 1, r.stdout)
            self.assertIn(f"ports {base}+, at most 3 guests (others counted: 1, {ports}), 1 host jobs, 1 sparse jobs",
                          head[0])
            self.assertIn(f"run-all: HOST_JOBS 2 -> 1 on {host} (JOBS_CAP)", r.stdout)
            self.assertTrue(head[0].endswith("linux: ext4 xfs btrfs f2fs tmpfs jfs; sparse: ext4 xfs btrfs"), head[0])
            steps = re.findall(r"^-- (\S+): ", r.stdout, re.M)
            self.assertEqual(sorted({s.split("/")[0] for s in steps}), ["linux", "sparse"])
            self.assertFalse([s for s in steps if re.search(r"zfs|bcachefs|nonroot", s)], steps)
            r = self.run_all_dry(host, {"HOST_JOBS": "2", "JOBS_CAP": "0"})   # JOBS_CAP=0: no cap
            self.assertIn("2 host jobs, 2 sparse jobs", r.stdout)
        r = self.run_all_dry("cinqcent")   # the big hosts: no cap
        self.assertIn("4 host jobs, 2 sparse jobs", r.stdout)
        self.assertNotIn("JOBS_CAP", r.stdout)

    def test_run_all_refuses_an_unknown_host(self):   # before its binaries check: any bash
        r = subprocess.run(["bash", os.path.join(TESTVM, "compare", "run-all.sh"), "--host", "liszt", "--dry-run",
                            REPO, "x"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 2)
        self.assertIn("--host chopin, cinqcent, copland, cage, czerny, choubox or bigfoot", r.stderr)

    def test_sync_hosts_and_vm_update(self):
        sync = read("testvm", "sync-hosts.sh")   # its default: every enabled host of testvm/hosts.json
        self.assertIn("list=$(hosts_names --field ssh)", sync)
        self.assertEqual(t2lib.hosts_table.names(),
                         ("chopin", "cinqcent", "copland", "cage", "czerny", "choubox",
                          "bigfoot"))   # test_host_table runs it
        vmu = load("vm_update_hosts", os.path.join(TESTVM, "vm-update"))
        self.assertEqual(vmu.ALL_HOSTS, ["chopin.local"])   # cinqcent, copland, cage, czerny and choubox are caches

    def test_checks_take_their_hosts_range(self):
        d = os.path.join(TESTVM, "stictest1")
        for g in sorted(os.listdir(d)):
            p = os.path.join(d, g, "check.sh")
            if not os.path.isfile(p):
                continue
            with open(p, encoding="utf-8") as f:
                code = re.sub(r"(?m)^\s*#.*$", "", f.read())
            self.assertNotRegex(code, r"\b2\d00-2\d99\b", g)
            if "slot_take" in code:
                self.assertIn('slot_take 3 "$(slot_range_here)"', code, g)


if __name__ == "__main__":
    unittest.main()
