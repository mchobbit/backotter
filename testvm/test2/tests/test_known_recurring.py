"""known-lines.json's patterns of 2026-12-23: the lines that came back as new on guest after guest, or
after each update, in the 384 GuestTest2 rows that were FAIL for new lines alone since 2026-12-05
(known-lines.json's about: all, host and its last paragraph).  Raw lines, as update.log, serial.log
and journal.log had them.  Each group's lines that go, and beside them near misses that stay judged:
the same tool's real errors, or the same words with something wrong."""

import ast
import json
import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import guest_judge as J  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))

# What every guest's log has, whatever its package manager (all, host).
EVERY_GONE = [
    # vm-update's last steps
    "2026-12-06 23:41:30 merge gate: exit status 0", "gate: merge",
    "2026-12-04 05:55:50 host mount: /home/m/backotter-work/testvm/vm-mount --ro "
    "/mnt/bko-ram/vm-update.g/.vm-update-run.yy119qz6/vm-run.sha256-e7cabcc2.rxC3pT.qcow2 /tmp/vm-update-mount.g.pb7jvf9b",
    "2026-12-07 02:01:46 host mount: /home/m/backotter-work/t2/copy/c10a0da/testvm/vm-mount --ro --key "
    "/home/m/backotter-work/vms/g/console-passphrase /mnt/bko-ram/vm-update.g/x.qcow2 /tmp/vm-update-mount.g.wn34k0s7",
    "2026-12-04 05:55:50 host mount: vm-mount exit status 0",
    "2026-12-14 09:14:39 image-fingerprint.json written on cache(s) none; passed by cinqcent.local (at b606428a0b31), "
    "copland.local (no copy)",
    "2026-12-14 09:14:39 image-fingerprint.json written on cache(s) chopin.local, cage.local",
    "/: 5.8 GiB (6203363328 bytes) trimmed on /dev/vda3", "/boot/efi: 0 B (0 bytes) trimmed on /dev/vda1",
    "/: 13905776640 bytes trimmed", "trim: rpool: trimmed", "trim: /: 11844 MiB of its free room zeroed",
    "trim: /: on an encrypted volume (/dev/mapper/root), not zeroed",
    "Connection to 127.0.0.1 closed by remote host.",
    # a power-off, a boot
    "/dev/vda2: clean, 287318/1179648 files, 2178724/4718336 blocks", "root: clean, 91985/589824 files, 843087/2359296 blocks",
    " * Checking local filesystems  ...root: clean, 12/65536 files, 26156/262144 blocks",
    "[   27.670703] reboot: Power down", "[   31.282455][ T1146] reboot: Restarting system",
    # the host the guest is on
    "[    4.023638] clocksource: Watchdog remote CPU 2 read timed out",
    "[    0.526011] acpi PNP0A08:00: OS native features: SHPCHotplug+ PCIeHotplug- PME+ AER+ DPC- LTR-",
    "[    1.372460] tty tty32: hash matches", "[    2.093452]  machinecheck: hash matches",
    "[    1.896957] PM:   hash matches drivers/base/power/main.c:1976",
    "2026-12-09T00:51:04+00:00 kernel: pci 0000:00:1f.3: hash matches",
    "[    5.795086] SVM: kvm: Nested Paging enabled", "[    5.796173] SVM: Virtual GIF supported",
    "[    1.744937] SVM: Virtual VMLOAD VMSAVE supported", "kvm_amd: Nested Virtualization enabled",
    "[    1.744951] SVM: Virtual NMI enabled",
    "[    6.099604] parport0: PC-style at 0x378", "2026-12-08T17:28:07+00:00 kernel: , irq 7 [PCSPP,TRISTATE]",
    "2026-12-09T00:51:04+00:00 kernel: PCSPP,TRISTATE]",
    # a BSD loader's console
    "L", "/\b-\b\x1b[1;1H\x1b[01;01H[[EEnntteerr]]  bboooott  nnooww,,  aannyy  ootthheerr  kkeeyy  ffoorr  bboooott  mmeennuu......  33 \x1b[25;1H ",
]
EVERY_STAY = [
    "gate: no merge: services: FAIL (sshd.service)", "timed out after 900 s", "2026-12-06 23:41:30 merge gate: stopped",
    "2026-12-04 05:55:50 host mount: vm-umount exit status 1", "vm-mount: /dev/nbd3p2: can't read superblock",
    "2026-12-04 05:55:50 host mount: passed by (the guest's pool needs OpenZFS, which this host lacks)",
    "2026-12-04 05:55:50 host mount: passed by (vm-mount reads only Linux guests' disks, and this is unknown)",
    "2026-12-04 05:55:50 host mount: vm-mount: skipping /home: UUID=0a1b2c3d-0000-4000-8000-000000000000 is not on this image",
    "2026-12-04 05:55:50 host mount: ok, 2 file system(s): /tmp/vm-update-mount.g.pb7jvf9b /dev/nbd0p2 ext4; "
    "/tmp/vm-update-mount.g.pb7jvf9b/boot/efi /dev/nbd0p1 vfat",
    "2026-12-14 09:14:39 image-fingerprint.json written on cache(s) none; passed by cage.local (Connection refused)",
    "2026-12-14 09:14:39 no fingerprint: bko-holt dump: exit status 1",
    "trim: /: not trimmed", "trim: rpool: not trimmed", "trim: /: bulkfree failed", "trim: /: full before 512 MiB were written",
    "fstrim: /: the discard operation is not supported", "fstrim: ioctl 0xc0185879 failed: Not supported",
    "Connection to 127.0.0.1 timed out", "Timeout, server 127.0.0.1 not responding.",
    "/dev/vda2: recovering journal", "/dev/vda2 contains a file system with errors, check forced.",
    "/dev/vda2: clean, 12/34 files, 56/78 blocks (check in 2 mounts)", "/dev/vda2: 12/34 files (0.0% non-contiguous), 56/78 blocks",
    "[   27.670703] reboot: Power off not available: System halted instead",
    "[    4.023638] clocksource: timekeeping watchdog on CPU2: Marking clocksource 'tsc' as unstable because the skew is too large:",
    "[    0.526011] acpi PNP0A08:00: _OSC: platform retains control of PCIe features (AE_ERROR)",
    "[    1.372460] device-mapper: verity: vda2: metadata block 0 hash mismatch", "[    1.896957] PM: Image mismatch: architecture specific data",
    "[    5.795086] kvm_amd: SVM disabled (by BIOS) in MSR_VM_CR on CPU 0", "[    5.796173] SVM: Virtual GIF supported but broken",
    "[    6.099604] parport_pc 00:04: probe with driver parport_pc failed with error -16",
    "?", "eerrrroorr::  ccoouulldd  nnoott  bboooott  nnooww,,  ttrryy  aaggaaiinn",
]

# A number alone on a line, all N once normalized: only these guests' consoles print one (a BSD loader's last
# digit, PCLinuxOS's boot scripts), so on every other guest a bare exit status or count is still a new line.
NUMBERS = ["0", "1", "5", "127", "12345", "  3  "]
PRINT_NUMBERS = {"dnf-pclos", "freebsd", "ghostbsd", "hbsd"}
NOT_ALONE = ["-1", "1 2", "exit 127", "rc=1", "3 failed"]

# {checks.pm: (lines that go, lines that stay)}
BY_PM = {
    "apt": ([
        "A reboot is required to replace the running dbus-daemon.", "A reboot may be required to replace a running dbus-daemon.",
        "Please reboot the system when convenient.", "system message bus already started; not starting..",
        "Updating PPD files for cups ...", " systemctl restart fwupd.service udisks2.service", " systemctl restart getty@tty1.service",
        " root @ session #7: sh[1657,2610], sshd-session[1605,1656]", "Generating locales (this might take a while)...",
        "  en_US.UTF-8... done", "  ca_ES.UTF-8@valencia... done", "Generation complete.",
        "I: /initrd.img.old is now a symlink to boot/initrd.img-6.12.118+deb13-amd64",
        "update-initramfs: Deleting /boot/initrd.img-7.0.0-38-generic", "/etc/kernel/postrm.d/zz-update-grub:",
        "Nothing to update.", "Nothing unused to uninstall", "Updating runtime/org.gnome.Papers.Locale/x86_64/stable",
        "Sourcing file `/etc/default/grub.d/bko-kho.cfg'",
        "in-guest: step: kernel command line: kho=off (kexec handover's scratch area took most of RAM)",
        "in-guest: step: snapd: refreshed core24 hwctl snapd ", "hwctl 0.11.1 from Canonical Certification Team (x) refreshed",
        "Adding 'diversion of /lib/x86_64-linux-gnu/libparted.so.2 to /lib/x86_64-linux-gnu/libparted.so.2.usr-is-merged by libparted2t64'",
        "Adding “diversion of /bin/a to /bin/a.distrib by b”",
        "nvmf-connect.target is a disabled or a static unit, not starting it.",
        "apt-daily.timer is a disabled or a static unit not running, not starting it.",
        "De-configuring libc6:i386 (2.39-0ubuntu8.12), to allow configuration of libc6:amd64 (2.39-0ubuntu8.13) ...",
        "De-configuring libc6:i386 (2.41-12), to allow configuration of libc6:amd64 (2.41-13)...",
    ], [
        "dpkg: error processing package dbus (--configure):", "Failed to restart dbus.service: Unit dbus.service is masked.",
        "Updating PPD files for cups ... failed", "Failed to restart fwupd.service: Unit fwupd.service not found.",
        "  en_XX.UTF-8... [error] cannot open locale definition file `en_XX': No such file or directory",
        "W: Last kernel image has been removed, so removing the default symlink",
        "update-initramfs: failed for /boot/initrd.img-7.0.0-38-generic with 1.",
        "run-parts: /etc/kernel/postrm.d/zz-update-grub exited with return code 1",
        "error: Failed to update app/org.gnome.Papers/x86_64/stable: No space left on device",
        "/etc/default/grub.d/bko-kho.cfg: 1: Syntax error: Unterminated quoted string",
        "error: cannot refresh \"hwctl\": snap \"hwctl\" has \"install-snap\" change in progress",
        "dpkg-divert: error: mismatch on divert-to", "invoke-rc.d: initscript dbus, action \"restart\" failed.",
        "dpkg: dependency problems prevent configuration of libc6:i386:",
    ]),
    "dnf": ([
        "After this operation, 417 KiB extra will be used (install 15 MiB, remove 14 MiB).",
        "After this operation, 30 MiB will be freed (install 276 MiB, remove 307 MiB).", " Removing:           4 packages",
        "  glibc-2.39-147.el10_3.2.x86_64                                                ", "  python3-dnf-4:4.20.0-18.el10.noarch",
        "[MIRROR] kernel-core-6.12.0-264.24.1.el10_3.x86_64.rpm: Curl error (56): Failure when receiving data from the peer for "
        "https://mirror.example/rocky/10.3/BaseOS/x86_64/os/Packages/k/kernel-core-6.12.0-264.24.1.el10_3.x86_64.rpm [OpenSSL SSL_read: errno 0]",
        "[MIRROR] bash-5.3-1.fc44.x86_64.rpm: Status code: 404 for https://mirror.example/b/bash-5.3-1.fc44.x86_64.rpm (IP: 192.0.2.1)",
    ], [
        "[FAILED] kernel-core-6.12.0-264.24.1.el10_3.x86_64.rpm: No more mirrors to try - All mirrors were already tried without success",
        "  kernel-core-6.12.0-264.24.1.el10_3.x86_64: Cannot download, all mirrors were already tried without success",
        "Error: Transaction failed", "Failed:",
        ">>> Curl error (35): SSL connect error for https://mirrors.example/metalink?repo=fedora-44&arch=x86_64 []",
        "  installing package kernel-core-6.12.0-264.24.1.el10_3.x86_64 needs 63MB more space on the /boot filesystem",
    ]),
    "dnf-pclos": ([
        "Warning: skipped OpenPGP checks for 56 packages from repositories: kde6, x86_64",
        "Warning: skipped OpenPGP checks for 1 package from repository: x86_64",
        " PCLinuxOS KDE 6 Repo                   ???% |   0.0   B/s |  -1.0   B |  ?     ",
        " PCLinuxOS Main Repo                    100% |   2.1 MiB/s |  14.5 MiB |  00m07s",
    ], [
        "Warning: skipped OpenPGP checks for 3 packages from repositories: x86_64, elsewhere",
        ">>> Curl error (6): Could not resolve hostname for https://mirror.example/pclinuxos/repodata/repomd.xml []",
    ]),
    "rpm-ostree": (["Freed: 2.0\xa0GB (pkgcache branches: 0)", "Pruned images: 0 (layers: 48)"],
                   ["error: Pruning images: No such file or directory"]),
    "pacman": ([
        " there is nothing to do", "==> Appending keys from archlinux.gpg...", "==> Updating trust database...",
        "gpg: next trustdb check due at 2027-02-02",
        "New optional dependencies for fwupd\n    fwupd-modemmanager: Update modem firmware",
        "\x1b[0m\x1b[1;93m==> Warning about https://mirror.example/endeavouros/repo/$repo/$arch (curl code 35):\n    Could not fetch the test file.",
        "Found snapshot: 2026-12-06 20:35:07 | @/.snapshots/5/snapshot | pre  | pacman -S --needed archlinux-keyring  |",
        "cachyos-core-v3/audit                 4.2.1-1.1                   4.2.2-1.1                      0.02 MiB       0.42 MiB",
        "extra/libyuv                                 r2426+464c51a03-1         r2921+644251f25-1          -0.31 MiB               ",
    ], [
        "==> ERROR: The keyring file /usr/share/pacman/keyrings/omarchy.gpg does not exist.",
        "gpg: error reading key: No public key", "error: failed to prepare transaction (could not satisfy dependencies)",
        "New optional dependencies for fwupd\nerror: command failed to execute correctly",
        "error: failed retrieving file 'bash-5.3.20-3-x86_64.pkg.tar.zst' from mirror.example : The requested URL returned error: 404",
        "warning: cachyos-v3/bash: local (5.3.20-4) is newer than cachyos-v3 (5.3.20-3)", "Failed to mount @/.snapshots/5/snapshot",
    ]),
    "zypper": ([
        "Preloading: libfido2-1-1.16.0-3.1.x86_64.rpm [done]", "Updating /etc/sysconfig/proxy ...",
        "The following NEW package is going to be installed:\n  libbrotlienc1",
        "The following 3 patterns are going to be upgraded:\n  base minimal_base selinux",
        "The following package is going to be REMOVED:\n  libcbor0_14",
        "    -2.6 MiB  |  -  166.4 MiB  released by packages that will be removed",
        "              |      24.3 MiB  required by packages that will be installed",
    ], [
        "Preloading: libfido2-1-1.16.0-3.1.x86_64.rpm [error]", "Preloading: a-1-1.x86_64.rpm [Error: \"\", trying next mirror.]",
        "The following 2 package updates will NOT be installed:", "The following item is locked and will not be changed by any action:",
        "Problem: 1: nothing provides 'libfoo.so.1' needed by the to be installed bar-1-1.1.x86_64",
        "Updating /etc/sysconfig/proxy failed",
    ]),
    "tukit": ([
        "(114/114) Cleaning up: libcbor0_14-0.14.0-1.3.x86_64 [..done]", "( 935/1199) Executing postin script for: aaa_base-84.87-1.1.x86_64 [.",
        "Updating /etc/sysconfig/chronyd ...",
        "Created symlink '/etc/systemd/system/timers.target.wants/a.timer' -> '/usr/lib/systemd/system/a.timer'.",
        "278 packages to upgrade, 1 new, 1 to remove.", "20 packages to upgrade.",
        "    52.8 KiB  |  -   24.2 MiB  released by packages that will be removed",
        "(1194/1199) Removing: libcbor0_14-0.14.0-1.3.x86_64 [..done]", "/usr/bin/systemd-sysusers --replace=/usr/lib/sysusers.d/sshd.conf -",
        "The following 14 NEW packages are going to be installed:\n  libbd_btrfs3 libcbor0_15",
    ], [
        "(114/114) Cleaning up: libcbor0_14-0.14.0-1.3.x86_64 [error]", "warning: %post(aaa_base-84.87-1.1.x86_64) scriptlet failed, exit status 1",
        "(1194/1199) Removing: libcbor0_14-0.14.0-1.3.x86_64 [error]", "( 935/1199) Executing postin script for: a-1-1.x86_64 [.error]",
        "Failed to enable unit: Unit a.timer does not exist", "ERROR: zypper dup on /.snapshots/12/snapshot failed with exit code 8!",
        "/usr/lib/sysusers.d/sshd.conf:3: Failed to parse UID: 'x'",
    ]),
    "slackpkg": ([
        "DUID 00:01:00:01:32:a8:7f:28:52:54:00:12:34:56", "DUID 00:01:00:01:32:a6:68:04:52:54:00:12:34:56",
        "--2026-12-05 12:09:18--  https://mirror.example/slackware64-15.0/patches/packages/krb5-1.22.3-x86_64-1_slack15.0.txz",
        "Saving to: '//var/cache/packages/./patches/packages/krb5-1.22.3-x86_64-1_slack15.0.txz'",
        "Saving to: '/tmp/slackpkg.vaomEZ/ChangeLog.txt'", "  4100K .                                                     100% 2.49T=9.3s",
        "   350K .......... .......... .......... .......... ..        100% 16.1M=0.6s",
        "2026-12-05 12:14:27 (397 KB/s) - '//var/cache/packages/./patches/packages/krb5-1.22.3-x86_64-1_slack15.0.txz' saved [543372/543372]",
    ], [
        "2026-12-05 12:14:27 ERROR 404: Not Found.", "Cannot write to '//var/cache/packages/./patches/packages/krb5.txz' (No space left on device).",
        "2026-12-05 12:14:27 (397 KB/s) - Read error at byte 53372/543372 (Connection reset by peer). Retrying.",
        "krb5-1.22.3-x86_64-1_slack15.0.txz:\tmd5 checksum FAILED", "eth0: DUID file: Permission denied",
    ]),
    "xbps": ([
        "zfs-2.4.4_1: updating to 2.4.5_1 ...", "libicu79-79.1_1: installed successfully.",
        "\x1b[1A\x1b[Kzfs-2.4.5_1: removed obsolete entry: ./usr/src/zfs-2.4.4/AUTHORS", "Running post-remove kernel hook: 20-initramfs...",
        "  libzfs (2.4.4_1 -> 2.4.5_1) ", "Removed dhcpcd-10.5.2_1.x86_64-musl.xbps from cachedir (obsolete)", "1 package will be installed:",
        "Size required on disk:         126KB", "  libicu79-79.1_1 ",
    ], [
        "zfs-2.4.5_1: broken, unresolvable shlib `libzfs.so.7'", "ERROR: zfs-2.4.5_1: [trans] failed to unpack files: No space left on device",
        "zfs-2.4.5_1: failed to remove obsolete entry `./usr/src/zfs-2.4.4': Directory not empty", "libicu79-79.1_1 (missing)",
        "dracut-install: Failed to find module 'zfs'", "Size required on disk exceeds what is available",
    ]),
    "portage": ([
        " *   x11-apps/xauth for x11 forwarding", " \x1b[32m*\x1b[0m Checking for suitable kernel configuration options ...",
        " \x1b[32m*\x1b[0m Found sources for kernel version:", " \x1b[32m*\x1b[0m     6.18.63-gentoo-dist-bin", "    =sys-apps/dbus-1.16.6 X selinux systemd",
    ], [
        " * ERROR: sys-kernel/gentoo-kernel-bin-6.18.63::gentoo failed (postinst phase):", " *   x11-apps/xauth for the failed x11 build",
        " * Unable to find kernel sources at /usr/src/linux", " *   CONFIG_BPF_SYSCALL:\t is not set when it should be.",
        "!!! All ebuilds that could satisfy \"=sys-apps/dbus-1.16.6\" have been masked.",
    ]),
    "apk": ([
        "* Pruning obsolete kernel: 6.18.62-0-generic...", "* Restarting early-modules...", "* Service 'early-modules' stopped.",
        "* Service 'early-modules' started.",
    ], ["* Service 'early-modules' failed to start.", "* Pruning obsolete kernel: 6.18.62-0-generic... failed"]),
    "moss": (["linux-firmware-amd64-microcode   20261019-49 -> 20261124-50   ", "linux-pam-base                  20250728-6 -> 20250728-7   "],
             ["linux-pam-base 20250728-6 -> 20250728-7 blocked by linux-pam"]),
    "eopkg": (["\x1b[36mExtracting the files of linux-firmware\x1b[0m (50%)\x1b[36mUpgraded linux-firmware\x1b[0m"],
              ["\x1b[36mExtracting the files of linux-firmware\x1b[0m (50%)\x1b[31mProgram terminated.\x1b[0m"]),
    "nix": ([
        "Done. The new configuration is finding garbage collector roots...", "Done. The new configuration is removing profile version 12",
        "3547 store paths deleted, 1.7 GiB freed", "reloading the following units: dbus-broker.service, firewall.service",
        "removing obsolete file /boot/kernels/jyb28mnqm5vaxfggp513xkivabwqvkpy-linux-6.18.60-bzImage",
    ], [
        "warning: the following units failed: firewall.service", "error: cannot delete path '/nix/store/x-a' since it is still alive",
        "Failed to reload dbus-broker.service: Job failed.",
    ]),
    "guix": ([
        "\x1b[1;1Herror: video/video.c:grub_video_get_info:54:no video mode activated.", "error: no video mode activated.",
        "\x1b[0merror: video/video.c:grub_video_get_info:54:no video mode activated\x1b[H\x1b[J\x1b[1;1H\x1b[2;30HGNU GRUB  version 2.14",
        "\x1b[Kupdating files  72% ▕████████████████████▍       ▏", "note: currently hard linking saves  615.26 MiB", "nothing to be done",
        "substitute: looking up a substitute for 'console-setup-1.212'...",
        "\x1b[K 85% ▕█████████████████████████████▉           ▏building profile with 1 package...",
        "running profile hook of type 'linux-module-database'...",
        "guix substitute: warning: while fetching https://ci.guix.gnu.org/nar/lzip/lwfwzdky00b3jhhirjgkkixyrlz7a6b6-a: server is somewhat slow",
        "[   27.406786] shepherd[1]: Service guix-ownership is not running.", "2026-12-01 22:19:34 localhost -- MARK --",
        "[    1.457589] pci 0000:00:03.0: hash matches",
    ], [
        "error: file `/boot/grub/i386-pc/normal.mod' not found.", "error: no such device: 1234-ABCD.", "guix pull: error: Git error: early EOF",
        "guix substitute: error: download from 'https://ci.guix.gnu.org/nar/lzip/x' failed: 504, \"Gateway Timeout\"",
        "guix substitute: warning: while fetching https://ci.guix.gnu.org/nar/lzip/x: Connection refused",
        "[   27.406786] shepherd[1]: Service nscd failed to start.", "[   27.406786] shepherd[1]: Service nscd has been disabled.",
        "error: build of `/gnu/store/x-profile.drv' failed",
    ]),
    "freebsd": ([
        "Nothing to do.", "Your packages are up to date.", "Checking for upgrades (19 candidates): .......... done",
        "Processing candidates (1 candidates): . done", "No updates are available to install.", "No updates needed to update system to 14.5-RELEASE-p5.",
    ], [
        "pkg: Cannot solve problem using SAT solver", "Checking for upgrades (19 candidates): .......... aborted", "No mirrors remaining, giving up.",
        "No updates are available to install. Run '/usr/sbin/freebsd-update fetch' first.",
    ]),
    "ghostbsd": (["Nothing to do.", "Your packages are up to date.", "Deleting files: .. done"],
                 ["Deleting files: .. failed", "pkg: Fail to chmod /usr/local/bin/x: Operation not permitted"]),
    "hbsd": (["/tmp/tmp.URGnVQYF9J/update.tar                         416 MB 8203 kBps    52s"],
             ["/tmp/tmp.URGnVQYF9J/update.tar: truncated tar archive", "fetch: https://updates.example/update.tar: Not Found"]),
    "netbsd": ([
        "database for https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/amd64/11.1/All is up-to-date",
        "in-guest: the netbsd-11 daily is the one installed: no sysupgrade",
    ], ["could not fetch https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/amd64/11.1/All/pkg_summary.xz: Not Found"]),
    "alpinebsd": ([
        "ifdown: s6-rc: info: service fsck: stopping", "interface lo0 not configureds6-rc: info: service mountall successfully stopped",
        "login: s6-rc: info: service getty@tty00: starting", "s6-rc: info: service sshd successfully started", "interface vioif0 not configured",
    ], ["s6-rc: warning: unable to start service sshd: command exited 1", "login: s6-rc: fatal: timed out", "s6-rc: info: service sshd failed"]),
    "dragonfly": ([
        "Your packages are up to date.", "Checking for upgrades (3 candidates): ... done",
        "in-guest: base system: current, DragonFly_RELEASE_6_4 at fa3b19cbc1d785319e3359e67e3f806e59af267e",
        "reconnect to cluster: nc=1 focus=0", "connect to cluster: nc=1 focus=0", "c=1 focus=0", "us=0",
        "remount_hammer2: cluster_connect(/dev/vbd0s1d@ROOT) failed",
        "reconnect to cluster: nc=1 focmount_hammer2: cluster_connect(/dev/vbd0s1d@ROOT) failed",
    ], [
        "mount_hammer2: cluster_connect(/dev/vbd0s1d@ROOT) failed", "reconnect to cluster: nc=1 focmount_hammer2: /dev/vbd0s1d: Input/output error",
        "hammer2: cluster lost", "in-guest: base system: the build failed at fa3b19cbc1d785319e3359e67e3f806e59af267e",
        "os=1", "not", "reconnect", "reconnect to cluster", "c=1 focus=0 lost", "not us=0",
    ]),
    "ips": ([
        "Changed packages:\nopenindiana.org\n  consolidation/userland/userland-incorporation\n    0.5.11-2026.0.0.1 -> 0.5.11-2026.0.0.2",
        "omnios", "Download:    0/1001 items   0.0/32.6MB  0% complete ", "Download:  605/1001 items  11.2/32.6MB  34% complete (1.1M/s)",
        "Download: Completed 32.57 MB in 22.00 seconds (1.5M/s)", "in-guest: removing the old boot environment openindiana-2026:11:16",
        "Destroyed successfully", "in-guest: removing the boot environments' old snapshots: 12",
    ], [
        "in-guest: can't destroy the snapshot rpool/ROOT/openindiana-2026:12:14@install",
        "in-guest: removing the boot environments' old snapshots: ", "in-guest: pkg refresh --full failed: the guest's disk is full",
        "in-guest: removing the old boot environment ", "Unable to destroy .", "Download:  605/1001 items  11.2/32.6MB  34% complete (failed)",
        "omnios: the publisher's catalog is corrupt",
    ]),
}

# (group, how it begins): the patterns that take the lines above and have no $.  What follows is free text there: a mirror's
# address and curl's words, unit names, a download's speed, what is done with the packages; on a loader's console anything,
# every letter of it twice (the pattern itself says which words must not be in it).
OPEN_ENDED = [
    ("dnf", r"^\[MIRROR\] "), ("host", "^(?!.*(eerrrroorr|"), ("nix", "^reloading the following units: "), ("slackpkg", "^NK [ .]*N% "),
    ("tukit", "list:^The following (N )?(NEW )?"), ("zypper", "list:^The following (N )?(NEW )?"),
]


class Recurring(unittest.TestCase):

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            cls.known = json.load(f)

    def left(self, pm, raw):
        """What the sweep still reports of RAW for a guest of PM, no baseline."""
        return [x["line"] for x in J.sweep_lines({"update": raw + "\n"}, J.known_filter(self.known, pm), [])]

    def test_every_guests(self):
        for pm in (None, "apt", "freebsd", "slackpkg"):
            for x in EVERY_GONE:
                self.assertEqual(self.left(pm, x), [], (pm, x))

    def test_every_guests_errors_stay(self):
        for pm in sorted(BY_PM):
            for x in EVERY_STAY:
                self.assertEqual(self.left(pm, x), [J.normalize(x)], (pm, x))

    def test_a_number_alone(self):
        groups = {k for k in self.known if k not in ("about",) + J.EVERY_GUEST}
        self.assertLess(PRINT_NUMBERS, groups)
        for pm in [None] + sorted(groups):
            for x in NUMBERS:
                self.assertEqual(self.left(pm, x), [] if pm in PRINT_NUMBERS else ["N"], (pm, x))
            for x in NOT_ALONE:
                self.assertEqual(self.left(pm, x), [J.normalize(x)], (pm, x))

    def test_vm_updates_reasons_for_no_host_mount(self):
        """A guest that Linux can't mount: vm-update's note of it, whatever its words are now."""
        with open(os.path.join(REPO, "testvm/vm-update"), encoding="utf-8") as f:
            why = ast.literal_eval(re.search(r"^NO_HOST_MOUNT = (\{.*?^\})", f.read(), re.M | re.S).group(1))
        for system, reason in why.items():
            self.assertEqual(self.left(None, f"2026-12-04 05:55:50 host mount: passed by ({reason})"), [], system)

    def test_by_package_manager(self):
        for pm, (gone, _) in sorted(BY_PM.items()):
            for x in gone:
                # a list's heading alone is one line; "Changed packages:" is there already, accepted per guest
                self.assertEqual([y for y in self.left(pm, x) if y != "Changed packages:"], [], (pm, x))

    def test_their_errors_stay(self):
        for pm, (_, stay) in sorted(BY_PM.items()):
            for x in stay:
                self.assertIn(J.normalize(x.splitlines()[-1]), self.left(pm, x), (pm, x))

    def test_they_take_whole_lines(self):
        """Without its ^ or its $ a pattern takes the same words inside an error too."""
        loose = set()
        for pm, gone in [(None, EVERY_GONE)] + [(pm, gone) for pm, (gone, _) in sorted(BY_PM.items())]:
            lines = {J.normalize(y) for x in gone for y in x.splitlines()}
            for group in J.EVERY_GUEST + ((pm,) if pm else ()):
                for p in self.known[group]:
                    rx = p[len(J.LIST_MARK):] if p.startswith(J.LIST_MARK) else p
                    if any(re.search(rx, x) for x in lines) and not (rx.startswith("^") and rx.endswith("$")):
                        loose.add((group, next((b for g, b in OPEN_ENDED if g == group and p.startswith(b)), p)))
        self.assertEqual(sorted(loose), OPEN_ENDED)

    def test_only_its_own_package_manager(self):
        for pm, x in (("apt", "nothing to be done"), ("guix", "Generation complete."), ("xbps", "Destroyed successfully"),
                      ("freebsd", "[MIRROR] a-1-1.x86_64.rpm: Curl error (28): Timeout was reached for https://mirror.example/a []")):
            self.assertEqual(self.left(pm, x), [J.normalize(x)], (pm, x))


if __name__ == "__main__":
    unittest.main()
