"""testvm/inputs-ensure (docs/design/iso-store.md section 3.1): a build's rebuild inputs on a host,
as links into vm-store's live dirs of the entries in.NAME, held while the build runs.

No real host: a fixture farm of two hosts, Chopin (the store mirror) and cage (a cache), each a
directory with its own store root and rebuild-inputs folder, reached by a fake ssh that runs the
command there; the vm-store is the real one (testvm/vm-store) over local-path sources with
vm-store's own test stand-ins for rsync, zpool, sudo and flock.  Run from the checkout:
python3 -m unittest discover testvm/test2/tests -p test_inputs_ensure.py.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TESTVM = HERE.parent.parent
ENSURE = TESTVM / "inputs-ensure"
VM_STORE = TESTVM / "vm-store"
sys.path.insert(0, str(TESTVM / "store" / "tests"))
from test_vmstore import FAKE_FLOCK, FAKE_RSYNC, FAKE_SUDO, FAKE_ZPOOL, can_reflink  # noqa: E402

FAKE_SSH = r"""#!/usr/bin/env bash
while [[ $# -gt 0 && $1 == -* ]]; do case $1 in -o) shift 2 ;; *) shift ;; esac; done
dest=$1; shift
name=${dest#*@}; name=${name%%.*}
root=$IE_FARM/$name
[[ -d $root ]] || { echo "ssh: Could not resolve hostname $dest" >&2; exit 255; }
[[ -e $root/down ]] && { echo "ssh: connect to host $dest port 22: No route to host" >&2; exit 255; }
echo "$name $*" >>"$IE_FARM/ssh.log"
. "$root/env"
cd "$root/home" || exit 255
exec bash -c "$*"
"""

HOSTS = {"v": 1, "hosts": [
    {"name": "chopin", "ssh": "m@chopin.local", "enabled": True, "roles": ["build", "fleet", "store-mirror"]},
    {"name": "cage", "ssh": "m@cage.local", "enabled": True, "roles": ["build", "cache"]},
    {"name": "bigfoot", "ssh": "m@bigfoot.local", "enabled": True, "roles": ["build-arm64"]}]}


class Farm(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(os.path.realpath(tempfile.mkdtemp(prefix="t2-inputs-ensure-")))
        self.addCleanup(self.rmtree)
        self.farm = self.tmp / "farm"
        bin_ = self.tmp / "bin"
        bin_.mkdir()
        for n, t in (("ssh", FAKE_SSH), ("rsync", FAKE_RSYNC), ("zpool", FAKE_ZPOOL), ("sudo", FAKE_SUDO),
                     ("flock", FAKE_FLOCK)):
            (bin_ / n).write_text(t)
            (bin_ / n).chmod(0o755)
        (self.tmp / "hosts.json").write_text(json.dumps(HOSTS))
        (self.tmp / "keep-hot").write_text("# none\n")
        self.root = {"chopin": self.farm / "chopin" / "bko-store", "cage": self.farm / "cage" / "bko-cache"}
        self.hostenv = {}
        for h in ("chopin", "cage"):
            d = self.farm / h
            (d / "home").mkdir(parents=True)
            (d / "rebuild-inputs").mkdir()
            e = {"HOME": str(d / "home"), "VM_STORE_ROOT": str(self.root[h]),
                 "VM_STORE_INPUTS_DIR": str(d / "rebuild-inputs"), "VM_STORE_INPUTS_ATTIC": str(d / "iso-attic")}
            if h == "cage":
                e["VM_STORE_SOURCES"] = f"chopin={self.root['chopin']}"
            self.hostenv[h] = e
            (d / "env").write_text("".join(f"export {k}={v}\n" for k, v in e.items()))
        self.env = dict(os.environ)
        for k in list(self.env):
            if k.startswith(("VM_STORE_", "FAKE_", "BKO_INPUTS_")):
                del self.env[k]
        self.env.update({
            "IE_FARM": str(self.farm), "PATH": f"{bin_}{os.pathsep}{os.environ['PATH']}",
            "BKO_INPUTS_SSH": str(bin_ / "ssh"), "BKO_INPUTS_VM_STORE": str(VM_STORE),
            "BKO_HOSTS_JSON": str(self.tmp / "hosts.json"), "BKO_INPUTS_HERE": "mac",
            "PYTHONDONTWRITEBYTECODE": "1", "BKO_WORK": str(self.tmp / "work"),
            "VM_STORE_BIGFOOT": str(self.tmp / "bf" / "root"), "VM_STORE_BIGFOOT_STAGE": str(self.tmp / "bf" / "stage"),
            "VM_STORE_BIGFOOT_HOST": "", "VM_STORE_SCAN": str(self.tmp / "scan"), "VM_STORE_SCAN_SKIP": "",
            "VM_STORE_FLOOR": "0", "VM_STORE_MIN_AGE": "24h", "VM_STORE_SUDO": "0", "VM_STORE_COMPRESS": "0",
            "VM_STORE_CACHE_HOSTS": "", "FAKE_RSYNC_LOG": str(self.tmp / "rsync.log"),
            "VM_STORE_INPUTS_KEEP_HOT": str(self.tmp / "keep-hot"), "VM_STORE_INPUTS_WT": str(self.tmp / "*-wt"),
            "VM_STORE_INPUTS_COPY": "" if can_reflink(self.tmp) else "full"})
        (self.tmp / "scan").mkdir()
        (self.tmp / "work" / "vms").mkdir(parents=True)
        self.vs("chopin", "init", str(self.root["chopin"]), "--role", "mirror")
        self.vs("cage", "init", str(self.root["cage"]), "--role", "cache", "--cap", "1G", "--floor", "0")
        self.sleepers = []

    def rmtree(self):
        for p in self.sleepers:
            p.kill()
            p.wait()
        for dp, dns, _ in os.walk(self.tmp):
            for d in dns:
                try:
                    os.chmod(os.path.join(dp, d), 0o755)
                except OSError:
                    pass
        shutil.rmtree(self.tmp, ignore_errors=True)

    # --- helpers ---

    def vs(self, host, *args, rc=0):
        r = subprocess.run([str(VM_STORE), *args], capture_output=True, text=True, timeout=120,
                           env=dict(self.env, **self.hostenv[host]))
        if rc is not None:
            self.assertEqual(r.returncode, rc, r.stderr)
        return r

    def publish(self, name, files):
        d = self.tmp / "src" / name
        for rel, data in files.items():
            (d / rel).parent.mkdir(parents=True, exist_ok=True)
            (d / rel).write_text(data)
        r = self.vs("chopin", "publish", "--from", str(d), "--inputs", "in." + name)
        return r.stdout.split()[1]

    def ensure(self, *args, here="mac", extra=None):
        env = dict(self.env, BKO_INPUTS_HERE=here, **(extra or {}))
        if here in self.hostenv:
            env.update(self.hostenv[here])
        return subprocess.run([str(ENSURE), *args], capture_output=True, text=True, timeout=180, env=env)

    def link(self, host, name):
        return self.farm / host / "rebuild-inputs" / name

    def holds(self, host, name):
        d = self.root[host] / "holds" / ("in." + name)
        return sorted(os.listdir(d)) if d.is_dir() else []

    def ssh_log(self):
        p = self.farm / "ssh.log"
        return p.read_text().splitlines() if p.exists() else []

    def sleeper(self):
        p = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(600)"])
        self.sleepers.append(p)
        return p


class OnChopin(Farm):
    def test_links_holds_with_the_build_pid_and_releases(self):
        vid = self.publish("alpha", {"a.iso": "ISO" * 100, "sub/key.gpg": "k"})
        p = self.sleeper()
        r = self.ensure("--token", "rb-1", "--pid", str(p.pid), "alpha", here="chopin")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"m@chopin.local:{self.link('chopin', 'alpha')}\tin.alpha@{vid}\n")
        lk = self.link("chopin", "alpha")
        self.assertTrue(lk.is_symlink())
        self.assertEqual((lk / "a.iso").read_text(), "ISO" * 100)
        self.assertEqual((lk / "sub" / "key.gpg").read_text(), "k")
        self.assertEqual(self.holds("chopin", "alpha"), ["rb-1"])
        rec = json.loads((self.root["chopin"] / "holds" / "in.alpha" / "rb-1").read_text())
        self.assertEqual((rec["pid"], rec["version"]), (p.pid, vid))
        self.assertEqual(self.ssh_log(), [])            # here: nothing over ssh
        r = self.ensure("--release", "rb-1", here="chopin")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.holds("chopin", "alpha"), [])
        self.assertTrue(lk.is_symlink())                # the link stays until gc evicts it

    def test_in_prefix_and_the_controller_over_ssh(self):
        vid = self.publish("alpha", {"a.iso": "A"})
        r = self.ensure("--host", "chopin", "--token", "bs1all-x", "--hours", "3", "in.alpha")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split("\t")[1].strip(), f"in.alpha@{vid}")
        self.assertTrue(all(l.startswith("chopin ") for l in self.ssh_log()), self.ssh_log())
        self.assertIn("--hold bs1all-x --hours 3.0", "\n".join(self.ssh_log()))

    def test_no_such_entry_is_exit_4(self):
        r = self.ensure("alpha", "beta", here="chopin")
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertEqual(r.stdout, "")
        self.assertIn("in.alpha: no such entry", r.stderr)
        self.assertFalse(os.path.lexists(self.link("chopin", "alpha")))

    def test_a_real_folder_is_used_as_it_is(self):
        self.publish("alpha", {"a.iso": "A"})
        (self.link("chopin", "alpha")).mkdir()
        (self.link("chopin", "alpha") / "a.iso").write_text("mine")
        r = self.ensure("--token", "t", "alpha", here="chopin")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("/alpha\treal\n"), r.stdout)
        self.assertIn("real folder (unpublished inputs): used as it is", r.stderr)
        self.assertFalse(self.link("chopin", "alpha").is_symlink())
        self.assertEqual(self.holds("chopin", "alpha"), [])


class OnACache(Farm):
    def test_from_the_controller_chopin_holds_while_cage_fetches(self):
        vid = self.publish("alpha", {"a.iso": "ISO" * 100, "SHA256SUMS": "s"})
        r = self.ensure("--host", "cage", "--token", "rb-2", "alpha")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"m@cage.local:{self.link('cage', 'alpha')}\tin.alpha@{vid}\n")
        lk = self.link("cage", "alpha")
        self.assertTrue(lk.is_symlink())
        self.assertTrue(os.path.realpath(lk).startswith(str(self.root["cage"])))
        self.assertEqual((lk / "a.iso").read_text(), "ISO" * 100)
        self.assertEqual(self.holds("cage", "alpha"), ["rb-2"])
        self.assertEqual(self.holds("chopin", "alpha"), [])   # the short hold went once cage had it
        log = self.ssh_log()
        calls = [(l.split()[0], l.split()[2]) for l in log if "vm-store" in l]
        self.assertEqual(calls, [("chopin", "link"), ("cage", "link"), ("chopin", "release")], log)
        first = next(l for l in log if l.startswith("chopin") and "vm-store" in l and " link " in l)
        self.assertIn("--hold rb-2 --hours 6", first)
        self.assertIn(f"in.alpha@{vid} --hold rb-2", next(l for l in log if l.startswith("cage") and "vm-store" in l and " link " in l))
        self.assertTrue(self.link("chopin", "alpha").is_symlink())   # step 1 linked Chopin too

    def test_on_the_cache_itself_the_hold_is_the_build_pid(self):
        vid = self.publish("alpha", {"a.iso": "A"})
        p = self.sleeper()
        r = self.ensure("--token", "rb-3", "--pid", str(p.pid), "alpha", here="cage")
        self.assertEqual(r.returncode, 0, r.stderr)
        rec = json.loads((self.root["cage"] / "holds" / "in.alpha" / "rb-3").read_text())
        self.assertEqual((rec["pid"], rec["version"]), (p.pid, vid))
        self.assertTrue(all(l.startswith("chopin ") for l in self.ssh_log()))  # cage's own steps ran here
        # --release T: cage's hold and any left on Chopin
        self.vs("chopin", "hold", "in.alpha", "rb-3", "--hours", "1")
        r = self.ensure("--release", "rb-3", here="cage")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.holds("cage", "alpha"), self.holds("chopin", "alpha")), ([], []))

    def test_no_such_entry_on_chopin(self):
        r = self.ensure("--host", "cage", "alpha")
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertFalse(os.path.lexists(self.link("cage", "alpha")))
        self.assertFalse([l for l in self.ssh_log() if l.startswith("cage") and "vm-store" in l])

    def test_chopin_still_has_a_real_folder(self):
        vid = self.publish("alpha", {"a.iso": "A"})
        self.link("chopin", "alpha").mkdir()
        (self.link("chopin", "alpha") / "a.iso").write_text("A")
        r = self.ensure("--host", "cage", "--token", "rb-4", "alpha")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith(f"\tin.alpha@{vid}\n"), r.stdout)
        self.assertFalse(self.link("chopin", "alpha").is_symlink())   # left as it is
        self.assertTrue(self.link("cage", "alpha").is_symlink())
        self.assertEqual(self.holds("chopin", "alpha"), [])
        self.assertIn("chopin hold", " ".join(l.split()[0] + " " + l.split()[2] for l in self.ssh_log() if "vm-store" in l))

    def test_a_real_folder_on_the_cache_asks_nothing_of_chopin(self):
        self.publish("alpha", {"a.iso": "A"})
        self.link("cage", "alpha").mkdir()
        r = self.ensure("--host", "cage", "alpha")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("\treal\n"))
        self.assertFalse([l for l in self.ssh_log() if l.startswith("chopin")])

    def test_chopin_out_of_reach_the_cache_links_what_it_holds(self):
        vid = self.publish("alpha", {"a.iso": "A"})
        self.assertEqual(self.ensure("--host", "cage", "alpha").returncode, 0)
        # the link came pinned (in.alpha@VID): cage cached no latest of it
        self.assertFalse((self.root["cage"] / "guests" / "in.alpha" / "latest").exists())
        # Chopin out of reach, from the controller and from cage's own store alike
        (self.farm / "chopin" / "down").touch()
        env = self.farm / "cage" / "env"
        env.write_text(env.read_text().replace(str(self.root["chopin"]), str(self.tmp / "gone")))
        self.hostenv["cage"]["VM_STORE_SOURCES"] = f"chopin={self.tmp / 'gone'}"
        r = self.ensure("--host", "cage", "--token", "t5", "alpha")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"out of reach: cage links what it holds of in.alpha already ({vid})", r.stderr)
        self.assertTrue(r.stdout.endswith(f"\tin.alpha@{vid}\n"), r.stdout)
        self.assertEqual(self.holds("cage", "alpha"), ["t5"])

    def test_a_symlink_to_a_folder_of_ones_own_is_a_real_folder(self):
        self.publish("alpha", {"a.iso": "A"})
        mine = self.farm / "cage" / "home" / "alpha-wt" / "inputs"
        mine.mkdir(parents=True)
        (mine / "a.iso").write_text("mine")
        self.link("cage", "alpha").symlink_to(mine)
        r = self.ensure("--host", "cage", "alpha")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("/alpha\treal\n"), r.stdout)
        self.assertEqual(os.readlink(self.link("cage", "alpha")), str(mine))   # left as it is
        self.assertFalse([l for l in self.ssh_log() if "vm-store" in l])
        # one that names nothing is neither: refused
        self.link("cage", "alpha").unlink()
        self.link("cage", "alpha").symlink_to(self.tmp / "nowhere")
        self.assertEqual(self.ensure("--host", "cage", "alpha").returncode, 1)

    def test_usage(self):
        self.assertEqual(self.ensure("--pid", "1", "alpha").returncode, 2)
        self.assertEqual(self.ensure("--release", "t", "alpha").returncode, 2)
        self.assertEqual(self.ensure().returncode, 2)
        self.assertEqual(self.ensure("../x").returncode, 2)
        self.assertEqual(self.ensure("--host", "nohost", "alpha").returncode, 2)


if __name__ == "__main__":
    unittest.main()
