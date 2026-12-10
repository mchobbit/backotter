"""stick-backup-qemu.py's stacked cases (Q35-Q42): the harness's own logic, no VM.

    python3 -m unittest discover -s testvm/realworld/tests
"""

import importlib.machinery
import importlib.util
import os
import shutil
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu_h", SCRIPT)
    spec = importlib.util.spec_from_loader("stick_backup_qemu_h", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sbq = load()


class RestorePassphraseTest(unittest.TestCase):
    """N4 (2026-12-10): Q40 gave alpine324-luks's restore no key, so it stopped at "no
    passphrase was given".  Its only file is luks-keyfile (make-bootstrap.sh: printable, no
    newline), which opens its kept LUKS2 header as a --passphrase-file does."""

    def setUp(self):
        self.gdir = tempfile.mkdtemp(prefix="sbq-keys-")
        self.addCleanup(shutil.rmtree, self.gdir, True)

    def put(self, name, data=b"secret-passphrase\n"):
        with open(os.path.join(self.gdir, name), "wb") as f:
            f.write(data)

    def test_luks_keyfile_only(self):
        self.put("luks-keyfile", b"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=")
        self.assertEqual(sbq.restore_key_args(self.gdir), " --passphrase-file /run/sbk-keys/luks-keyfile")

    def test_typable_first(self):
        self.put("luks-keyfile", b"QUJD")
        self.put("console-passphrase")
        self.assertEqual(sbq.restore_key_args(self.gdir), " --passphrase-file /run/sbk-keys/console-passphrase")

    def test_none(self):
        self.assertEqual(sbq.restore_key_args(self.gdir), "")


if __name__ == "__main__":
    unittest.main()
