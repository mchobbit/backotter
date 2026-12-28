"""testvm/rebuild-one.sh's rebuild-build.json: what built the guest, the commit that its copy of
testvm/ is of and the builder script's sha256.  The build mode with a fake builder that ends well
and leaves no image, so nothing boots; no root and no user m."""

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import unittest

TESTVM = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

FAKES = {   # as m, for m, to m: here as whoever runs the test
    "runuser": '#!/bin/sh\nwhile [ "$1" != -- ]; do shift; done; shift\nexec "$@"\n',
    "chown": "#!/bin/sh\nexit 0\n",
    "install": '#!/bin/sh\nfor d; do :; done\nexec mkdir -p "$d"\n',
}
BUILDER = "#!/bin/sh\necho built\n"


class Record(unittest.TestCase):
    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-rebuild-record-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for n, text in FAKES.items():
            self.put(f"bin/{n}", text)
        self.put("r/testvm/make-debian.sh", BUILDER)
        self.put("r/testvm/make-debian-stack.sh", BUILDER + "# as root\n")
        shutil.copy2(os.path.join(TESTVM, "rebuild-one.sh"), os.path.join(self.t, "r", "testvm"))
        for g in ("debian12", "debian13-stack"):
            os.makedirs(os.path.join(self.t, "in", g))

    def put(self, rel, text):
        p = os.path.join(self.t, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        os.chmod(p, 0o755)

    def build(self, guest):
        r = subprocess.run(["bash", os.path.join(self.t, "r", "testvm", "rebuild-one.sh"), guest], capture_output=True, text=True, timeout=60,
                           env=dict(os.environ, REBUILD_DIR=os.path.join(self.t, "r"), BKO_REBUILD_ONE_IN=os.path.join(self.t, "in"),
                                    PATH=os.path.join(self.t, "bin") + os.pathsep + os.environ["PATH"]))
        self.assertIn(f"== {guest}: build failed", r.stdout, r.stderr)   # (no image: it stops before the boot)
        with open(os.path.join(self.t, "r", "vms", guest, "rebuild-build.json"), encoding="utf-8") as f:
            j = json.load(f)
        self.assertEqual((j["guest"], j["build_exit"], j["leftovers"], j["inputs"]), (guest, 0, "", f"{guest}=as-found"))
        return j["testvm_commit"], j["builder_sha256"]

    def test_the_commit_and_the_builder(self):
        self.put("r/testvm/.backotter-commit", "c930b72.dirty and more\nx\n")
        self.assertEqual(self.build("debian12"), ("c930b72.dirty", hashlib.sha256(BUILDER.encode()).hexdigest()))
        self.assertEqual(self.build("debian13-stack")[1], hashlib.sha256((BUILDER + "# as root\n").encode()).hexdigest())

    def test_no_stamp_or_a_bad_one_is_still_json(self):
        self.assertEqual(self.build("debian12")[0], "none")
        self.put("r/testvm/.backotter-commit", '"a\\b%s\n')
        self.assertEqual(self.build("debian12")[0], "abs")
        self.put("r/testvm/.backotter-commit", "")
        self.assertEqual(self.build("debian12")[0], "none")


if __name__ == "__main__":
    unittest.main()
