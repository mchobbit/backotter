"""backshot1's drive check (README.md, "The drive's check"; docs/design/nobara.md,
"Worth watching": bit flips in g3's staged bs1-to-stick, 2026-12-20).

stage writes backshot1/SHA256SUMS, the controller's hashes of the scripts,
bs1.conf and bin/ it sent (never keys/), and reads the drive's copies back with
the page cache dropped; to-stick and phase2 (so each cycle round) and the
drive-check word compare the drive's files with this checkout before any of
them runs, and stop, nothing changed, naming the files.

No network, no machine: test_bs1_steps's fake ssh, with stage's commands and
drive_check's script run for real against the drive at T/drive (scp copies),
and T/drop_caches the kernel's."""

import hashlib
import io
import os
import shutil
import sys
import tarfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_steps as S  # noqa: E402  (its Case: the driver in a repo, a drive at T/drive)

TB = S.TB
A100, RUN = TB.A100, TB.RUN
exe = TB.exe

# scp, for real: the files after the options to root@HOST:DEST's DEST.
SCP = r"""#!/bin/bash
echo "scp $*" >>"$T/log"
files=()
while [ $# -gt 1 ]; do
    case $1 in -q) shift ;; -o|-i) shift 2 ;; *) files+=("$1"); shift ;; esac
done
cp "${files[@]}" "${1#*:}" || exit 1
# A bit flipped on the way (T/flip-on-scp names the file).
if [ -s "$T/flip-on-scp" ]; then
    f=$(cat "$T/flip-on-scp")
    for x in "${files[@]}"; do
        [ "${x##*/}" = "$f" ] || continue
        to=${1#*:}; [ -d "$to" ] && to=$to/$f
        sed -i.flip '1,3s/i/b/' "$to" && rm -f "$to.flip"
    done
fi
"""
# stage's own commands on the drive, for real (the others: test_bs1_testbeds's).
STAGE_REAL = r"""case $l in
*"/backshot1/SHA256SUMS'"|*SHA256SUMS.tmp*) echo "$who sums" >>"$T/log"; bash -c "$l"; exit ;;
# stage --rescue's tree, kept as T/stage.tar and put on the drive.
*'tar -xpf - -C $d/backshot1'*) echo "$who stagetar" >>"$T/log"; tee "$T/stage.tar" | tar -xf - -C "$T/drive/backshot1"; exit ;;
esac
"""


def sha(b):
    return hashlib.sha256(b).hexdigest()


class Case(S.Case):
    def setUp(self):
        super().setUp()
        exe(self.t / "bin/scp", SCP)
        s = (self.t / "bin/ssh").read_text()
        anchor = "case $l in\n*'|| exit 96')"
        assert anchor in s
        exe(self.t / "bin/ssh", s.replace(anchor, STAGE_REAL + anchor, 1))
        (self.t / "stage-for-real").touch()
        (self.t / "drive-check-real").touch()
        (self.t / "drop_caches").write_text("0\n")
        # to-stick's wait for a stick that never comes, minutes in a few looks.
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 300))\n')

    def stage(self, *extra, **env):
        self.machine("a100.local", A100)
        r, log = self.go("stage", *extra, "TOOLS", **env)
        return r, log

    def sums(self):
        out = {}
        for line in (self.drive / "SHA256SUMS").read_text().splitlines():
            h, p = line.split("  ", 1)
            out[p] = h
        return out

    def flip(self, name):
        f = self.drive / name
        b = bytearray(f.read_bytes())
        i = b.index(b"fi")
        b[i] = ord("b")     # 'fi' -> 'bi', as on g3
        f.write_bytes(bytes(b))

    def staged(self):
        r, log = self.stage()
        self.assertEqual(r.returncode, 0, r.stderr)
        (self.t / "drop_caches").write_text("0\n")
        return log

    def to_stick(self):
        (self.t / "stays").touch()      # no stick comes: to-stick ends waiting for it
        (self.t / "looks").unlink(missing_ok=True)
        return self.go("to-stick")

    def boot_vars(self, log):
        """The lines that run the drive's bs1-to-stick (BootNext and the rest)."""
        return [ln for ln in log if 'bs1-to-stick"' in ln]


class Stage(Case):
    def test_writes_the_manifest_and_reads_it_back(self):
        log = self.staged()
        sums = self.sums()
        # The controller's hashes of the sources, each equal to the drive's copy.
        for p, h in sums.items():
            self.assertEqual(sha((self.drive / p).read_bytes()), h, p)
        self.assertEqual(sums["bin/bko-holt"], sha((self.t / "TOOLS/bko-holt").read_bytes()))
        self.assertEqual(sums["bs1-restore"], sha((self.here / "bs1-restore").read_bytes()))
        self.assertIn("bs1.conf", sums)
        # Read back after the manifest is written, as root, with the cache dropped.
        self.assertLess(log.index("root@a100.local sums"), log.index("root@a100.local drivecheck"))

    def test_drops_the_page_cache(self):
        self.stage()
        self.assertEqual((self.t / "drop_caches").read_text(), "3\n")

    def test_keys_never_in_the_manifest(self):
        self.staged()
        text = (self.drive / "SHA256SUMS").read_text()
        self.assertFalse([p for p in self.sums() if p.startswith("keys/") or "/keys/" in p], text)
        for k in (self.t / "keys").iterdir():
            self.assertNotIn(sha(k.read_bytes()), text, k.name)

    def test_the_manifest_is_what_scp_sent(self):
        """stage_list's scp list is stage's scp lines, exactly."""
        log = self.staged()
        sent = set()
        for ln in log:
            if not ln.startswith("scp "):
                continue
            words = ln.split()
            dest = words[-1].split(":", 1)[1]
            if dest.endswith("/backshot1/"):
                sent |= {Path(w).name for w in words[1:-1] if w.startswith("/") and not w.endswith(("id_ed25519", ".pub", "_key"))}
            elif dest.endswith("/backshot1/bin/"):
                sent |= {"bin/" + Path(w).name for w in words[1:-1] if w.startswith(str(self.t / "TOOLS"))}
            elif dest.endswith("/backshot1/bs1.conf"):
                sent.add("bs1.conf")
        self.assertEqual(set(self.sums()), sent)

    def test_a_flip_on_the_way_fails_stage(self):
        (self.t / "flip-on-scp").write_text("bs1-restore")
        r, _ = self.stage()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("differ from what stage sent", r.stderr)
        self.assertIn("bs1-restore", r.stderr)
        self.assertIn("staged, but the drive's copies aren't what was sent", r.stderr)

    def test_rescue_tree_has_the_manifest_without_keys(self):
        self.machine("192.0.2.54", A100)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")
        r, log = self.go("stage", "--rescue", "TOOLS")
        self.assertEqual(r.returncode, 0, r.stderr)
        with tarfile.open(self.t / "stage.tar") as t:
            names = {n.lstrip("./") for n in t.getnames()}
            text = t.extractfile("./SHA256SUMS").read().decode()
            files = {n for n in names if t.getmember("./" + n).isfile()}
        sums = dict(reversed(ln.split("  ", 1)) for ln in text.splitlines())
        self.assertFalse([p for p in sums if p.startswith("keys/")])
        # stage_list's tree list is stage_tree's files, exactly.
        self.assertEqual(set(sums), {f for f in files if not f.startswith("keys/") and f != "SHA256SUMS"})
        for p in ("bs1-lane", "bs1-common-freebsd", "bs1-tools", "bin/rustic-bko", "bs1.conf"):
            self.assertIn(p, sums)
        # Read back through the stick, after the tree landed.
        self.assertLess(log.index("backotter@192.0.2.54 stagetar"), log.index("backotter@192.0.2.54 drivecheck"))


class ToStick(Case):
    def test_a_match_goes_on(self):
        self.staged()
        r, log = self.to_stick()
        self.assertNotIn("SHA256SUMS", r.stderr)
        self.assertTrue(self.boot_vars(log), log)
        self.assertLess(log.index("root@a100.local drivecheck"), log.index(self.boot_vars(log)[0]))
        self.assertEqual((self.t / "drop_caches").read_text(), "3\n")

    def test_a_flipped_byte_stops_before_any_boot_variable(self):
        self.staged()
        self.flip("bs1-to-stick")
        r, log = self.to_stick()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertEqual(self.boot_vars(log), [], log)
        self.assertIn("differ from what stage sent and from this checkout", r.stderr)
        self.assertIn(": bs1-to-stick\n", r.stderr)
        self.assertIn("not booting the stick", r.stderr)
        self.assertIn("backshot1 stage TOOLS_DIR", r.stderr)
        self.assertIn("nothing changed", r.stderr)

    def test_a_flipped_tool_stops_it(self):
        self.staged()
        p = self.drive / "bin/rustic-bko"
        p.write_bytes(p.read_bytes() + b"\x00")
        r, log = self.to_stick()
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.boot_vars(log), [])
        self.assertIn("bin/rustic-bko", r.stderr)

    def test_a_checkout_changed_since_stage(self):
        self.staged()
        src = self.here / "bs1-efi"
        text = src.read_text()
        src.unlink()
        src.write_text(text + "# changed\n")
        r, log = self.to_stick()
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.boot_vars(log), [])
        self.assertIn("as staged, but this checkout's have changed since: bs1-efi", r.stderr)

    def test_no_manifest(self):
        self.staged()
        (self.drive / "SHA256SUMS").unlink()
        r, log = self.to_stick()
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.boot_vars(log), [])
        self.assertIn("no backshot1/SHA256SUMS", r.stderr)

    def test_missing_and_damaged_names(self):
        self.staged()
        (self.drive / "bs1-hold").unlink()
        with open(self.drive / "SHA256SUMS", "a") as f:
            f.write("0" * 64 + "  bs1-nosuch\n")
        r, log = self.to_stick()
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.boot_vars(log), [])
        self.assertIn("the drive hasn't: bs1-hold", r.stderr)
        self.assertIn("no stage puts them there (a damaged SHA256SUMS?): bs1-nosuch", r.stderr)

    def test_files_stage_doesnt_send_are_not_checked(self):
        """The Linux stage sends no bs1-lane: an old one on the drive is no matter."""
        self.staged()
        self.assertNotIn("bs1-lane", self.sums())
        (self.drive / "bs1-lane").write_text("# an old copy\n")
        r, log = self.to_stick()
        self.assertTrue(self.boot_vars(log), r.stderr)

    def test_mybig512s_conf(self):
        """drive-label mybig512's bs1.conf: the staged one kept as .own."""
        self.staged()
        conf = self.drive / "bs1.conf"
        own = conf.read_text()
        (self.drive / "bs1.conf.own").write_text(own)
        conf.write_text("".join(ln + "\n" for ln in own.splitlines() if not ln.startswith("BACKUP_LABEL=")) + "BACKUP_LABEL=mybig512\n")
        r, log = self.to_stick()
        self.assertTrue(self.boot_vars(log), r.stderr)
        (self.drive / "bs1.conf.own").write_text(own + "X=1\n")
        r, log = self.to_stick()
        self.assertEqual(self.boot_vars(log), [])
        self.assertIn(": bs1.conf\n", r.stderr)


class Phase2(Case):
    def on_stick(self):
        shutil.move(self.t / "m/a100.local", self.t / "m/192.0.2.54")
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")

    def test_a_match_restores(self):
        self.staged()
        self.on_stick()
        r, log = self.go("phase2", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        start = [ln for ln in log if "bs1-restore" in ln and "--detach" in ln]
        self.assertTrue(start, log)
        self.assertLess(log.index("backotter@192.0.2.54 drivecheck"), log.index(start[0]))

    def test_a_flipped_restore_isnt_run(self):
        self.staged()
        self.on_stick()
        self.flip("bs1-restore")
        r, log = self.go("phase2", RUN)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse([ln for ln in log if "bs1-restore" in ln or "bs1-list" in ln], log)
        self.assertIn("not restoring", r.stderr)
        self.assertIn(": bs1-restore\n", r.stderr)


class Word(Case):
    def test_drive_check(self):
        self.staged()
        r, log = self.go("drive-check")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("root@a100.local drivecheck", log)
        self.assertRegex(r.stderr, r"the drive's \d+ staged files are this checkout's, as stage sent them \(host\)")
        self.flip("bs1-common")
        r, _ = self.go("drive-check")
        self.assertEqual(r.returncode, 1)
        self.assertIn(": bs1-common\n", r.stderr)
        self.assertIn("backshot1 stage TOOLS_DIR", r.stderr)
        self.assertEqual(self.go("drive-check", "x")[0].returncode, 2)


class Text(unittest.TestCase):
    def test_posix_and_documented(self):
        drv = (TB.BS1 / "backshot1").read_text()
        self.assertIn("backshot1 drive-check", drv)
        readme = (TB.BS1 / "README.md").read_text()
        i = readme.find("### The drive's check")
        self.assertGreater(i, 0, "README.md has no \"The drive's check\"")
        self.assertTrue("2026-12-20" in readme[i:i + 3000] and "SHA256SUMS" in readme[i:i + 3000])


if __name__ == "__main__":
    unittest.main()
