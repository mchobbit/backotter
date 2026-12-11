# The Haiku rescue image

`../make-img-bsd.sh haiku` makes `backotter-live-haiku-VERSION-amd64.img` from
Haiku's official anyboot image (R1/beta6), built in a throwaway `--snapshot`
copy of the `haiku6` test guest (`testvm/make-haiku.sh`).  Its packages are
updated: each of the anyboot image's is replaced by the guest's version where
that differs, and testvm's vm-update keeps the guest up to date from Haiku's
r1beta6 repository (`pkgman full-sync`), so the image gets the guest's last
update.  An updated `haiku_loader` package brings the guest's
`haiku_loader.efi` to the ESP as well.  Write it raw to a
USB stick.  It boots with BIOS or UEFI, but not with Secure Boot on: Haiku's
`haiku_loader.efi` isn't signed.

```
./make-img-bsd.sh haiku [OUT_IMG]
./boot-test.py IMG bios --platform haiku
./boot-test.py IMG uefi --platform haiku
```

It carries `rustic-bko` only: restic isn't ported to Haiku (Haiku's Go is
1.18, restic needs 1.25), so `platform.conf` sets `RESTIC_REQUIRED=no`.

## Files

- `platform.conf`: the release, the build VM (logged in as `user`, Haiku's
  uid 0), and `fetch`, which puts `haiku-r1beta6-x86_64-anyboot.iso` and its
  `.minisig` in `~/backotter-work/img-media/haiku/` (symlinks to the `haiku6`
  guest's copies where it has them) and checks the image with minisign
  against Haiku's signing key, as `make-haiku.sh` does.
- `build.sh`: runs in the VM (bash).  `info` reads the hrev from the official
  image's `haiku` package; `assemble` makes the image.
- `mbr.py`: writes the image's MBR partition table (Haiku has no
  command-line partitioner; the VM has Python).
- `console`, `remote-access`: Haiku's own versions of `stick/bsd`'s, which
  they replace in the build (`BUILD_FILES`).
- `boot`, `on-serial.py`: BackOtter's boot job and its serial console
  (below).
- `checks.sh`, `config-checks.sh`: `boot-test.py --platform haiku`'s checks.
- `build-rustic.sh`: builds `rustic-bko` natively in a `haiku6` copy, from
  the pushed fork or local trees (`SRC=`); `../build-round.sh` runs it on
  Chopin in every round, so each round's binaries include Haiku's.

## The image

| MBR partition | Contents |
|---|---|
| 1 | Type 0xEB, active: BFS `BackOtter`, the system |
| 2 | Type 0xEF: the official image's EFI system partition, as is (`EFI/BOOT/BOOTX64.EFI` is `haiku_loader.efi`) |
| 3 | Type 0x0E: the config partition, FAT16 `BACKOTTER`, 256 MiB (32 before 2026-11-26) |

The MBR's boot code is `writembr`'s, partition 1's boot block
`makebootable`'s, as Haiku's Installer leaves a disk.  Partition 1 holds the
official image's `system` and `home`, copied with their attributes
(`copyattr`), without the install media's `_packages_` and `_sources_`, with
the updated packages in `system/packages`, and
cut to its contents plus 256 MB.  The official image's ISO9660 part (for CDs)
isn't kept: the image is for USB sticks.

The system is **read-write**, unlike the other images'.  Haiku puts a write
overlay over its boot volume only on read-only media (CDs; see
`vfs_boot.cpp`), and a USB stick isn't one, so Haiku's own live USB sticks are
read-write too.  The system's files are read-only all the same (packagefs);
what Haiku writes is settings, logs and caches.  What BackOtter adds at run
time, the boot job forgets at the next boot.

What changes from the official image:

- Host name `backotter`; DHCP on every interface (net_server's default).
- sshd doesn't start at boot: `network/services` no longer lists it.
  `stick/bsd/sshd_config.backotter`'s lines come first in `sshd_config`, and
  there are no host keys.
- `remote-access` creates `backotter` (home in `/boot/system/var`) and gives
  it a one-time password, and `user`, Haiku's uid 0, the same one for `su`.
  Haiku's registrar keeps the users, so the passwords go through `passwd`, on
  a pseudo-terminal (Python's `pty`): editing `/etc/shadow` doesn't reach the
  registrar.  sshd refuses `user` (`PermitRootLogin no`, `AllowUsers
  backotter`); Haiku has no other uid 0 to refuse.  It makes host keys and
  starts sshd once package_daemon's first-boot processing is over (its
  `system/packages/administrative/transaction-N` directory gone, so
  `sshd_keymaker.sh` isn't writing the same keys), or after 30 s all the
  same; sshd logs to `/boot/system/var/run/backotter/sshd.log` (`-E`), not to
  syslog, whose port can hold a writer up.  It says remote access is on only
  once sshd takes connections on port 22 (up to 20 s), as the BSD images'
  `remote-access` does (30 s); a failure ends with sshd's last two lines.
- openssh's `sshd` user (sshd's privilege separation) and group are in the
  image's `passwd`, `group` and `shadow` (`build.sh`, `sshd_user`), as
  package_daemon's first-boot processing would add them: that processing
  runs on its own after the boot, and without a graphics card it had not
  added the user 160 s into a boot (sshd then exits, "Privilege separation
  user sshd does not exist").  package_daemon finds it there and keeps it.
- The boot job: `system/settings/launch/backotter` has launch_daemon run
  `boot` at every boot, once the registrar is up.  It deletes `backotter`,
  `user`'s password, the host keys and the console's note (and stamps
  `/tmp/backotter-booted`), then runs the
  console on the first serial port (`/dev/ports/pc_serial0`, 115200 baud),
  again whenever it exits, as getty does on the BSD images.  Haiku's serial
  ports stay raw (`tcsetattr` succeeds and changes nothing: no echo, no line
  editing, no ^C, no CR/LF translation) and can be open only once at a time,
  so `on-serial.py` runs the console on a pseudo-terminal and copies bytes
  between it and the port.  The kernel's log stays off the serial port
  (`serial_debug_output false`, Haiku's default): `pc_serial` leaves out the
  port the kernel uses.
- The stick's first boot makes sshd host keys anyway: package_daemon runs
  every package's first-boot script once, openssh's `sshd_keymaker.sh` among
  them (first-boot processing stays: other packages' setup is in it too).
  Those keys are that boot's own, unique to the stick, and the next boot's
  reset deletes them; `sshd-off-at-boot` checks that no host key is
  older than the boot job's stamp.
- On the desktop, the UserBootscript opens the console in a Terminal window
  titled `BackOtter`.  The welcome window (language, keymap, "Install
  Haiku") would come first on a writable boot volume without `Locale
  settings`, so the build copies that and `Key_map` from the build VM, as
  `testvm/haiku/install.sh` copies them into the test guest (English,
  US-International: "Try Haiku"'s defaults).  Haiku has no virtual
  consoles: its desktop is the screen.
- The stick mounts nothing by itself (`docs/design/ro-boot-other.md`):
  `home/config/settings/mount_server` has all five of mount_server's
  switches off (`initialMountRestore`, `initialMountAll`,
  `initialMountAllBFS`, `autoMountAll`, `autoMountAllBFS`), so neither a
  boot nor a disk plugged in later mounts, and so writes, a volume on
  another disk; without the file, Haiku mounts the volumes mounted at the
  last clean shutdown and any volume that appears, read-write, and BFS
  replays their journals.  `build.sh` makes the file with Haiku's own
  `BMessage` (libbe, through Python's ctypes) and reads it back with
  `message`; the `ro-boot-mount-server` check checks it on the booted
  stick.  Tracker's Mount menu still mounts a volume on request.  A user
  who turns automount on in Tracker's Mount settings gets that, and the
  stick keeps it (the file is on the stick's BFS) until it is turned off
  again or the stick is written anew.
- Every shell's prompt ends in `# ` (`non-packaged/data/profile.d`): every
  process on Haiku is uid 0's.
- `rustic-bko` in `/boot/system/non-packaged/bin`, from
  `~/backotter-work/bko-bin/haiku/` (`BKO_BIN`), `bko-holt` beside it from
  `~/backotter-work/holt-bin/haiku/` (`BKO_HOLT_BIN`, a pinned set of holt's builds), the marker in
  `/boot/.disk/backotter.json` (mode 444).  `zfs` is null: Haiku has no ZFS.
  `kernel` is the hrev, as the first word of `uname -v` says it
  (`hrev59866+79`).

## Testing in QEMU

`boot-test.py --platform haiku` boots it on q35 with an xHCI stick, as the
Linux image, talks to the console on the serial port, and powers off with
`shutdown -q`.  Its `boot-reset` check runs the boot job's reset by hand
after `remote-access`, since the test boots only once.
