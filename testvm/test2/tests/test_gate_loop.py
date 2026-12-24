"""gate/loop.sh hands run-all.sh's root steps the size of torture.sh's big-random (script
audit issue 34): 1 GiB on the big hosts, 128 MiB on the small ones, whose shares repeat the
big ones' file systems.  And run-all.sh hands it on: sudo keeps none of its environment.

    python3 -I testvm/test2/tests/test_gate_loop.py
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(T2))
LOOP = os.path.join(T2, "gate", "loop.sh")
RUN_ALL = os.path.join(REPO, "testvm", "compare", "run-all.sh")
HOSTS_JSON = os.path.join(REPO, "testvm", "hosts.json")   # the live table, whatever another test module set


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def loop_env(kind, host):
    """The environment loop.sh KIND gives run-all.sh on HOST: its own lines, from env= to the
    end of the if, hostname a stand-in."""
    text = read(LOOP)
    block = text[text.index("env=(RT_RAM=1 "):]
    block = block[:block.index("\nfi\n") + 4]
    script = (f'hostname() {{ echo {host}; }}; reserve_gib() {{ echo 2.7; }}; kind={kind} here={os.path.dirname(LOOP)} '
              f'pfx=bkot out=o no_old=() rc_commit=a ru_commit=b core_commit=c\nset -u\n{block}\nprintf "%s\\n" "${{env[@]}}"')
    r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=60,
                       env=dict(os.environ, BKO_HOSTS_JSON=HOSTS_JSON))
    if r.returncode or r.stderr:
        raise AssertionError(r.stderr)
    return dict(x.split("=", 1) for x in r.stdout.splitlines())


class BigRandom(unittest.TestCase):
    def test_by_the_hosts_class(self):
        classes = {r["name"]: r["class"] for r in json.loads(read(HOSTS_JSON))["hosts"] if r["enabled"]}
        self.assertLessEqual({"small", "big"}, set(classes.values()))
        for host, cls in classes.items():
            with self.subTest(host=host, cls=cls):
                e = loop_env("linux", host)
                self.assertEqual(e["TORTURE_BIG_MB"], "128" if cls == "small" else "1024")
                self.assertEqual(e["HOST_JOBS"], "2")
        self.assertEqual(loop_env("linux", "liszt")["TORTURE_BIG_MB"], "1024")   # not in the table: the whole file
        self.assertNotIn("TORTURE_BIG_MB", loop_env("sparse", "copland"))
        self.assertIn('[[ $kind != linux ]] || echo "torture_big_mb=$big_mb"', read(LOOP))

    def dry(self, **extra):
        """{step: its command} of a dry run of run-all.sh's linux steps on copland."""
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "work", "vms"))
            os.makedirs(os.path.join(d, "bin", "linux"))
            for t, tail in (("restic", "source digest x\n"), ("rustic", "rustic_core " + "b" * 40 + "\n")):
                for n, body in ((f"{t}-bko", "x\n"), (f"{t}-commit", "a" * 40 + "\n" + tail)):
                    with open(os.path.join(d, "bin", "linux", n), "w", encoding="utf-8") as f:
                        f.write(body)
            env = {k: v for k, v in os.environ.items() if k in ("PATH", "HOME", "TMPDIR", "LANG")}
            env.update(BKO_HOSTS_JSON=HOSTS_JSON, BKO_WORK=os.path.join(d, "work"), OLD_BIN="none",
                       UNCHECKED_BINARIES="1", RT_RAM="1", **extra)
            r = subprocess.run(["bash", RUN_ALL, "--host", "copland", "--platforms", "linux", "--dry-run",
                                os.path.join(d, "bin"), os.path.join(d, "log")],
                               capture_output=True, text=True, env=env, timeout=300)
        self.assertEqual(r.returncode, 0, r.stdout[-2000:] + r.stderr[-2000:])
        out, step = {}, None
        for line in r.stdout.splitlines():
            m = re.match(r"-- (\S+): ", line)
            step = m.group(1) if m else step
            if step:
                out[step] = out.get(step, "") + line + "\n"
        return out

    def test_run_all_hands_it_to_its_root_steps(self):
        steps = self.dry(TORTURE_BIG_MB="128")
        fs = {n: c for n, c in steps.items() if "fs_roundtrip.py" in c}
        self.assertTrue(fs, steps)
        for n, c in fs.items():
            self.assertRegex(c, r"env BKO_RUNALL_ID=\S+ BKO_WORK=\S+ RT_RAM=1 TORTURE_BIG_MB=128 ", n)
        self.assertFalse([n for n, c in self.dry().items() if "TORTURE_BIG_MB" in c])


if __name__ == "__main__":
    unittest.main()
