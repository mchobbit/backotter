"""BackShot1's FreeBSD functions (bs1-common-freebsd, docs/design/
freebsd-bs1.md) that decide what is backed up and what is held: check_coverage
by fstyp -u, hold_periodic's cron hold across overlapping scripts; and the
driver's guard before anything mounts the lane drive.  Fakes only, no root."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")
LIB = (BS1 / "bs1-common-freebsd").read_text()


def exe(p, text):
    p.write_text(text)
    p.chmod(0o755)


class Fakes(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-bsd-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def bash(self, script, lib=LIB):
        pre = 'set -uo pipefail\nHERE=/nonexistent\nsay() { echo "$*"; }\ndie() { echo "STOPPED: $*"; exit 1; }\n'
        return subprocess.run([BASH, "-c", pre + lib + "\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:{os.environ['PATH']}", "T": str(self.t)})


@unittest.skipUnless(BASH, "needs bash")
class Coverage(Fakes):
    """The disk: ESP, swap, zroot and whatever a test adds."""

    def setUp(self):
        super().setUp()
        # fstyp as FreeBSD's: zfs and geli only with -u, exit 1 for no type.
        exe(self.bin / "fstyp", """#!/bin/sh
u= l=
while [ $# -gt 1 ]; do case $1 in -u) u=1 ;; -l) l=1 ;; esac; shift; done
t=$(sed -n "s,^${1#/dev/} ,,p" "$T/types")
[ -n "$t" ] || exit 1
case $t in zfs*|geli*) [ -n "$u" ] || exit 1 ;; esac
if [ -n "$l" ]; then echo "$t"; else echo "${t%% *}"; fi
""")
        exe(self.bin / "gpart", """#!/bin/sh
[ "$1" = list ] && [ -e "$T/list-$2" ] || exit 1
echo Providers:
n=0
for p in $(cat "$T/list-$2"); do n=$((n + 1)); t=165; case $p in *:*) t=${p#*:} p=${p%%:*} ;; esac; echo "$n. Name: $p"; echo "   rawtype: $t"; done
echo Consumers:
""")
        exe(self.bin / "mount", "#!/bin/sh\nif [ -e \"$T/mounts\" ]; then cat \"$T/mounts\"; exit 0; fi\n"
                                "printf '/dev/nda0p1\\t/boot/efi\\tmsdosfs\\trw\\t2\\t2\\nzroot/ROOT/default\\t/\\tzfs\\trw\\t0\\t0\\n'\n")
        exe(self.bin / "sysctl", "#!/bin/sh\necho nda0\n")
        exe(self.bin / "glabel", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "zpool", """#!/bin/sh
case "$*" in *-vHP*) printf 'zroot\\n\\t/dev/nda0p3\\n' | sed 's,^\\t,,' ;; *) echo zroot ;; esac
""")
        exe(self.bin / "zfs", '#!/bin/sh\ncat "$T/zfs"\n')
        self.types({})
        self.parts(nda0=["nda0p1", "nda0p2", "nda0p3"])
        self.zfs([])

    def types(self, more):
        t = {"nda0p1": "msdosfs EFISYS", "nda0p3": "zfs zroot", **more}
        (self.t / "types").write_text("".join(f"{k} {v}\n" for k, v in t.items()))

    def parts(self, **lists):
        for k, v in lists.items():
            (self.t / f"list-{k}").write_text(" ".join(v))

    def zfs(self, more):
        rows = [("zroot", "yes", "on", "/zroot", 98304), ("zroot/ROOT", "no", "on", "none", 98304),
                ("zroot/usr", "no", "off", "/usr", 98304), ("zroot/ROOT/default", "yes", "noauto", "/", 5 << 30)] + more
        (self.t / "zfs").write_text("".join("\t".join(map(str, r)) + "\n" for r in rows))

    def stops(self, why):
        r = self.bash("check_coverage nda0; echo covered")
        self.assertIn("STOPPED: ", r.stdout, r.stderr)
        self.assertIn(why, r.stdout)

    def test_bsdinstalls_zfs_passes(self):
        r = self.bash("check_coverage nda0; echo covered")
        self.assertEqual(r.stdout, "covered\n", r.stderr)

    def test_unimported_pool(self):
        self.parts(nda0=["nda0p1", "nda0p3", "nda0p4"])
        self.types({"nda0p4": "zfs tank"})
        self.stops("nda0p4 holds the ZFS pool tank, which isn't imported")

    def test_unattached_geli(self):
        self.parts(nda0=["nda0p1", "nda0p3", "nda0p4"])
        self.types({"nda0p4": "geli"})
        self.stops("nda0p4 is GELI and isn't attached")

    def test_another_file_system(self):
        self.parts(nda0=["nda0p1", "nda0p3", "nda0p4"])
        self.types({"nda0p4": "ext2fs old"})
        self.stops("/dev/nda0p4 holds ext2fs")

    def test_unmounted_ufs_in_a_slices_label(self):
        self.parts(nda0=["nda0s1"], nda0s1=["nda0s1a", "nda0s1d"])
        self.types({"nda0s1d": "ufs"})
        self.stops("/dev/nda0s1d (ufs) isn't mounted")

    def test_canmount_off_with_data(self):
        self.zfs([("zroot/data", "no", "off", "/data", 5 << 20)])
        self.stops("the ZFS dataset zroot/data")

    def test_inactive_be(self):
        self.zfs([("zroot/ROOT/old", "no", "noauto", "/", 5 << 30)])
        self.stops("an inactive boot environment?")

    # MidnightBSD 4.1's mount -p (X13, 2026-12-28): spaces as they are; a
    # source of 24 bytes and more is followed by a space, not a tab.
    SPACED = ("zroot/ROOT/default\t/\t\t\tzfs\trw,noatime,nfsv4acls \t0 0\n"
              "/dev/nda0p1\t\t/boot/efi\tmsdosfs\trw\t\t0 0\n"
              "zroot/srv/spaced\t/srv/My Files & more\tzfs\trw,nfsv4acls \t0 0\n"
              "zroot/home/a rather long name /home/a rather long name zfs\trw \t0 0\n")

    def test_a_mount_point_with_spaces_is_in_the_tree(self):
        """/srv/My Files read as /srv/My of type "Files": not in the backup,
        and nothing said so."""
        (self.t / "mounts").write_text(self.SPACED)
        r = self.bash("REAL_FS='ufs|zfs|msdosfs'; on_disk() { return 0; }; internal_mounts nda0; "
                      "bsd_mounted '/srv/My Files & more' && echo mounted; bsd_mounted /srv/My || echo not", LIB)
        self.assertEqual(r.stdout, "/\t/\tzfs\n/boot/efi\t/boot/efi\tmsdosfs\n"
                                   "/home/a rather long name\t/home/a rather long name\tzfs\n"
                                   "/srv/My Files & more\t/srv/My Files & more\tzfs\nmounted\nnot\n", r.stderr)

    def test_a_file_system_on_a_volume_stops(self):
        (self.t / "mounts").write_text(self.SPACED + "/dev/zvol/zroot/ufsvol\t/srv2/zvol\tufs\trw\t\t1 1\n")
        self.stops("/srv2/zvol is on the ZFS volume zroot/ufsvol, which BackShot1's backup leaves out")

    ESP = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
    ROOT_ONLY = "zroot/ROOT/default\t/\tzfs\trw\t0\t0\n"

    def test_unmounted_esp_is_kept_as_an_image(self):
        """GhostBSD's stock install (F13): the ESP in no fstab line, so not
        mounted; bko-holt's dump keeps it as an image (bsd_esp_images checks
        the layout), so it is let by, and said; on MBR by type 239 too."""
        (self.t / "mounts").write_text(self.ROOT_ONLY)
        for esp in (self.ESP, self.ESP.upper(), "239"):
            self.parts(nda0=[f"nda0p1:{esp}", "nda0p2", "nda0p3"])
            r = self.bash("check_coverage nda0; echo covered")
            self.assertEqual(r.stdout, "/dev/nda0p1 (msdosfs, an ESP) isn't mounted, so it isn't in the backup: "
                                       "kept as an image by bko-holt\ncovered\n", r.stderr)

    def test_unmounted_fat_elsewhere_stops(self):
        """A FAT that isn't on an EFI system partition, unmounted, still stops it."""
        (self.t / "mounts").write_text(self.ROOT_ONLY)
        for t in ("516e7cb6-6ecf-11d6-8ff8-00022d09712b", "12"):
            self.parts(nda0=[f"nda0p1:{t}", "nda0p2", "nda0p3"])
            self.stops("/dev/nda0p1 (msdosfs) isn't mounted")

    def test_unmounted_ufs_on_an_esp_type_stops(self):
        (self.t / "mounts").write_text(self.ROOT_ONLY)
        self.parts(nda0=[f"nda0p1:{self.ESP}", "nda0p2", "nda0p3"])
        self.types({"nda0p1": "ufs"})
        self.stops("/dev/nda0p1 (ufs) isn't mounted")

    def test_mounted_esp_says_nothing(self):
        self.parts(nda0=[f"nda0p1:{self.ESP}", "nda0p2", "nda0p3"])
        r = self.bash("check_coverage nda0; echo covered")
        self.assertEqual(r.stdout, "covered\n", r.stderr)


def layout(*parts, fstab=None):
    import json
    storage = {"disks": [{"name": "nda0", "partitions": list(parts)}]}
    if fstab is not None:
        storage["fstab"] = fstab
    return json.dumps({"storage": storage})


# bsdinstall's ESP line, as the dump has it.
FSTAB_ESP = [{"spec": "/dev/gpt/efiboot0", "file": "/boot/efi", "type": "msdosfs", "resolves_to": "nda0p1"}]


def esp(name="nda0p1", uuid="AAAA0000-0000-4000-8000-000000000001", mounted=(), content="vfat", **kw):
    return {"name": name, "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "uuid": uuid,
            "content": {"type": content} if content else None, "mounted_at": list(mounted), **kw}


@unittest.skipUnless(BASH, "needs bash")
class EspImages(Fakes):
    """bsd_esp_images: an unmounted ESP must be in the layout as its image
    (else the restore would make it empty); bsd_esp_images_same: verify's
    check that it came back byte for byte."""

    IMG = [{"offset": 0, "b64": "6zyQ"}, {"offset": 4096, "b64": "QlRYQlRY"}]

    def images(self, text):
        (self.t / "l.json").write_text(text)
        return self.bash('bsd_esp_images "$T/l.json"; echo "rc $?"')

    def test_kept(self):
        r = self.images(layout(esp(esp_image=self.IMG), {"name": "nda0p2", "type": "516e7cba-6ecf-11d6-8ff8-00022d09712b"}))
        self.assertEqual(r.stdout, "nda0p1: the ESP, not mounted: kept as an image by bko-holt (9 bytes in 2 runs), "
                                   "written back with the table\nrc 0\n", r.stderr)

    def test_mounted_or_no_fat_says_nothing(self):
        r = self.images(layout(esp(mounted=["/boot/efi"]), esp("nda0p2", content=None), fstab=FSTAB_ESP))
        self.assertEqual(r.stdout, "rc 0\n", r.stderr)
        # An fstab line at its mount point that the dump couldn't resolve
        # is enough: the restore mounts it from there.
        r = self.images(layout(esp(mounted=["/boot/efi"]), fstab=[{"spec": "/dev/x", "file": "/boot/efi"}]))
        self.assertEqual(r.stdout, "rc 0\n", r.stderr)

    def test_mounted_by_hand_stops(self):
        """Mounted with no fstab line for it (by hand): no image, and the
        restore mounts only what fstab lists, so it would come back empty."""
        for fstab in (None, [], [{"spec": "/dev/nda0p3", "file": "none", "type": "swap", "resolves_to": "nda0p3"}],
                      [{**FSTAB_ESP[0], "resolves_to": "nda1p1", "file": "/boot/efi1"}]):
            r = self.images(layout(esp(mounted=["/mnt/esp"]), fstab=fstab))
            self.assertTrue(r.stdout.endswith("rc 1\n"), f"{fstab}: {r.stdout}{r.stderr}")
            self.assertIn("nda0p1 (an ESP) is mounted at /mnt/esp, but not from fstab", r.stdout)
            self.assertIn("unmount it, or add it to fstab", r.stdout)

    def test_kept_fat_or_raw_says_which(self):
        """bko-holt since 2026-12-18 says what it kept (esp_image_format):
        a FAT's metadata and allocated clusters, or the whole partition."""
        fat = {"version": 2, "kind": "fat", "fat": "FAT32", "allocated_clusters": 301, "stored_bytes": 9, "crc32": 1}
        r = self.images(layout(esp(esp_image=self.IMG, esp_image_format=fat)))
        self.assertEqual(r.stdout, "nda0p1: the ESP, not mounted: kept as an image by bko-holt (9 bytes in 2 runs: "
                                   "its FAT32's metadata and 301 allocated clusters, free clusters written as zeros), "
                                   "written back with the table\nrc 0\n", r.stderr)
        raw = {"version": 2, "kind": "raw", "why": "a cluster chain loops", "stored_bytes": 9, "crc32": 1}
        r = self.images(layout(esp(esp_image=self.IMG, esp_image_format=raw)))
        self.assertIn("(9 bytes in 2 runs: the whole partition (a cluster chain loops))", r.stdout)

    def test_no_image_stops(self):
        for kw, why in (({"esp_image_too_big": True}, "more than bko-holt's 64 MiB of it isn't zeros"),
                        ({"esp_image_too_big": True, "esp_image_format": {"version": 2, "kind": "fat", "fat": "FAT16"}},
                         "more than bko-holt's 64 MiB of it is in use (its FAT16's metadata and allocated clusters)"),
                        ({"esp_image_too_big": True, "esp_image_format": {"version": 2, "kind": "raw", "why": "it is NTFS or exFAT, not FAT"}},
                         "more than bko-holt's 64 MiB of it isn't zeros (kept whole: it is NTFS or exFAT, not FAT)"),
                        ({}, "bko-holt kept no image of it")):
            r = self.images(layout(esp(**kw)))
            self.assertTrue(r.stdout.endswith("rc 1\n"), r.stdout + r.stderr)
            self.assertIn(f"nda0p1 (an ESP) isn't mounted, so it isn't in the backup, and {why}", r.stdout)

    def test_mbr_esp(self):
        p = esp(esp_image=self.IMG)
        p["type"] = "0xef"
        self.assertIn("rc 0", self.images(layout(p)).stdout)
        self.assertIn("rc 1", self.images(layout({**p, "esp_image": None})).stdout)

    def same(self, before, after):
        (self.t / "b.json").write_text(before)
        (self.t / "a.json").write_text(after)
        return self.bash('bsd_esp_images_same "$T/b.json" "$T/a.json"; echo "rc $?"')

    def test_same_bytes(self):
        before = layout(esp(esp_image=self.IMG))
        r = self.same(before, layout(esp(uuid="aaaa0000-0000-4000-8000-000000000001", esp_image=self.IMG)))
        self.assertEqual(r.stdout, "nda0p1: the same bytes as the backup's image (2 runs)\nrc 0\n", r.stderr)
        r = self.same(before, layout(esp(esp_image=self.IMG[:1])))
        self.assertEqual(r.stdout, "nda0p1: its bytes differ from the backup's image (first at offset 4096)\nrc 1\n", r.stderr)
        # The same bytes cut into other runs are the same.
        split = [{"offset": 0, "b64": "6zyQ"}, {"offset": 4096, "b64": "QlRY"}, {"offset": 4099, "b64": "QlRY"}]
        r = self.same(before, layout(esp(esp_image=split)))
        self.assertEqual(r.stdout, "nda0p1: the same bytes as the backup's image (2 runs)\nrc 0\n", r.stderr)
        r = self.same(before, layout(esp(mounted=["/boot/efi"]), fstab=FSTAB_ESP))
        self.assertEqual(r.stdout, "nda0p1: the backup kept its image; the restored system's dump has none\nrc 1\n", r.stderr)
        # Another partition's GUID is no match.
        r = self.same(before, layout(esp(uuid="bbbb0000-0000-4000-8000-000000000002", esp_image=self.IMG)))
        self.assertIn("rc 1", r.stdout)
        # A FAT image of the restored ESP against the backup's whole-partition
        # one: what it holds must be the backup's; the backup's bytes it
        # doesn't hold (free clusters, now zeros) are no difference.
        fat = {"version": 2, "kind": "fat"}
        r = self.same(before, layout(esp(esp_image=self.IMG[:1], esp_image_format=fat)))
        self.assertEqual(r.stdout, "nda0p1: the restored ESP's FAT and allocated clusters are the backup's "
                                   "whole-partition image's bytes (1 runs; its free clusters now zeros)\nrc 0\n", r.stderr)
        r = self.same(before, layout(esp(esp_image=[{"offset": 0, "b64": "6zyR"}], esp_image_format=fat)))
        self.assertEqual(r.stdout, "nda0p1: its bytes differ from the backup's image (first at offset 2)\nrc 1\n", r.stderr)
        # Both FAT images: they must be the same bytes, free clusters and all.
        b2 = layout(esp(esp_image=self.IMG, esp_image_format=fat))
        r = self.same(b2, layout(esp(esp_image=self.IMG[:1], esp_image_format=fat)))
        self.assertIn("rc 1", r.stdout)
        r = self.same(b2, layout(esp(esp_image=self.IMG, esp_image_format=fat)))
        self.assertEqual(r.stdout, "nda0p1: the same bytes as the backup's image (2 runs, its FAT and allocated clusters)\nrc 0\n", r.stderr)
        # Nothing kept: nothing to compare.
        self.assertEqual(self.same(layout(esp(mounted=["/boot/efi"]), fstab=FSTAB_ESP), before).stdout, "rc 0\n")


@unittest.skipUnless(BASH, "needs bash")
class Disks(Fakes):
    """bsd_disks leaves out a da with no medium (a card reader's empty slot),
    so internal_disk, disk_of and bs1-restore's three-disk check never see it."""

    def setUp(self):
        super().setUp()
        exe(self.bin / "sysctl", "#!/bin/sh\necho da2 nda0 da1 da0\n")
        exe(self.bin / "diskinfo", """#!/bin/sh
for d; do :; done
d=${d#/dev/}
case $d in
da2) echo "diskinfo: /dev/da2: ioctl(DIOCGMEDIASIZE) failed, probably not a disk." >&2; exit 1 ;;
da1) echo "diskinfo: /dev/da1: Permission denied" >&2; exit 1 ;;
esac
printf '\t512\t# sectorsize\n\t%s\t# Disk ident.\n' "ID-$d"
""")

    def test_empty_slot_left_out(self):
        """da1's other failure keeps it in: only DIOCGMEDIASIZE means no medium."""
        r = self.bash("bsd_disks")
        self.assertEqual(r.stdout.split(), ["da0", "da1", "nda0"], r.stderr)

    def test_internal_disk_with_an_empty_slot(self):
        r = self.bash("INTERNAL_SERIAL=ID-nda0; internal_disk")
        self.assertEqual(r.stdout, "nda0\n", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class CronHold(Fakes):
    def setUp(self):
        super().setUp()
        exe(self.bin / "service", """#!/bin/sh
echo "$2" >>"$T/log"
case $2 in
onestatus) [ -e "$T/cron" ] ;;
onestop) rm "$T/cron" ;;
onestart) : >"$T/cron" ;;
esac
""")
        exe(self.bin / "lockf", '#!/bin/sh\nshift 2\nexec "$@"\n')
        # The child runs by hand: its command's arguments, kept.
        exe(self.bin / "daemon", '#!/bin/sh\nexit 0\n')
        self.lib = LIB.replace("CRON_HOLD=/var/run/bs1-cron", f"CRON_HOLD={self.t}/hold")
        assert self.lib != LIB
        (self.t / "cron").touch()

    def test_one(self):
        r = self.bash('hold_periodic why; cron_held && echo held; [ -e "$T/cron" ] || echo stopped\n'
                      'sh -c "$CRON_GIVE" x "$CRON_HOLD" $$; [ -e "$T/cron" ] && echo back; cron_held || echo free', self.lib)
        self.assertEqual(r.stdout.splitlines()[-4:], ["held", "stopped", "back", "free"], r.stdout + r.stderr)

    def test_the_second_keeps_it_stopped(self):
        """A second script within the first child's poll: its hold is its own."""
        first = subprocess.Popen(["sleep", "0"])
        first.wait()
        r = self.bash(f'mkdir -p "$CRON_HOLD"; sh -c "$CRON_TAKE" x "$CRON_HOLD" {first.pid}\n'
                      'hold_periodic two\n'
                      f'sh -c "$CRON_GIVE" x "$CRON_HOLD" {first.pid}; [ -e "$T/cron" ] || echo still stopped\n'
                      'sh -c "$CRON_GIVE" x "$CRON_HOLD" $$; [ -e "$T/cron" ] && echo back', self.lib)
        self.assertIn("holding cron", r.stdout)
        self.assertEqual(r.stdout.splitlines()[-2:], ["still stopped", "back"], r.stdout + r.stderr)

    def test_not_running_isnt_started(self):
        (self.t / "cron").unlink()
        r = self.bash('hold_periodic why; cron_held || echo free', self.lib)
        self.assertEqual(r.stdout, "cron isn't running: nothing to hold\nfree\n", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class CronAtBoot(Fakes):
    def test_every_pipe_survives_pipefail(self):
        """service -e goes on echoing after cron's line: grep -q would lose it."""
        text = (BS1 / "bs1-verify").read_text()
        m = re.search(r"^cron_at_boot=\n.*?^fi\n", text, re.M | re.S)
        exe(self.bin / "service", """#!/bin/sh
[ "$1" = -e ] || exit 0
echo /etc/rc.d/cron; sleep 0.3
i=0; while [ $i -lt 2000 ]; do echo /etc/rc.d/bgfsck || exit 1; i=$((i + 1)); done
""")
        r = self.bash("FREEBSD=1\ncron_held() { false; }\n" + m.group(0) + 'echo "at boot: $cron_at_boot"', lib="")
        self.assertEqual(r.stdout, "at boot: running\n", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class DriverGuard(unittest.TestCase):
    """Every step on the lane drive runs the guard, by the controller's conf,
    before DRIVE's fsck and mount."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-drv-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        (self.t / "keys").mkdir()
        for f in ("id_ed25519", "known_hosts"):
            (self.t / "keys" / f).write_text("x\n")
        (self.t / "state").mkdir()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nLANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        exe(self.t / "bin/ssh", """#!/bin/sh
for a; do l=$a; done
w=; for a; do case $a in root@*) w=host ;; backotter@*) w=rescue ;; esac; done
case $l in
*'|| exit 96') [ ! -e "$T/$w-down" ] || exit 255; [ ! -e "$T/$w-wrong" ] || exit 96 ;;     # has_disk
true) [ ! -e "$T/$w-down" ] || exit 255 ;;
'test ! -e /.disk/backotter.json') ;;     # host_seen: not a stick
*guard*) cat >/dev/null; echo "$w guard" >>"$T/log"; [ ! -e "$T/refuse" ] ;;
*fsck*) echo "$w drive" >>"$T/log" ;;
*) echo "$w other" >>"$T/log" ;;
esac
""")

    def run_it(self, *args):
        r = subprocess.run([BASH, str(BS1 / "backshot1"), *args], capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t)})
        log = self.t / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    def test_guard_goes_first(self):
        (self.t / "rescue-down").touch()     # (the stick, up, would be asked first)
        for args in (["adopt"], ["phase1"], ["preflight"], ["unlock"], ["list"], ["check-boot", "R"], ["verify", "R"]):
            with self.subTest(args=args):
                (self.t / "log").unlink(missing_ok=True)
                _, log = self.run_it(*args)
                self.assertIn("host drive", log)
                self.assertEqual(log[0], "host guard", log)

    def test_refused_touches_nothing(self):
        (self.t / "refuse").touch()
        for args in (["adopt"], ["phase1"], ["list"], ["plan", "R"]):
            with self.subTest(args=args):
                (self.t / "log").unlink(missing_ok=True)
                r, log = self.run_it(*args)
                self.assertNotEqual(r.returncode, 0)
                self.assertNotIn("host drive", log)

    def test_on_the_stick(self):
        (self.t / "host-down").touch()
        _, log = self.run_it("list")
        self.assertEqual(log, ["rescue guard", "rescue drive"])


@unittest.skipUnless(BASH, "needs bash")
class RunDir(unittest.TestCase):
    """bs1-backup --preflight's LUKS2 header directory, by the real bs1-common
    (and, with OSTYPE freebsd*, bs1-common-freebsd after it) and bs1-backup's
    own lines: under /var/run on FreeBSD, which has no /run (FreeBSD 15.1,
    2026-12-12: "mkdtemp failed on /run/bs1-hdr.XXXXXX"); under /run on Linux;
    in puppy_scratch's RO_MOUNTS on Puppy.  Only mktemp is faked."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-rundir-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.here = self.t / "backshot1"
        self.here.mkdir()
        shutil.copy(BS1 / "bs1-common-freebsd", self.here / "bs1-common-freebsd")
        # As root only: not here (these tests never run as root).
        common = (BS1 / "bs1-common").read_text()
        root = '[[ $EUID -eq 0 ]] || { echo "$0: run it as root" >&2; exit 2; }\n'
        self.assertIn(root, common)
        (self.here / "bs1-common").write_text(common.replace(root, ""))
        (self.here / "bs1.conf").write_text("SOURCE_HOST=x\nINTERNAL_SERIAL=X\nBACKUP_LABEL=BS1TEST\n")
        text = (BS1 / "bs1-backup").read_text()
        m = re.search(r"(?m)^ *hdr_at=.*\n(?:.*\n)*? *hdr=\$\(mktemp -d [^\n]*\n", text)
        self.assertIsNotNone(m, "bs1-backup's preflight no longer makes hdr_at's header directory with mktemp -d")
        self.snippet = m.group(0)
        self.assertLess(text.index(self.snippet), text.index('"$BIN/bko-holt" dump --only-disk "$disk" $(dump_flags "$hdr")'))

    def run_bs1(self, ostype, script, puppy=False):
        st = self.t / "PUPSTATE"
        if puppy:
            st.write_text("PUPMODE=12\n")
        # BS1_TOOLS empty and no lane marker: bs1-common-freebsd adds no tool root.
        pre = (f'OSTYPE={ostype}\n. "{self.here}/bs1-common"\nPUPSTATE="{st}"\n'
               'mktemp() { echo "mktemp $*" >&2; printf "%s\\n" "${@: -1}"; }\n'
               'puppy_scratch() { echo "puppy_scratch $1" >&2; }\n')
        return subprocess.run([BASH, "-c", pre + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": os.environ["PATH"], "HOME": str(self.t)})

    def test_freebsd_under_var_run(self):
        r = self.run_bs1("freebsd15.1", self.snippet + 'echo "$hdr"')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout, "/var/run/bs1-hdr.XXXXXX\n", r.stderr)
        self.assertNotIn("puppy_scratch", r.stderr)

    def test_freebsd_nothing_under_run(self):
        # Every directory bs1-common's names for a run's own things, as
        # bs1-common-freebsd leaves them: none under /run.
        r = self.run_bs1("freebsd15.1", 'printf "%s\\n" "$SYS_RUN" "$TREE" "$RO_MOUNTS" "$UNLOCK_MARK"')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.split(), ["/var/run", "/var/run/bs1-src", "/var/run/bs1-ro", "/var/run/backshot1-unlock"])

    def test_linux_under_run(self):
        r = self.run_bs1("linux-gnu", self.snippet + 'echo "$hdr"')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout, "/run/bs1-hdr.XXXXXX\n", r.stderr)

    def test_puppy_in_its_scratch(self):
        r = self.run_bs1("linux-gnu", self.snippet + 'echo "$hdr"', puppy=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout, "/run/bs1-ro/bs1-hdr.XXXXXX\n", r.stderr)
        self.assertIn("puppy_scratch /run/bs1-ro", r.stderr)


class Constants(unittest.TestCase):
    def test_fstyp_shows_zfs_and_geli(self):
        for f in ("bs1-common-freebsd", "bs1-restore"):
            for line in (BS1 / f).read_text().splitlines():
                if "fstyp" in line and not line.lstrip().startswith("#") and "zfs" in line:
                    self.assertIn("fstyp -u", line)

    def test_acl_text_numeric_ids(self):
        # sys/acl.h: VERBOSE 0x01, NUMERIC_IDS 0x02, APPEND_ID 0x04.
        self.assertIn("ACL_TEXT_NUMERIC_IDS = 0x02\n", (BS1 / "bs1-manifest").read_text())


if __name__ == "__main__":
    unittest.main()
