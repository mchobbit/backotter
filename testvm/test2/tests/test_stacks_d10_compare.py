"""stick-stacks D10's stacks-d10-compare.py (docs/design/stick-stacks.md), check 3: of the
old restore's differences from the new one, what lies in an ESP, what load's boot stage
writes in every restore (judge.py's BOOT_STAGE, as each run's fsjudge excuses it) and what
the two sources already differed in are not D10's; anything else is.  (The 2026-12-10 farm
run: 351 such differences outside the ESPs, all boot-stage rewrites, the two source boots'
churn and load's own log.)  No farm, no guests: small hand-made records."""

import contextlib
import importlib.util
import io
import json
import os
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(os.path.dirname(os.path.dirname(HERE)), "realworld", "stacks-d10-compare.py")
spec = importlib.util.spec_from_file_location("stacks_d10_compare", TOOL)
d10 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(d10)


def entry(kind="file", mtime=1, sha="ab"):
    e = {"type": kind, "mode": 0o644 if kind == "file" else 0o755, "uid": 0, "gid": 0, "mtime": mtime,
         "atime": 1, "xattrs": {}}
    if kind == "file":
        e.update(size=3, sha256=sha, holes=False, hole_blocks=0)
    return e


def tree(over=None) -> dict:
    """A small debian13-stack-like tree; over: path -> (mtime, sha) for a file, mtime for a dir."""
    t = {"": entry("dir"), "boot": entry("dir"), "boot/grub": entry("dir"), "boot/grub/grub.cfg": entry(),
         "boot/initrd.img-6.12": entry(), "boot/efi": entry("dir"), "boot/efi/EFI/debian/grubx64.efi": entry(),
         "boot/efi2": entry("dir"), "boot/efi2/EFI/debian/grubx64.efi": entry(), "var": entry("dir"),
         "var/log": entry("dir"), "var/log/wtmp": entry(), "var/log/bko-holt": entry("dir"),
         "var/log/bko-holt/load.log": entry(), "etc": entry("dir"), "etc/fstab": entry()}
    for p, v in (over or {}).items():
        t[p] = entry("dir", v) if t[p]["type"] == "dir" else entry("file", *v)
    return t


ESP_DUMPS = [{"partuuid": "a", "mounted_at": "/boot/efi"}, {"partuuid": "b", "mounted_at": "/boot/efi2"}]


def run_dir(base: str, name: str, src: dict, dst: dict, esps: list) -> str:
    r = os.path.join(base, name)
    os.makedirs(os.path.join(r, "dumps"))
    with open(os.path.join(r, "report.txt"), "w") as f:
        f.write("RESULT: PASS\n")
    for n, rec in (("src-meta", src), ("dst-meta", dst)):
        with open(os.path.join(r, f"{n}.json"), "w") as f:
            json.dump(rec, f)
    with open(os.path.join(r, "dumps", "src.json"), "w") as f:
        json.dump({"boot": {"esps": esps}}, f)
    return r


class SortDifferences(unittest.TestCase):
    MOUNTS = ["/boot/efi2", "/boot/efi"]

    def sort(self, diff, src_diff=None):
        return d10.sort_differences(diff, src_diff, self.MOUNTS, d10.load_judge().BOOT_STAGE)

    def test_boot_stage_rewrites_and_loads_log_are_not_d10s(self):
        b = self.sort({"mtime": ["boot/grub/grub.cfg", "boot/initrd.img-6.12", "var/log/bko-holt/load.log"],
                       "content": ["boot/initrd.img-6.12", "var/log/bko-holt/load.log"],
                       "mtime (dirs)": ["boot", "boot/grub", "var/log/bko-holt"]}, {})
        self.assertEqual(b["unexpected"], {})
        self.assertEqual(sum(map(len, b["boot stage"].values())), 8)

    def test_what_the_sources_differ_in_is_not_d10s(self):
        b = self.sort({"content": ["var/log/wtmp"], "mtime (dirs)": [""]},
                      {"content": ["var/log/wtmp"], "mtime (dirs)": [""], "mtime": ["var/log/wtmp"]})
        self.assertEqual(b["unexpected"], {})
        self.assertEqual(b["sources"], {"content": ["var/log/wtmp"], "mtime (dirs)": [""]})

    def test_esp_paths_are_expected_and_atimes_ignored(self):
        b = self.sort({"mtime": ["boot/efi/EFI/debian/grubx64.efi", "boot/efi2/EFI/debian/grubx64.efi"],
                       "atime": ["etc/fstab"]}, {})
        self.assertEqual(b["esp"], {"mtime": ["boot/efi/EFI/debian/grubx64.efi", "boot/efi2/EFI/debian/grubx64.efi"]})
        self.assertEqual(b["unexpected"], {})

    def test_anything_else_still_counts(self):
        # etc/fstab: no boot-stage rule; the sources agree there; a mode the boot stage
        # never changes in /boot/grub; a source difference of another kind.
        b = self.sort({"content": ["etc/fstab"], "mode": ["boot/grub/grub.cfg"], "owner": ["var/log/wtmp"]},
                      {"content": ["var/log/wtmp"]})
        self.assertEqual(b["unexpected"], {"content": ["etc/fstab"], "mode": ["boot/grub/grub.cfg"],
                                           "owner": ["var/log/wtmp"]})

    def test_no_source_records_excuses_nothing_as_the_sources(self):
        b = self.sort({"content": ["var/log/wtmp"]}, None)
        self.assertEqual(b["unexpected"], {"content": ["var/log/wtmp"]})


class Main(unittest.TestCase):
    def compare(self, old_src, old_dst, new_src, new_dst):
        with tempfile.TemporaryDirectory() as t:
            o = run_dir(t, "old", old_src, old_dst, list(reversed(ESP_DUMPS)))
            n = run_dir(t, "new", new_src, new_dst, ESP_DUMPS)
            js = os.path.join(t, "out.json")
            argv = d10.sys.argv
            d10.sys.argv = ["stacks-d10-compare.py", o, n, "--json", js]
            try:
                with contextlib.redirect_stdout(io.StringIO()) as so:
                    rc = d10.main()
            finally:
                d10.sys.argv = argv
            with open(js) as f:
                return rc, json.load(f), so.getvalue()

    def test_the_2026_12_10_run_shape_passes_check_3(self):
        # Two source boots apart (wtmp, the root dir), each restore's boot stage at its own
        # time (grub.cfg, the initrd, /boot, load.log), the ESPs' loaders' times.
        old_src = tree({"var/log/wtmp": (1, "w1")})
        new_src = tree({"var/log/wtmp": (2, "w2"), "": 5})
        stage = {"boot/grub/grub.cfg": (7, "ab"), "boot/initrd.img-6.12": (7, "i1"), "boot": 7,
                 "var/log/bko-holt/load.log": (7, "l1"), "boot/efi/EFI/debian/grubx64.efi": (7, "ab")}
        old_dst = tree({"var/log/wtmp": (1, "w1"), **stage})
        new_dst = tree({"var/log/wtmp": (2, "w2"), "": 5, "boot/grub/grub.cfg": (9, "ab"),
                        "boot/initrd.img-6.12": (9, "i2"), "boot": 9, "var/log/bko-holt/load.log": (9, "l2"),
                        "boot/efi/EFI/debian/grubx64.efi": (9, "ab")})
        rc, js, text = self.compare(old_src, old_dst, new_src, new_dst)
        self.assertTrue(js["checks"]["restored trees"]["ok"], text)
        self.assertEqual(js["fsmeta"]["unexpected"], {})

    def test_a_restore_difference_outside_the_esps_fails_check_3(self):
        old_dst = tree({"etc/fstab": (1, "f1")})
        new_dst = tree({"etc/fstab": (1, "f2")})
        rc, js, text = self.compare(tree(), old_dst, tree(), new_dst)
        self.assertFalse(js["checks"]["restored trees"]["ok"], text)
        self.assertEqual(js["fsmeta"]["unexpected"]["content"]["examples"], ["etc/fstab"])
        self.assertEqual(rc, 1)


if __name__ == "__main__":
    unittest.main()
