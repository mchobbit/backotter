"""bs2all build: alpine324 prepared before bs2-host caps, and bin/ never left without caps.json.

2026-12-21 on chopin: the binaries built and bin/ swapped to the new one, then `bs2-host
caps` died ("alpine324 isn't prepared at its current generation: sudo -E bs2-host source
alpine324"): nothing in build prepared the source caps reads, so bin/ stayed the new one
without caps.json and `bs2 bin chopin` never ran.  build now prepares it first (bs2-host
source, as bs2's prep_cmd() does, under cmp-run.sh), and either failing puts the old bin
back.  The host's script runs here, its paths under a temporary directory (no host is
reached):

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import json
import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))


def read(p):
    with open(p) as f:
        return f.read()

# cmp-run.sh: logs its tag and words (the build's script not); the build makes bin.new's binaries; source marks
# the source prepared (fails with FAIL_SOURCE); caps fails as bs2-host's load_source()
# does when it isn't prepared (or with FAIL_CAPS), else writes bin/caps.json.
CMP_RUN = r"""#!/bin/bash
if [ "$WEAR_TAG" = bs2all:build ]; then echo "$WEAR_TAG $1 $2 $3 $4" >> "$FAKE_LOG"; else echo "$WEAR_TAG $*" >> "$FAKE_LOG"; fi
case $WEAR_TAG in
  bs2all:build) echo new > "$FAKE_D/bin.new/bko-holt"; echo new > "$FAKE_D/bin.new/bs2_plan" ;;
  bs2all:source) [ -z "${FAIL_SOURCE:-}" ] || exit 1; touch "$FAKE_D/prepared" ;;
  bs2all:caps)
    [ -e "$FAKE_D/prepared" ] || { echo "bs2-host: alpine324 isn't prepared at its current generation" >&2; exit 1; }
    [ -z "${FAIL_CAPS:-}" ] || exit 1
    echo '{"new_uuids": true}' > "$FAKE_D/bin/caps.json" ;;
esac
"""

# ssh: runs the command's script (stdin) here, its host paths under the temporary directory.
SSH = r"""#!/bin/bash
cmd=${@: -1}
sed -e "s#/bkoscratch/backshot2#$FAKE_D#g" -e "s#/mnt/bko-ram#$FAKE_R#g" | bash -c "$cmd"
"""


class BuildPreparesCaps(unittest.TestCase):

    def build(self, old_bin=True, **env_extra):
        with tempfile.TemporaryDirectory() as d:
            bs = os.path.join(d, "backshot2")
            D, R, log = os.path.join(d, "bkoscratch"), os.path.join(d, "ram"), os.path.join(d, "calls")
            for x in (bs, os.path.join(d, "bin"), os.path.join(d, "backotter-work", "bs2all-wt"), R, D):
                os.makedirs(x)
            if old_bin:
                os.makedirs(os.path.join(D, "bin"))
                for f, t in (("bko-holt", "old\n"), ("bs2_plan", "old\n"), ("caps.json", "{}\n")):
                    with open(os.path.join(D, "bin", f), "w") as g:
                        g.write(t)
            with open(os.path.join(os.path.dirname(HERE), "bs2all")) as f, open(os.path.join(bs, "bs2all"), "w") as g:
                g.write(f.read())
            with open(os.path.join(d, "hosts.json"), "w") as f:
                json.dump({"hosts": [{"ssh": "m@chopin.local", "enabled": True}]}, f)
            for p, text in ((os.path.join(bs, "bs2"), f'#!/bin/sh\necho "bs2 $*" >> {log}\n'),
                            (os.path.join(d, "bin", "ssh"), SSH),
                            (os.path.join(d, "backotter-work", "cmp-run.sh"), CMP_RUN)):
                with open(p, "w") as f:
                    f.write(text)
                os.chmod(p, 0o755)
            env = dict(os.environ, PATH=f"{d}/bin:{os.environ['PATH']}", HOME=d,
                       FAKE_D=D, FAKE_R=R, FAKE_LOG=log, **env_extra)
            env.pop("BS2_WT", None)
            r = subprocess.run(["bash", os.path.join(bs, "bs2all"), "build"], env=env, capture_output=True, text=True)
            calls = read(log).splitlines() if os.path.exists(log) else []
            tree = {}
            for n in sorted(os.listdir(D)):
                p = os.path.join(D, n)
                if os.path.isdir(p) and n != "build-log":
                    tree[n.rsplit("-", 2)[0] if n.startswith(("bin.prev-", "bin.failed-")) else n] = {
                        f: read(os.path.join(p, f)).strip() for f in sorted(os.listdir(p))}
            return r.returncode, calls, tree, r.stderr

    def test_prepares_then_caps(self):
        rc, calls, tree, err = self.build()
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls, [
            "bs2 sync",
            "bs2all:build --reserve 6 4 bash",
            "bs2all:source --reserve 2 3 sudo -E testvm/backshot2/bs2-host source alpine324",
            "bs2all:caps --reserve 2 2 sudo -E testvm/backshot2/bs2-host caps alpine324",
            "bs2 bin chopin"], err)
        self.assertEqual(tree["bin"], {"bko-holt": "new", "bs2_plan": "new", "caps.json": '{"new_uuids": true}'})
        self.assertEqual(tree["bin.prev"]["bko-holt"], "old")
        self.assertNotIn("bin.failed", tree)

    def test_source_fails_old_bin_back(self):
        rc, calls, tree, err = self.build(FAIL_SOURCE="1")
        self.assertEqual(rc, 2, err)
        self.assertEqual([c.split()[0] for c in calls], ["bs2", "bs2all:build", "bs2all:source"])
        self.assertEqual(tree["bin"], {"bko-holt": "old", "bs2_plan": "old", "caps.json": "{}"})
        self.assertEqual(tree["bin.failed"], {"bko-holt": "new", "bs2_plan": "new"})
        self.assertNotIn("bin.prev", tree)
        self.assertIn("bin/ is the old one again", err)
        self.assertIn("build on chopin failed", err)

    def test_caps_fails_old_bin_back(self):
        rc, calls, tree, err = self.build(FAIL_CAPS="1")
        self.assertEqual(rc, 2, err)
        self.assertNotIn("bs2 bin chopin", calls)
        self.assertEqual(tree["bin"]["bko-holt"], "old")
        self.assertEqual(tree["bin"]["caps.json"], "{}")
        self.assertEqual(tree["bin.failed"]["bko-holt"], "new")

    def test_caps_fails_no_old_bin(self):
        # (A host's first build: no old bin to put back, and no bin/ without caps.json either.)
        rc, calls, tree, err = self.build(old_bin=False, FAIL_CAPS="1")
        self.assertEqual(rc, 2, err)
        self.assertNotIn("bin", tree)
        self.assertEqual(tree["bin.failed"]["bko-holt"], "new")


if __name__ == "__main__":
    unittest.main()
