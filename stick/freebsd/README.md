# The FreeBSD rescue image

`../make-img-bsd.sh freebsd` makes `backotter-live-freebsd-VERSION-amd64.img`,
a remaster of FreeBSD's official memstick (15.1-RELEASE) brought up to the
release's latest patch level with `freebsd-update`, built in the
long-lived FreeBSD builder VM (`vms/freebsd15-builder`, already running on
SSH port 2400; see `testvm/freebsd/builder-setup.sh`).  Write it raw to a USB
stick.  It boots with BIOS or UEFI, but not with Secure Boot on: FreeBSD's
loader isn't signed.

```
./make-img-bsd.sh [--test] freebsd [OUT_IMG]
./boot-test.py IMG bios --platform freebsd
./boot-test.py IMG uefi --platform freebsd
```

## Files

- `platform.conf`: the release, the builder VM, and `fetch`, which downloads
  the memstick and the release announcement into `~/backotter-work/img-media/freebsd/`
  and checks the memstick's SHA256 against the announcement, signed by the
  release engineer (FreeBSD publishes no signed checksum file; the same check
  as `testvm/make-freebsd.sh`'s).
- `build.sh`: runs in the builder.  `info` copies the memstick's root into
  `root/` and updates it (`freebsd-update -b root fetch install`, from
  FreeBSD's signed update server: the tree, not the builder), then reads the
  kernel version (`freebsd-version -k`, e.g. `15.1-RELEASE-p6`), the OpenZFS
  version (from `zfs.ko`) and its feature list
  (`/usr/share/zfs/compatibility.d/openzfs-X.Y`) from it; `assemble`, in the
  same directory, makes the image from that `root/`.
- `boot-tail.release`, `boot-tail.test`: the end of `loader.conf` in the
  release image and in its test copy (below).
- `loader/`: BackOtter's boot screen, in the place of the loader's menu
  (`../../docs/design/freebsd-boot-screen.md`).
- `checks.sh`, `config-checks.sh`: `boot-test.py --platform freebsd`'s checks.
  `loader-test.lua`: the boot screen's, which `boot-test.py` types into the
  image (it isn't part of it).

## The image

| MBR slice | Contents |
|-----------|----------|
| 1 | The memstick's ESP, with the updated root's `loader.efi` as `EFI/BOOT/bootx64.efi` |
| 2 | Active.  BSD label; `a` is the root, UFS2 labelled `BACKOTTER-xxxxxxxx` |
| 3 | The config partition: FAT16 (type 0x06) `BACKOTTER`, 256 MiB (32 before 2026-11-26) |

The root UFS label ends in the first 8 hex digits of the image ID, so neither
a stick written from another BackOtter image nor a FreeBSD installer stick
(labelled `FreeBSD_Install`) in the same machine can stand in for the root.
Sticks written from the same image share the label, though: with two of them
plugged in, `/` (and so the config partition found through it) may come
from the other one.  `/etc/fstab`
names it, and the loader takes the root from there.  BIOS boot goes through
the MBR boot code, then `boot1`/`boot2` in the BSD label, as on the memstick.

What changes from the memstick:

- The installer is gone: `/etc/rc.local` (which starts it) and
  `/usr/freebsd-packages` (the 750 MB of packages it installs, as pkgbase).
- The root is read-only, as on the memstick (`ro` in fstab,
  `root_rw_mount="NO"`).  `/var` and `/tmp` are tmpfs through rc.conf's
  `varmfs`/`tmpmfs` (on by themselves for a read-only root); `/etc`, `/root`
  and `/home` are tmpfs through FreeBSD's own diskless setup: `/etc/diskless`
  makes `/etc/rc` run `/etc/rc.initdiskless`, which mounts a memory file
  system on each `/DIR` that has a `/conf/base/DIR` and copies that into it.
  `/conf/base/etc` is the image's `/etc` hard-linked, so it costs no space.
  The sizes are caps (tmpfs takes memory only as files fill it): `/tmp` and
  `/root` 1 GiB (restic's and rustic's caches live under `/root/.cache`),
  `/var` 256 MiB, `/home` 64 MiB, `/etc` 20 MiB.  `/mnt` is a tmpfs too
  (fstab), so that `bko-holt load` can make its target, `/mnt/bko-target`,
  and what goes under it before anything is mounted there: `zpool create -R`
  makes the new pool's own mountpoint at once.
- `rc.conf.local`: host name `backotter`, DHCP on every interface
  (`ifconfig_DEFAULT`, in the background, as on Linux), sshd off,
  sendmail off, no dump device.  ZFS stays off (`zfs_enable` is unset), so no
  pool is imported.
- `loader.conf`: the kernel's console on the screen and the first serial
  port both (`boot_multicons`; uart0 at 115200 is a console through
  `device.hints`' flags), for IPMI serial-over-LAN.  The screen is the
  primary console, which gets rc's output and prompts (single-user mode,
  fsck), and the loader menu shows there only (and on serial only through
  the firmware's console redirection), as with the Linux image's default
  entry.  The test copy names `comconsole` in `console=`, which makes serial
  primary and puts the loader menu there too, as the Linux image's `--test`
  makes its serial entry the default; `console=` lists the screen as both
  `vidconsole` (the BIOS loader's name) and `efi` (the UEFI loader's).  The
  menu waits for a key (`bko_menu_delay="NO"`); in the test copy it starts the
  rescue after 3 seconds.  FreeBSD's own menu, which comes when ours can't,
  and the loader's C code do so after 10 (`autoboot_delay`).  Those lines are the file's end,
  `boot-tail.release`: `../img-one.sh` makes the test copy from the release
  image by writing `boot-tail.test` over it (`../img_pair.py`; the two are as
  long as each other), and nothing else differs.  `--test` builds such an image
  by hand.  The memstick's "Installer" branding is
  gone.  `kern.geom.raid.enable="0"` keeps graid from tasting the machine's
  disks at boot, which would start their RAID volumes and rebuild a dirty
  one (`../../docs/design/ro-boot-other.md`); `sysctl
  kern.geom.raid.enable=1` and a retaste bring them back.
  `kern.vt.color.0.rgb` puts dark slate behind the kernel's messages.
- `/boot/lua/local.lua` and `/boot/lua/backotter*.lua`, with the pictures in
  `/boot/images/backotter/`: BackOtter's menu.  FreeBSD's `loader.lua` reads
  `local.lua` just before its own menu; no file of FreeBSD's changes.
- `backotter-backup.lua`, one of these, starts a backup to the stick for that
  menu's row "Back up this PC".  It also adds the entry "Back up this PC to this
  stick" to FreeBSD's own menu, which comes only when BackOtter's can't
  (`../../docs/design/freebsd-stick-backup.md`, "How the menu entry works").
  Item 5 of the console's menu starts a backup too.  The loader's Lua has no
  `table` library.  `build.sh` stops when the parent's loader no longer looks
  for `local.lua`, when its menu isn't the one the entry was written for, when a
  tool that the backup runs is missing, or when the image is over 4 GiB, where
  the stick's own backups begin.
- getty runs BackOtter's console (`/usr/local/lib/backotter/console`, from
  `../bsd/`) as root on `ttyv0` and the serial console (`ttyu0`-`ttyu3`, on
  whichever is the console): `gettytab` entries `backotter` and
  `backotter.serial` with `al=root` and `lo=`, as agetty's `--autologin
  --login-program` on Linux.  `ttyv1`-`ttyv7` log root straight into a shell
  (`al.Pc`), like Linux's tty2-tty6.
- sshd: `../bsd/sshd_config.backotter`'s lines first in `sshd_config`; no
  host keys (`remote-access` makes them).
- `/usr/local/bin/restic-bko`, `rustic-bko` and `bko-holt` (from
  `~/backotter-work/holt-bin/freebsd/`, `BKO_HOLT_BIN`), and the marker
  `/.disk/backotter.json`.  make-img-bsd.sh builds without a rustic-bko (with
  a warning) if there is none for freebsd; the boot test's rustic-bko check
  then fails, since the FreeBSD image is meant to have both.
  `build-rustic.sh [--setup] [PORT]` builds it natively in a throwaway copy of
  the `freebsd14` test guest (not the builder) into `bko-bin/freebsd/`, so
  that the binary also runs on FreeBSD 14 (one built on 15 needs 15's libc
  symbol versions); see `../build-rustic-native.sh` for `SRC=` (local trees)
  and the rest.

## Notes

- **QEMU's USB stick on xHCI.**  FreeBSD 15.1 can't read QEMU 10's emulated
  USB stick (`usb-storage` on `qemu-xhci` or `nec-usb-xhci`) with its default
  1 MiB maximum I/O: reads bigger than one USB transfer come back garbled
  (umass: "bad CSW signature"), and the root never mounts.  The stock memstick
  hangs the same way, and 128 KiB isn't small enough; 64 KiB
  (`kern.maxphys="65536"`) would do.  On EHCI it reads the stick fine, so
  `boot-test.py` gives FreeBSD an EHCI controller (`USB_CONTROLLER`) and
  the test copies keep FreeBSD's default, as real sticks do.
- **Typing into the serial console.**  FreeBSD's `sh` edits lines (libedit)
  on a terminal and mangles long lines typed fast, and the serial driver
  holds only 384 bytes while the system is busy, dropping the rest.
  `checks.sh` turns line editing off first and keeps each line under 300
  characters, putting longer logic in scripts it writes with here-documents.
- **No Python** in the base system.  The checks read JSON, `settings.json`'s
  format and schema among it, with `flua` (FreeBSD's Lua, with libucl).
- On the serial console root's `.profile` runs `resizewin`, which waits a
  second for a terminal that doesn't answer ("resizewin: timeout reading from
  terminal").  Harmless.
