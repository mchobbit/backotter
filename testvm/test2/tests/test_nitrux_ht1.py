#!/usr/bin/env python3
"""HoltTest1 on Nitrux 7 (docs/design/nitrux.md, "HoltTest (N4)"): vm-mount's
Nitrux branch (fstab's /dev/mapper/luks-UUID names taken as the volumes --key
opened, from the guest's crypttab), ht1.sh's BOOTSTATE on OpenRC's
supervise-daemon services, and make-nitrux.sh's lsattr record.  Over stubs:
no image, no guest, no root."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
VM_MOUNT = (TESTVM / "vm-mount").read_text()
HT1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
MAKE = (TESTVM / "make-nitrux.sh").read_text()

ROOT, HOME, VARLIB, SWAP = ("0b1c2d3e-0000-4000-8000-00000000000" + c for c in "1234")
ESP = "A1B2-C3D4"
FSTAB = f"""# Calamares
UUID={ESP} /boot/efi vfat umask=0077 0 2
/dev/mapper/luks-{ROOT} / xfs defaults,inode64,discard 0 1
/dev/mapper/luks-{HOME} /home f2fs defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime 0 2
/dev/mapper/luks-{VARLIB} /var/lib f2fs defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime 0 2
/dev/mapper/luks-{SWAP} swap swap defaults 0 0
tmpfs /tmp tmpfs defaults,noatime,mode=1777 0 0
"""
CRYPTTAB = "".join(f"luks-{u} UUID={u} /crypto_keyfile.bin luks\n" for u in (ROOT, HOME, VARLIB, SWAP))
# The image's partitions as the host sees them (nbd0p1 the ESP, p2-p5 LUKS).
PARTS = {ESP: "nbd0p1", ROOT: "nbd0p2", HOME: "nbd0p3", VARLIB: "nbd0p4", SWAP: "nbd0p5"}


def func(text, name):
    """The shell function NAME's definition in TEXT."""
    return re.search(rf"^{name}\(\) {{\n.*?^}}\n", text, re.M | re.S)[0]


class VmMount(unittest.TestCase):
    """vm-mount's fstab loop and the checks after it, with its crypt_mapped,
    the Nitrux line of its resolve, and stand-ins for the rest."""

    def run_it(self, os_id="nitrux", opened=("nbd0p2", "nbd0p3", "nbd0p4", "nbd0p5"), fstab=FSTAB):
        loop = VM_MOUNT[VM_MOUNT.index("root_spec=$(awk "):VM_MOUNT.index("# TrueNAS (docs/design/truenas.md): what its middleware")]
        nitrux_line = next(x for x in VM_MOUNT.splitlines() if "p=$(crypt_mapped " in x)
        line = next(x for x in VM_MOUNT.splitlines() if x.startswith("fstab_line() {"))
        with tempfile.TemporaryDirectory() as d:
            root = Path(d) / "mnt"
            (root / "etc").mkdir(parents=True)
            (root / "usr/lib").mkdir(parents=True)
            (root / "etc/fstab").write_text(fstab)
            (root / "etc/crypttab").write_text(CRYPTTAB)
            (root / "usr/lib/os-release").write_text(f'NAME="X"\nID={os_id}\n')
            # Nitrux's /etc/os-release is a link to /usr/lib's: absolute, so
            # it must be followed inside the guest (guest_file), never the host's.
            (root / "etc/os-release").symlink_to("/usr/lib/os-release")
            mapper = Path(d) / "mapper"
            mapper.mkdir()
            cm = func(VM_MOUNT, "crypt_mapped").replace("-b /dev/mapper/", f"-e {mapper}/")
            uuids = " ".join(f"[{u}]={p}" for u, p in PARTS.items())
            script = f"""set -euo pipefail
mp={root} root=/dev/r fstab_file={root}/etc/fstab legacy_root= ostree_dep= mounted={d}/mounted
: >"$mounted"
for p in {' '.join(opened)}; do : >"{mapper}/vm-mount-$$-$p"; done
{line}
{func(VM_MOUNT, "guest_file")}
{cm}
declare -A uuid=({uuids})
subvol_opts() {{ cat >/dev/null; }}
blkid() {{ case ${{@: -1}} in /dev/nbd0p1) echo vfat ;; /dev/nbd0p*) echo crypto_LUKS ;; esac; }}
resolve() {{
    local spec=$1 p
{nitrux_line}
    [[ $spec == UUID=* && -n ${{uuid[${{spec#UUID=}}]:-}} ]] && echo "/dev/${{uuid[${{spec#UUID=}}]}}"
}}
mount_fs() {{ echo "$1 ${{2#"$mp"}}"; echo "$2" >>"$mounted"; }}
mountpoint() {{ grep -qxF "$2" "$mounted"; }}
undo() {{ echo undone; }}
die() {{ echo "die: $*" >&2; exit 1; }}
{loop}echo "nitrux=$nitrux"
"""
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=60)
            return r.returncode, re.sub(r"vm-mount-\d+-", "vm-mount-PID-", r.stdout).splitlines(), r.stderr

    def test_nitrux_mounts_home_and_var_lib_from_the_opened_volumes(self):
        rc, out, err = self.run_it()
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, ["/dev/mapper/vm-mount-PID-nbd0p3 /home",
                               "/dev/mapper/vm-mount-PID-nbd0p4 /var/lib",
                               "/dev/nbd0p1 /boot/efi",
                               "nitrux=yes"])
        self.assertIn("skipping /tmp", err)
        self.assertNotIn("skipping /home", err)

    def test_another_system_is_as_before(self):
        # the same fstab under another ID: the guest's mapping names aren't looked up
        rc, out, err = self.run_it(os_id="debian")
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, ["/dev/nbd0p1 /boot/efi", "nitrux="])
        self.assertIn("skipping /home", err)
        self.assertIn("skipping /var/lib", err)

    def test_nitrux_with_a_volume_not_open_fails(self):
        # NX_VAR_LIB's container not opened (no --key, or the wrong one): no half mount
        rc, out, err = self.run_it(opened=("nbd0p2", "nbd0p3", "nbd0p5"))
        self.assertEqual(rc, 1)
        self.assertEqual(out[-1], "undone")
        self.assertIn("die: Nitrux: /var/lib isn't mounted", err)

    def test_a_mapping_name_not_in_crypttab_is_not_on_the_image(self):
        rc, out, err = self.run_it(opened=("nbd0p2", "nbd0p3", "nbd0p4", "nbd0p5"),
                                   fstab=FSTAB.replace(f"luks-{HOME} /home", "luks-other /home"))
        self.assertEqual(rc, 1)
        self.assertIn("skipping /home: /dev/mapper/luks-other is not on this image", err)
        self.assertIn("die: Nitrux: /home isn't mounted", err)


class BootStateOpenRC(unittest.TestCase):
    """ht1.sh's BOOTSTATE on OpenRC: a supervise-daemon service shows its
    uptime and restarts in its status, "[  started 00:00:27 (0) ]" (Nitrux 7's
    dbus, NetworkManager, elogind ...): started, not down."""

    RC_STATUS = """Runlevel: default
 acpid-openrc                                          [  started 00:00:02 (0) ]
 keyboard-setup-openrc                                             [  started  ]
 dbus-openrc                                           [  started 00:00:27 (0) ]
 plymouth-openrc                                       [  started 00:00:02 (2) ]
 uuid                                                  [  started 1 day(s) 00:00:01 (4) ]
 ntpsec-openrc                                                     [  stopped  ]
 greetd-openrc                                                     [  crashed  ]
Stacked Runlevel: async
 cron-openrc                                           [  started 00:00:02 (0) ]
 rapl-power                                                        [  started  ]
Dynamic Runlevel: hotplugged
Dynamic Runlevel: needed/wanted
 sysfs                                                             [  started  ]
 localmount                                                        [  stopped  ]
Dynamic Runlevel: manual
 x                                                                 [  stopped  ]
"""

    def test_supervised_services_are_started(self):
        text = re.search(r"^BOOTSTATE='(.*?)'$", HT1, re.M | re.S)[1]
        with tempfile.TemporaryDirectory() as d:
            d = os.path.realpath(d)
            for x in ("bin", "proc/1"):
                os.makedirs(os.path.join(d, x))
            Path(d, "proc/1/comm").write_text("init\n")
            os.symlink("/sbin/openrc-init", os.path.join(d, "proc/1/exe"))
            Path(d, "status").write_text(self.RC_STATUS)
            for n in ("awk", "cat", "grep", "readlink", "sed", "sort"):
                os.symlink(shutil.which(n), os.path.join(d, "bin", n))
            stubs = {"rc-status": f'case $1 in -a) cat {d}/status ;; --crashed) echo greetd-openrc ;; esac',
                     "timeout": 'shift; exec "$@"', "ps": "exit 0", "sleep": "exit 0"}
            for n, body in stubs.items():
                Path(d, "bin", n).write_text("#!/bin/sh\n" + body + "\n")
                os.chmod(os.path.join(d, "bin", n), 0o755)
            text = text.replace("/proc/", f"{d}/proc/").replace("/run/systemd/", f"{d}/run/systemd/")
            r = subprocess.run(["/bin/sh", "-c", text], capture_output=True, text=True, env={"PATH": f"{d}/bin"})
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(r.stdout.splitlines(), ["openrc", "crashed greetd-openrc", "down greetd-openrc",
                                                 "down localmount", "down ntpsec-openrc"])


class MakeNitrux(unittest.TestCase):
    def test_parses(self):
        r = subprocess.run(["bash", "-n", str(TESTVM / "make-nitrux.sh")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_lsattr_record(self):
        """The lsattr script's filter, over a stand-in lsattr and findmnt."""
        body = re.search(r"cat >\"\$work/lsattr.sh\" <<'SH'\n(.*?)^SH$", MAKE, re.M | re.S)[1]
        listing = {"/home": "--------------e------- /home\n"
                            "--------------e------- /home/nx\n"
                            "--------c-----e------- /home/nx/big.bin\n"
                            "--------------e------- /home/nx/.\n"
                            "------------------N--- /home/nx/inline\n"
                            "\n/home/nx:\n",
                   "/var/lib": "--------------e------- /var/lib\n",
                   "/media/root-ro": "--------------e------- /media/root-ro\n"
                                     "----i---------e------- /media/root-ro/etc/x y\n"}
        with tempfile.TemporaryDirectory() as d:
            for k, v in listing.items():
                Path(d, k.strip("/").replace("/", "_")).write_text(v)
            stub = (f'lsattr() {{ [ "$1" = -d ] && {{ grep -m1 . "{d}/$(echo "${{2#/}}" | tr / _)"; return; }}; '
                    f'tail -n +2 "{d}/$(echo "${{3#/}}" | tr / _)"; }}\n'
                    'findmnt() { case $4 in /media/root-ro) echo xfs ;; *) echo f2fs ;; esac; }\n')
            r = subprocess.run(["bash", "-c", stub + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [
            "flags /home (f2fs): --------c-----e------- /home/nx/big.bin",
            "flags /home (f2fs): ------------------N--- /home/nx/inline",
            "summary /home (f2fs): 4 entries, 2 with a flag other than e, 1 with c",
            "summary /var/lib (f2fs): 1 entries, 0 with a flag other than e, 0 with c",
            "flags /media/root-ro (xfs): ----i---------e------- /media/root-ro/etc/x y",
            "summary /media/root-ro (xfs): 2 entries, 1 with a flag other than e, 0 with c"])
        self.assertTrue(re.search(r"summary /home \(f2fs\): .*, [1-9][0-9]* with c$", r.stdout.splitlines()[2]))


if __name__ == "__main__":
    unittest.main()
