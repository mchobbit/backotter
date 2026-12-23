#!/usr/bin/env python3
"""addfile-backup.sh's mount table readers, on each system's own format.

    addfile-mounts-test.py

No root, no guest: each table below is what that system prints (FreeBSD's
and DragonFly's `mount -p`, NetBSD's and OpenBSD's `mount`, illumos'
/etc/mnttab, Haiku's `df` with its bold escapes, Linux's mountinfo), fed to
`addfile-backup.sh --parse-mounts OS` under each POSIX sh found (sh, dash,
busybox sh).  Python's stdlib only.  The real readers on the real systems
are still to run (holt-json.md, "What open question 23 built").
"""

import os
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "addfile-backup.sh")
E = "\x1b"

CASES = {
    "Linux": (
        "22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n"
        "23 22 0:21 / /proc rw,nosuid,nodev,noexec shared:12 - proc proc rw\n"
        "24 22 0:5 / /dev rw,nosuid master:2 - devtmpfs udev rw,size=4026324k\n"
        "40 22 8:17 / /mnt/my\\040disk rw,relatime - vfat /dev/sdb1 rw\n"
        "41 22 0:44 / /run rw - tmpfs tmpfs rw\n",
        [("ext4", "/"), ("proc", "/proc"), ("devtmpfs", "/dev"), ("vfat", "/mnt/my disk"), ("tmpfs", "/run")],
    ),
    "FreeBSD": (
        "zroot/ROOT/default\t/\tzfs\trw\t\t0 0\n"
        "devfs\t\t\t/dev\t\tdevfs\trw\t\t0 0\n"
        "/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t\t2 2\n"
        "tmpfs\t\t\t/tmp\t\ttmpfs\trw\t\t0 0\n"
        "/dev/da0s1\t\t/media/My\\040Disk\tmsdosfs\trw\t0 0\n",
        [("zfs", "/"), ("devfs", "/dev"), ("msdosfs", "/boot/efi"), ("tmpfs", "/tmp"),
         ("msdosfs", "/media/My Disk")],
    ),
    "DragonFly": (
        "/dev/serno/QM00001.s1d\t/\thammer2\trw\t1 1\n"
        "devfs\t/dev\tdevfs\trw\t0 0\n"
        "/pfs/@@-1:00001\t/var\tnull\trw\t0 0\n",
        [("hammer2", "/"), ("devfs", "/dev"), ("null", "/var")],
    ),
    "NetBSD": (
        "/dev/dk1 on / type ffs (log, local)\n"
        "kernfs on /kern type kernfs (local)\n"
        "ptyfs on /dev/pts type ptyfs (local)\n"
        "procfs on /proc type procfs (local)\n"
        "tmpfs on /var/shm type tmpfs (local)\n",
        [("ffs", "/"), ("kernfs", "/kern"), ("ptyfs", "/dev/pts"), ("procfs", "/proc"), ("tmpfs", "/var/shm")],
    ),
    "OpenBSD": (
        "/dev/sd0a on / type ffs (local)\n"
        "/dev/sd0k on /home type ffs (local, nodev, nosuid)\n"
        "mfs:52389 on /tmp type mfs (asynchronous, local, nodev, nosuid, size=524288 512-blocks)\n"
        "/dev/sd1i on /mnt/usb stick type msdos (local)\n",
        [("ffs", "/"), ("ffs", "/home"), ("mfs", "/tmp"), ("msdos", "/mnt/usb stick")],
    ),
    "SunOS": (
        "rpool/ROOT/omnios\t/\tzfs\tdev=4410002\t0\n"
        "/devices\t/devices\tdevfs\tdev=8c00000\t1796637600\n"
        "ctfs\t/system/contract\tctfs\tdev=8c80001\t1796637600\n"
        "proc\t/proc\tproc\tdev=8cc0000\t1796637600\n"
        "mnttab\t/etc/mnttab\tmntfs\tdev=8d00001\t1796637600\n"
        "swap\t/etc/svc/volatile\ttmpfs\txattr,dev=8d40001\t1796637600\n"
        "sharefs\t/etc/dfs/sharetab\tsharefs\tdev=8e40001\t1796637600\n"
        "fd\t/dev/fd\tfd\trw,dev=8ec0001\t1796637600\n"
        "swap\t/var/run\ttmpfs\txattr,dev=8d40002\t1796637600\n"
        "rpool/export/home\t/export/home\tzfs\trw,devices,setuid,nonbmand,exec,xattr,atime,dev=4410005\t1796637600\n",
        [("zfs", "/"), ("devfs", "/devices"), ("ctfs", "/system/contract"), ("proc", "/proc"),
         ("mntfs", "/etc/mnttab"), ("tmpfs", "/etc/svc/volatile"), ("sharefs", "/etc/dfs/sharetab"),
         ("fd", "/dev/fd"), ("tmpfs", "/var/run"), ("zfs", "/export/home")],
    ),
    # holt/src/other/haiku.rs's fixture (names_and_df), with / and a volume
    # whose name has a space.
    "Haiku": (
        E + "[1mVolume" + E + "[0m\n"
        " Type        Total      Free      Flags   Used%  Device\n"
        "----------- ---------- --------- ------- ------ -------------------\n"
        + E + "[1m/                 " + E + "[0m\n"
        "     rootfs          0         0 QAM----   100%                         \n"
        + E + "[1m/dev              " + E + "[0m\n"
        "      devfs          0         0 QAM----   100%                         \n"
        + E + "[1m/boot             " + E + "[0m\n"
        "        bfs   16.0 GiB  13.4 GiB QAM-P-W    16% /dev/disk/scsi/2/0/0/0  \n"
        + E + "[1m/boot/system      " + E + "[0m\n"
        "  packagefs          0         0 QAM-P--   100%                         \n"
        + E + "[1m/boot/home/config " + E + "[0m\n"
        "  packagefs          0         0 QAM-P--   100%                         \n"
        + E + "[1m/Haiku Data       " + E + "[0m\n"
        "        bfs    1.0 GiB   1.0 GiB QAM-P-W     1% /dev/disk/scsi/3/0/0/0  \n",
        [("rootfs", "/"), ("devfs", "/dev"), ("bfs", "/boot"), ("packagefs", "/boot/system"),
         ("packagefs", "/boot/home/config"), ("bfs", "/Haiku Data")],
    ),
}


def shells():
    out = []
    for argv in (["sh"], ["dash"], ["busybox", "sh"]):
        if shutil.which(argv[0]):
            if argv[0] == "busybox" and subprocess.run(argv + ["-c", "true"], capture_output=True).returncode:
                continue
            out.append(argv)
    return out


def main():
    bad = 0
    sh = shells()
    for argv in sh:
        for os_name, (table, want) in CASES.items():
            p = subprocess.run(argv + [SCRIPT, "--parse-mounts", os_name], input=table.encode(),
                               capture_output=True)
            got = [tuple(l.split("\t", 1)) for l in p.stdout.decode().splitlines()]
            if p.returncode != 0 or got != want:
                bad += 1
                print("FAIL %s %s: exit %d, %s, want %s %s" % (" ".join(argv), os_name, p.returncode, got, want,
                                                               p.stderr.decode().strip()))
            else:
                print("ok %s %s: %d mounts" % (" ".join(argv), os_name, len(got)))
        p = subprocess.run(argv + [SCRIPT, "--parse-mounts", "Plan9"], input=b"", capture_output=True)
        if p.returncode != 2:
            bad += 1
            print("FAIL %s: an OS with no reader: exit %d" % (" ".join(argv), p.returncode))
    if bad:
        sys.exit("addfile-mounts-test: %d failed" % bad)
    print("PASS (%s)" % ", ".join(" ".join(a) for a in sh))


if __name__ == "__main__":
    main()
