"""testvm/console-boot.py against fake guests: the FreeBSD kernel's GELI prompt with boot lines
after it (typed once the console is quiet), its "Wrong key ... Tries left" and prompt again within
the guard after typing (typed again, HoltTest1 c1r3 freebsd15-geli-bootpool, 2026-12-15), the
retyping bound, and loader.lua's "GELI Passphrase: ".  Timings are scaled down.
"""
import importlib.util
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
KEY = b"s3cret-pass"


def load():
    spec = importlib.util.spec_from_file_location("console_boot", os.path.join(WT, "testvm", "console-boot.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    mod.GUARD_S, mod.SETTLE_S, mod.KERNEL_SETTLE_S, mod.KERNEL_WAIT_S, mod.TICK_S = 1.0, 0.2, 0.6, 5, 0.05
    return mod


# A guest: prints PROMPT (then BOOT lines, 0.1 s apart); reads lines; the first WRONG lines are
# "wrong" (GELI's message and the prompt again, at once); then exits 0 if the line is the key.
# Exits 10+lines read if no line comes for IDLE s.  Exit 3: the first key came before the console
# had been quiet for QUIET s.
GUEST = r"""
import os, select, sys, time
prompt, wrong, idle, quiet = sys.argv[1].encode(), int(sys.argv[2]), float(sys.argv[3]), float(sys.argv[4])
boot = sys.argv[5:]
def out(b):
    global last
    os.write(1, b); last = time.monotonic()
out(prompt)
for line in boot:
    time.sleep(0.1); out(line.encode() + b"\n")
n, line, tries = 0, b"", 3
while True:
    r, _, _ = select.select([0], [], [], idle)
    if not r:
        sys.exit(10 + n)
    b = os.read(0, 1)
    if not b:
        sys.exit(10 + n)
    if n == 0 and not line and time.monotonic() - last < quiet:
        sys.exit(3)
    if b != b"\r":
        line += b; continue
    n += 1
    if n <= wrong:
        tries -= 1
        out(b"\nGEOM_ELI: Wrong key for vtbd0p4. Tries left: %%d.\n" %% tries + prompt)
        line = b""; continue
    if line == %r:
        out(b"\nmounting root\n"); sys.exit(0)
    sys.exit(4)
""" % KEY


class ConsoleBoot(unittest.TestCase):
    def run_guest(self, prompt, wrong=0, idle=4.0, quiet=0.0, boot=()):
        mod = load()
        with tempfile.TemporaryDirectory() as d:
            log, keyf, guest = (os.path.join(d, n) for n in ("serial.log", "key", "guest.py"))
            with open(keyf, "wb") as f:
                f.write(KEY + b"\n")
            with open(guest, "w") as f:
                f.write(GUEST)
            argv = ["console-boot.py", log, keyf, "--", sys.executable, guest, prompt, str(wrong), str(idle), str(quiet), *boot]
            with mock.patch.object(sys, "argv", argv):
                rc = mod.main()
            with open(log, "rb") as f:
                text = f.read()
        self.assertNotIn(KEY, text, "the passphrase is never in the log")
        return rc, text

    def test_kernel_prompt_typed_once_the_boot_lines_stop(self):
        # 1.5 s of boot lines after the prompt (uart0 among them): nothing is typed until they stop.
        boot = ["lpt0: <Printer> on ppbus0", "uart0: console (115200,n,8,1)"] + ["cd0: Medium not present"] * 13
        rc, _ = self.run_guest("Enter passphrase for vtbd0p4: ", quiet=0.5, boot=boot)
        self.assertEqual(rc, 0)

    def test_wrong_key_and_prompt_within_the_guard_typed_again(self):
        rc, text = self.run_guest("Enter passphrase for vtbd0p4: ", wrong=1)
        self.assertEqual(rc, 0)
        self.assertIn(b"Tries left: 2.", text)

    def test_retyping_stops_before_the_last_try(self):
        # Wrong every time: typed at the first prompt and at "Tries left: 2", not at "Tries left: 1".
        rc, text = self.run_guest("Enter passphrase for vtbd0p4: ", wrong=3, idle=3.0)
        self.assertIn(b"Tries left: 1.", text)
        self.assertEqual(rc, 12)

    def test_loader_lua_prompt(self):
        rc, _ = self.run_guest("\x1b[H\x1b[J\x1b[25;1HGELI Passphrase: ")
        self.assertEqual(rc, 0)

    def test_decrypt_keyctls_prompt(self):
        # MX Linux 25.4 with two LUKS volumes (docs/design/mx.md): cryptroot runs crypttab's
        # keyscript, whose words these are; a wrong key gets them again.
        mx = "Caching passphrase for luks-1b2c3d4e-5f60-4718-92a3-b4c5d6e7f809: "
        self.assertEqual(self.run_guest(mx)[0], 0)
        self.assertEqual(self.run_guest(mx, wrong=1)[0], 0)
        prompt = load().PROMPT
        # /home's volume, opened from the keyring, asks nothing; nor is the prompt one once
        # something else has come after it.
        for text in ("Using cached passphrase for luks-1b2c3d4e-5f60-4718-92a3-b4c5d6e7f809.\n",
                     mx + "\nluks-1b2c3d4e-5f60-4718-92a3-b4c5d6e7f809: opening\n"):
            self.assertIsNone(prompt.search(text.encode()), text)
        # The prompts it knew before are known as they were.
        for text in ("Please unlock disk vda3_crypt: ", "GELI Passphrase for disk0p4 ", "GELI Passphrase: ",
                     "\nPassphrase: ", "Enter passphrase for hd0,gpt2 (x): ", "Please enter recovery key for disk root: "):
            self.assertIsNotNone(prompt.search(text.encode()), text)
        self.assertIsNone(prompt.search(b"no passphrase: here"))

    def test_debian_prompt_again_within_the_guard(self):
        rc, _ = self.run_guest("Please unlock disk sda3_crypt: ", wrong=1)
        self.assertEqual(rc, 0)


if __name__ == "__main__":
    unittest.main()
