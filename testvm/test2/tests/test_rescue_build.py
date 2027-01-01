"""Which sources a bko-rescue build is of (script audit issue 2): testvm/holttest1d/build-holt.sh's record beside
the binary (HOLT_CRATE=rescue, bko-rescue.code), against keys.rescue_code of a commit, which gate/rescue-pass gives
stick/img-refresh-rescue.sh (tests/test_gate_rescue.py's RefreshAsks).  Its cargo and its guest are stand-ins.
(bko-rescue.built, the commit and the tests' result: tests/test_rescue_bin.py's RescueBuild.)"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))

import shtools                          # noqa: E402

GNU = shtools.gnu_first("realpath", "sha256sum")        # (build-holt.sh: realpath -m)

from t2lib import keys, sha256_hex      # noqa: E402

BASH = shtools.bash()
FILES = {"rescue/Cargo.toml": "[package]\n", "rescue/Cargo.lock": "version = 4\n", "rescue/README.md": "# r\n",
         "rescue/.gitignore": "/target\n", "rescue/src/main.rs": "fn main() {}\n", "rescue/src/bip39-english.txt": "abandon\n",
         "rescue/tests/t.rs": "// t\n", "rescue/abi/abi.c": "int x;\n", "rescue/abi/check.sh": "echo 'abi: ok: 1 fact'\n",
         "holt/src/json.rs": "// json\n", "holt/src/main.rs": "// holt\n",
         "rescue/COMMIT": "$Format:%H$\n", ".gitattributes": "rescue/COMMIT export-subst\n"}
# "Builds" the crate it is started in: a program that prints main.rs after its version.
CARGO = """#!/bin/sh
[ -z "$BUILD_FAILS" ] || exit 1
d=${CARGO_TARGET_DIR:-target}; for a; do [ "$p" != --target ] || d=$d/$a; p=$a; done
mkdir -p "$d/release" && { printf '#!/bin/sh\\necho bko-rescue 0.1.0; exit\\n'; cat src/main.rs; } >"$d/release/bko-rescue"
chmod 755 "$d/release/bko-rescue"
"""
# The guest: its /tmp/rescue is $GUEST, its PATH this one's.  EDIT_SRC: another session writes to the tree meanwhile.
VM_LIB = """vm_boot() { VM_PID=; rm -rf "$GUEST"; }
vm_halt() { :; }
vm_ssh() {
    local c=${*#PATH=*export PATH; }
    if [[ $c == *"gzip -dc"* && -n ${EDIT_SRC:-} ]]; then echo "// theirs" >>"$EDIT_SRC"; fi
    bash -c "${c//\\/tmp\\/rescue/$GUEST}"
}
"""


def write(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    os.chmod(path, mode)


class Code(unittest.TestCase):
    """keys.rescue_code_paths on this checkout: what a build of bko-rescue reads, and no more."""

    def test_the_paths(self):
        src = keys.TreeSource(REPO, scope=keys.RESCUE_SCOPE)
        files = src.files() + ["rescue/target/x", "rescue/target-1.85/x"]     # (a cargo build in the checkout leaves such ones)
        paths = keys.rescue_code_paths(files + ["holt/src/main.rs"])
        left = set(files) - set(paths)
        self.assertEqual({p for p in left if not re.match(r"rescue/(tests/|abi/|target(-[^/]*)?/|README\.md\Z|\.gitignore\Z|COMMIT\Z)", p)}, set())
        self.assertFalse(set(paths) - set(src.files()))
        for p in ("rescue/Cargo.toml", "rescue/Cargo.lock", "rescue/src/main.rs", "rescue/src/bip39-english.txt", "holt/src/json.rs"):
            self.assertIn(p, paths)
        self.assertIn("rescue/build.rs", keys.rescue_code_paths(["rescue/build.rs"]))       # (a new kind of file counts)
        # every file the program's sources name outside their own directory is one of them
        for p in paths:
            text = src.read(p).decode("utf-8", "replace") if p.endswith(".rs") else ""
            for x in re.findall(r'(?:#\[path\s*=\s*|include_(?:str|bytes)!\(\s*)"([^"]+)"', text):
                self.assertIn(os.path.normpath(os.path.join(os.path.dirname(p), x)), paths, p)


@unittest.skipUnless(BASH and GNU and shutil.which("git"), "needs bash 4.4, git and GNU's realpath and sha256sum")
class Record(unittest.TestCase):
    def setUp(self):
        self.d = os.path.realpath(tempfile.mkdtemp(prefix="t2-rescue-build-"))
        self.addCleanup(shutil.rmtree, self.d, True)
        self.repo, self.src, self.out = (os.path.join(self.d, x) for x in ("repo", "src", "out"))
        for rel, text in FILES.items():
            write(os.path.join(self.repo, rel), text)
        self.git("init", "-q")
        self.a = self.commit()
        for tool, text in (("cargo", CARGO), ("rustc", "#!/bin/sh\necho rustc 1.94.1\n"), ("ss", "#!/bin/sh\n"),
                           ("readelf", "#!/bin/sh\necho nothing dynamic\n")):
            write(os.path.join(self.d, "bin", tool), text, 0o755)
        # build-holt.sh beside a guest of ours, and this checkout's t2lib
        t = os.path.join(self.d, "testvm")
        for f in ("build-holt.sh", "illumos-cc.sh"):
            os.makedirs(os.path.join(t, "holttest1d"), exist_ok=True)
            shutil.copy(os.path.join(REPO, "testvm", "holttest1d", f), os.path.join(t, "holttest1d", f))
        write(os.path.join(t, "vm-lib.sh"), VM_LIB)
        for f in ("test2", "hosts.json"):
            os.symlink(os.path.join(REPO, "testvm", f), os.path.join(t, f))
        self.tool = os.path.join(t, "holttest1d", "build-holt.sh")

    def git(self, *args):
        r = subprocess.run(["git", "-C", self.repo, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", *args],
                           capture_output=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def commit(self, rel=None, text=None):
        if rel:
            write(os.path.join(self.repo, rel), text)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "x")
        return self.git("rev-parse", "HEAD").decode().strip()

    def code(self, commit):
        """What gate/rescue-pass prints of COMMIT."""
        return keys.rescue_code(keys.GitSource(self.repo, commit, scope=("testvm", "stick", "holt", "rescue")))

    def export(self, commit):
        """rescue-tui.md's step 4: COMMIT's tree on the build host, no git there."""
        shutil.rmtree(self.src, True)
        os.makedirs(self.src)
        subprocess.run(["tar", "-x", "-C", self.src], input=self.git("archive", commit, "rescue", "holt/src/json.rs"), check=True)

    def build(self, plat="linux", *flags, tmp="tmp", rc=0, **env):
        tmp = os.path.join(self.d, tmp)
        os.makedirs(tmp, exist_ok=True)
        e = {k: v for k, v in os.environ.items() if not k.startswith(("HOLT_", "T2_", "BKO_", "CARGO", "RUST"))}
        e.update(PATH=os.path.join(self.d, "bin") + os.pathsep + e["PATH"], CARGO=os.path.join(self.d, "bin", "cargo"),
                 HOLT_CRATE="rescue", HOLT_SRC=self.src, HOLT_OUT=self.out, HOLT_LOGS=os.path.join(self.d, "logs"),
                 TMPDIR=tmp, GUEST=os.path.join(self.d, "guest"), **env)
        r = subprocess.run([BASH, self.tool, *flags, plat], capture_output=True, text=True, env=e, timeout=120)
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r

    def record(self):
        """(the record's digest of the sources, whether it is the binary's there), or None."""
        path = os.path.join(self.out, "bko-rescue.code")
        if not os.path.exists(path):
            return None
        with open(path, encoding="utf-8") as f, open(os.path.join(self.out, "bko-rescue"), "rb") as b:
            code, sum_ = f.read().split()
            return code, sum_ == sha256_hex(b.read())

    def fresh(self, plat):
        """A build of its own TMPDIR, on linux, or of its own guest."""
        self.n = getattr(self, "n", 0) + 1
        return self.build(plat, tmp=f"tmp{self.n}")

    def test_a_build_names_the_sources_it_was_built_from(self):
        for plat in ("linux", "netbsd"):
            self.export(self.a)
            with open(os.path.join(self.src, "rescue", "COMMIT"), encoding="utf-8") as f:
                self.assertEqual(f.read(), self.a + "\n")       # (git archive's, not the commit's own bytes: not in the digest)
            self.fresh(plat)
            self.assertEqual(self.record(), (self.code(self.a), True), plat)
            # an edit no commit has: on the host's copy, of bko-rescue or of what it takes of holt/
            for rel in ("rescue/src/main.rs", "holt/src/json.rs"):
                self.export(self.a)
                write(os.path.join(self.src, rel), "// edited\n")
                self.fresh(plat)
                self.assertTrue(self.record()[1])
                self.assertNotEqual(self.record()[0], self.code(self.a), (plat, rel))

    def test_another_commits_build_counts_where_the_sources_are_the_same(self):
        self.export(self.a)
        self.build()
        for rel in ("rescue/README.md", "rescue/tests/t.rs", "rescue/abi/abi.c", "holt/src/main.rs"):
            self.assertEqual(self.record()[0], self.code(self.commit(rel, "// changed\n")), rel)
        self.assertNotEqual(self.record()[0], self.code(self.commit("rescue/src/main.rs", "fn main() { new() }\n")))

    def test_a_build_on_an_earlier_ones_target_leaves_no_record(self):
        """cargo goes by the files' times: a commit's older ones leave the last build as it is.  (A tree that names
        its commit gets no older target/: its build has the record.)"""
        for plat, flags in (("linux", ()), ("netbsd", ("--keep",))):
            self.export(self.a)
            os.makedirs(os.path.join(self.d, "named", "rescue-target"), exist_ok=True)
            self.build(plat, *flags, tmp="named")
            self.assertEqual(self.record(), (self.code(self.a), True), plat)
            write(os.path.join(self.src, "rescue", "COMMIT"), FILES["rescue/COMMIT"])       # a checkout's copy
            self.fresh(plat)
            self.assertEqual(self.record(), (self.code(self.a), True), plat)
            os.makedirs(os.path.join(self.d, "again", "rescue-target"), exist_ok=True)
            r = self.build(plat, *flags, tmp="again")
            self.assertIsNone(self.record(), plat)
            self.assertIn("img-refresh-rescue.sh won't take it into production's set", r.stderr)

    def test_a_failed_build_leaves_neither_the_one_before_nor_its_record(self):
        self.export(self.a)
        self.build()
        self.assertTrue(self.record()[1])
        write(os.path.join(self.src, "rescue/src/main.rs"), "// edited\n")
        self.build(tmp="other", rc=1, BUILD_FAILS="1")
        self.assertEqual(os.listdir(self.out), [])

    def test_a_tree_that_changed_while_the_guest_took_it_is_no_build(self):
        self.export(self.a)
        r = self.build("netbsd", rc=1, EDIT_SRC=os.path.join(self.src, "rescue/src/main.rs"))
        self.assertIn("changed while it was copied into the guest: build again", r.stderr)
        self.assertIsNone(self.record())


if __name__ == "__main__":
    unittest.main()
