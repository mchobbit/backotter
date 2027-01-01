# KaOS 2026.11 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/kaos-bootstrap.sh` installs KaOS 2026.11 on the
Thinkpad (Intel N100, Secure Boot off) from the rescue stick, as KaOS's
Calamares does "Erase disk" with "Encrypt system" and every other choice at
its default. The result is a stock installer-made system for BackShot1.
`kaos-bootstrap-qemu.sh` rehearses it in QEMU. The unit tests are in
`testvm/test2/tests/test_kaos_bootstrap.py`. Status: written, unit-tested and
`bash -n` clean. The QEMU rehearsal (run kaos-wt-run3, 2026-12-11) got
through package_removal and stopped at the script's own image check, which
was wrong (item 3 below). Rehearsal 4 (kaos-wt-run4, 2026-12-11) got past
the initramfs, Limine and the NVRAM entry and stopped at the SSH step's
`sshd -T` check, which was wrong too (item 6 below). Rehearsal 5
(kaos-wt-run5, 2026-12-11) installed (`BKO-KAOS-INSTALL-OK`), but the
installed disk never asked for its passphrase: a stock KaOS 2026.11
"Encrypt system" install with Limine cannot unlock its root, on QEMU and on
the Thinkpad alike ("The stock install does not unlock", below). The
user's decision (2026-12-12): the script adds `rd.luks.uuid=luks-U` to both
entries of `limine.conf`, its one deviation from the installer in the
installed system. Rehearsal 6 (kaos-wt-run6, 2026-12-12) installed,
unlocked at the typed passphrase and booted. Four checks failed, all fixed
("Rehearsal 6", below). Rehearsal 7 (copland, 2026-12-12) PASSed, 43 checks.
Rehearsal 8 (cinqcent, 2026-12-13, 79377dde: the NVMe behind a PCIe root
port) PASSed, 45 checks, 0 FAIL; its logs are in cinqcent
`/bkoscratch/kaos-wt/run8-logs`. The real run on x13 PASSed the same day
("Result: x13", below).

KaOS is a rolling, KDE-only distribution with its own repositories (not Arch),
dinit as init (not systemd), dracut, and Limine as the default boot loader.
os-release has `ID=kaos` and no `VERSION_ID`.

## Sources (read-only clones, nothing run from them)

- **KaOS/calamares `eae8e6e`.** `settings.conf`, `src/modules/*/*.conf` and
  the Python modules: partition, mount, unpackfs, machineid, keyboard,
  localecfg, dracutlukscfg, fstab, dracut, usersq, networkcfg, userkf5,
  driver_cleanup, package_removal, limine and umount.
- **KaOS/live-uefi `db17c8b`.** `build.sh`, `mkkdeosiso`, `options.conf`,
  `isomounts`, `dracut-live.conf` and `limine-efi.conf`: the ISO's layout,
  its layers and its label.
- **KaOS/core `407eb734`.** PKGBUILDs for linux (`99-linux.hook`,
  `dracut-install`), dracut, dracut-live, limine, dinit, dinit-services,
  openssh, filesystem and systemd-dinit.
- **Not available.** The apps repository: kpmcore, networkmanager, avahi,
  hardware-detection, and limine's own pacman hook.

The ISO's sha256 (`4d55b45c…6757`) is pinned. Its signature, `.iso.sig`
against `KaOS.asc`, is checked on the build hosts before staging. The key's
fingerprint has not been recorded yet.

## How the script replays the installer

The script replays `settings.conf`'s exec sequence, in order. The tools it
uses are the ISO's own: `root-image.sqfs`, with the ISO's other layers
stacked on top of it as dracut-live's `mount-layers.sh` does, under a tmpfs,
chrooted into. At run time it reads the ISO's `settings.conf`, module
configs and module code again. It stops with the reason wherever they differ
from what it replays: the exec list, each config value it relies on, and the
pacman, limine, dracut and userkf5 commands word for word. It evaluates the
limine module's `create_conf` lines from the module's syntax tree and
compares them with its own `limine.conf` (once before the erase, with a
placeholder UUID, and again with the volume's).

**Disk** (GPT, UEFI; doAutopartition, no `partitionLayout`):

| # | start | size | type | GPT name | contents | mount |
|---|---|---|---|---|---|---|
| 1 | 2 MiB | 512 MiB | ESP (EF00, set again by the limine module's sgdisk) | KaOS | FAT32 (`mkfs.fat -F32 -I`) | /boot, `defaults,umask=0077` |
| 2 | after p1 | rest | Linux | none | LUKS1 `luks-<UUID>` (`-s 512 --batch-mode --force-password --type luks1`), XFS (`mkfs.xfs -f`) | /, `defaults` |

There is no swap and no `/crypto_keyfile.bin`, because /boot is not
encrypted.

- **fstab** lists the ESP (pass 2), then / (pass 1). Because the root's
  disk is an SSD, it also gets `tmpfs /tmp tmpfs defaults,noatime,mode=1777`.
  Lines are formatted as the fstab module's Python formats them.
- **crypttab** has one line, `luks-U UUID=U none ` with no options.
- **dracutlukscfg** writes `calamares-luks.conf` (`install_items+=" /etc/crypttab "`).
- **The dracut module** builds `/boot/initramfs-linux.img`.
- **package_removal** then removes init-live and dracut-live. That fires
  linux's `99-linux.hook`, whose `dracut-install` builds
  `initramfs-linux.img` and `initramfs-linux-fallback.img` again.
- **The limine module** runs `sgdisk --typecode=1:EF00` and
  `efibootmgr --create`. The entry's label is "KaOS with Limine Bootloader"
  and its loader `\limine\BOOTX64.EFI`; there is no `EFI/BOOT` fallback. The
  module then writes `/boot/limine/limine.conf`. Its two entries (normal and
  fallback) carry `quiet cryptdevice=UUID=U:luks-U root=/dev/mapper/luks-U
  resume=/dev/mapper/luks-U rw`. dracut ignores `cryptdevice=`, and nothing
  else on that line or in the images makes it open the volume: the system
  this makes does not boot (below, "The stock install does not unlock").
  The script then adds ` rd.luks.uuid=luks-U` after `rw` in both entries
  (the user's decision, 2026-12-12).

**Other modules, as the installer runs them:**

- **machineid:** dbus's machine-id and a new random seed.
- **localeq:** Europe/Paris.
- **keyboard:** `vconsole.conf` `KEYMAP=us`, X11 `00-keyboard.conf`, and
  `/etc/default/keyboard`.
- **localecfg:** `locale.gen.bak` copied back first, then en_US.UTF-8.
- **usersq:** `tester`, with the default groups and any that are missing
  added by groupadd. sudoers gets `%wheel ALL=(ALL) ALL`. Root has its own
  password. Both passwords are random and kept in `/root/*-password`
  (mode 600).
- **networkcfg:** the live resolv.conf.
- **userkf5:** its skel files come from the live `/etc/skel`. It also sets
  `setcap` on ping and writes the ISO label to `/etc/KaOS-release`.
- **driver_cleanup:** removes unused `xf86-video-*` and wacom.
- **nonfree_drivers:** does nothing, because the licence is declined by
  default.
- **package_removal:** removes calamares, welcome, hardware-detection,
  init-live, dracut-live, grub, refind-efi, zfs-kmod, libreoffice, and
  virtualbox-guest-utils outside VirtualBox.

**BackShot1 additions:**

- root logs in by key only: a drop-in, only if `sshd_config` includes
  `sshd_config.d`, and in every case checked with `sshd -T`
  (`PermitRootLogin` `prohibit-password` or `without-password`,
  `PubkeyAuthentication yes`, keywords in any case). KaOS's stock
  `sshd_config` has no Include and leaves `PermitRootLogin` at OpenSSH's
  default, `prohibit-password`, so it is left as it is.
- The fixed host key.
- `sshd`, `avahi-daemon` and NetworkManager linked into
  `/etc/dinit.d/boot.d` (`../NAME`).

**Where the script differs from the installer:**

- dracut runs with `--kver`, because the running kernel is the stick's.
- Parts of the live session are stood in for:
  - `/var/log/used_gfx` by the stick's loaded DRM drivers;
  - `Xorg.0.log` as naming no wacom;
  - the live resolv.conf by the stick's;
  - the session log by a one-line note.
- Passwords are set by `chpasswd -c YESCRYPT`, with SHA512 as fallback,
  rather than the module's crypt call.
- The root partition ends where sfdisk puts it, not at Calamares's
  `lastUsable - 67`.
- `limine.conf` gets `rd.luks.uuid=luks-U` at the end of both entries'
  command lines (`limine_rd_luks`; "The stock install does not unlock",
  below). The edit refuses unless there are exactly two `kernel_cmdline:`
  lines, each naming `root=/dev/mapper/luks-U` and ending in the
  installer's `rw` or already carrying the token (a second run changes
  nothing). The module's `limine.conf` is checked to the byte before the
  edit and the edited one after it, both before the erase (on a made-up
  UUID) and at the limine step; the written file must then have the token
  in both entries.
- `limine.conf` is written before the NVRAM entry is made (the module does
  it the other way round), so a stop in between leaves no entry for a loader
  without its configuration.
- Before `efibootmgr --create`, firmware entries labelled exactly "KaOS with
  Limine Bootloader", or naming one of the erased disk's old partitions
  (their PARTUUIDs are recorded before the erase), are deleted. The
  installer leaves them; a test machine reinstalled again and again would
  fill its NVRAM. A run that erased the disk and stopped before the limine
  step forgets the old partitions' GUIDs; their entries then stay.
- Files written into the target from outside it are refused if any link on
  their path leads out of it (`realpath -m`).
- The run ends only once nothing of the new system is mounted in any mount
  namespace and the volume is closed; otherwise it says what is left open.

## Unverified until the ISO is read (each one stops the run if wrong)

All of these but the images' contents (3) are checked against the ISO
(root-image.sqfs, which is all unpackfs copies, and the live layers) before
the disk is erased, so a wrong guess stops the run with the disk untouched.

Read from the 2026.11 ISO (2026-12-11, the files extracted and the script's
pre-erase checks run against them, no disk): every Calamares config value
and module line the script checks matches, and the limine module's
`limine.conf` is the script's to the byte. The first rehearsal stopped on
mount.conf: `ssdOptions` and `hddOptions` appear there only in comments, and
the check now ignores comments (as do the other config and module-code
checks). Marked **(read)** below: confirmed from the ISO's files.

1. **kpmcore's LUKS1 arguments.** The script reads libkpmcore's UTF-16
   strings and stops if `--use-random`, `--key-size`, `--hash` or `--pbkdf`
   sits by `luks1`. (Kubuntu's kpmcore 25.12 passed them for LUKS2.)
   **(read, the check passes)** KaOS ships kpmcore 26.08.3
   (`/usr/lib/libkpmcore.so.26.08.3`); by `luks1` sit `-s --batch-mode luks1
   luksFormat open --tries close`, and then `--use-random --sector-size 4096
   --key-size --hash sha512 luks2 --pbkdf`, which by their order are LUKS2's.
   `--force-password` is elsewhere in the string table. Strings cannot prove
   which class uses which; only a real installer's `luksDump` (Hash spec
   sha256, MK bits 512) would.
2. **The kernel and the loader in root-image.** Exactly one kernel, looked
   for in `/lib/modules` (KaOS is not usr-merged: its linux package's
   `modules_install` and kmod's default module dir are `/lib/modules`), then
   `/usr/lib/modules`, with its `modules.builtin` (KaOS builds nvme in, so a
   hostonly image has no `nvme.ko` and needs none) and `/boot/vmlinuz-linux`.
   `root-image.sqfs` must have `/boot/limine/BOOTX64.EFI`. The limine package installs
   `/usr/share/limine/BOOTX64.EFI`; its hook, presumably the step that copies
   it, was not read. **(read)** One kernel, `7.2.15-1` in `/lib/modules`
   (`extramodules-7.2` beside it has no `kernel` dir), with
   `modules.builtin`; `/boot/vmlinuz-linux` and `/boot/limine/BOOTX64.EFI`
   are in root-image (and `99-limine.hook`).
3. **The fallback initramfs.** The pacman hook's `dracut-install` must
   build for root-image's kernel and name `initramfs-linux-fallback.img`
   (checked before the erase), and both images must be remade after
   package_removal. Each must hold dracut's crypt module, cryptsetup, the
   installer's crypttab, `dm_crypt`, `xfs` and the root disk's drivers. The
   script checks all of this with `lsinitrd`. **(read: the hook)**
   `KERNEL_VERSION=7.2.15-1`; it builds `initramfs-linux.img` and, with
   `--no-hostonly`, `initramfs-linux-fallback.img`, both with `--omit
   "systemd dracut-systemd ..."`. The images' contents are checked only at
   run time. **(rehearsal kaos-wt-run3, 2026-12-11)** Both images were
   remade and hold all of it: `lsinitrd -m` lists `crypt` and `crypt-lib`
   in each, both have `usr/sbin/cryptsetup` (KaOS's `/usr/sbin` is a real
   directory), `dm-crypt.ko.zst` and `xfs.ko.zst`; nvme is built in. The
   main image is host-only (26 MiB, 20 dracut modules), the fallback generic
   (82 MiB). Their crypttabs differ, as dracut makes them: in host-only mode
   70crypt keeps only the host's LUKS entries and writes `UUID=U` as
   `/dev/disk/by-uuid/U`, so the main image has `luks-U
   /dev/disk/by-uuid/U none`; the fallback keeps the installer's file. The
   run stopped with "/boot/initramfs-linux.img has no cryptsetup" only
   because the check was wrong: `lsinitrd` prints `cpio -tv` lines (mode,
   owner, size, date, then the path with no leading `/`), and the check's
   `(^|/)usr/s?bin/cryptsetup$` wanted a `/` or nothing before `usr`. The
   crypttab check (`UUID=` only) would have stopped it next. Both checks
   are now `initramfs_lacks` (unit-tested with that run's lsinitrd lines),
   which takes the path after the listing's fields and either crypttab
   form, and names everything missing at once. The install's chroot was not
   the cause: dracut found the LUKS layer under `/` (its crypttab filter
   kept the entry), and the chroot has the mounts of Calamares's
   `mount.conf` (`/dev` bound, proc, sysfs, tmpfs `/run`, `/run/udev`
   bound, efivarfs).
4. **dracut's hostonly default.** `01-kaos.conf` is not installed. The
   script prints the hostonly settings in effect. **(read)**
   `/etc/dracut.conf.d` is empty and `/usr/lib/dracut/dracut.conf.d` holds
   only flavour subdirectories (`hostonly/`, `generic/`, ...), which dracut
   does not read (it reads `*.conf` in `/etc/dracut.conf.d` and
   `/usr/lib/dracut/dracut.conf.d`, not subdirectories): no hostonly
   setting. The dracut module passes `--hostonly`; the pacman hook passes
   nothing for the main image, and dracut 112's own default is host-only
   (`hostonly="-h"` unless a setting says `"no"`), so that image is
   host-only too, and the fallback is generic through `--no-hostonly`.
5. **The ISO's other layers** (`10-overlay.sqfs`: live `/etc/skel` and
   locale). The script reports them, and checks that every skel file userkf5
   copies exists. **(read)** root-image's `/etc/skel` is empty; the 22 files
   userkf5 copies are all in 10-overlay's `/etc/skel`, which also has
   `/etc/locale.gen`. No Calamares file is in the overlay.
6. **dinit service names** for sshd, avahi and NetworkManager (tried as
   `avahi-daemon`/`avahi` and `NetworkManager`/`networkmanager`),
   `/etc/dinit.d/boot.d`, and that `/sbin/init` is dinit (dinit's package
   links it). Also the image's tools (dracut, lsinitrd, pacman, chpasswd,
   sshd and the rest) and, when `sshd_config` has no Include of
   `sshd_config.d`, that it sets no other `PermitRootLogin`. **(read)**
   `sshd`, `avahi-daemon`, `networkmanager`; `boot.d` exists; `/sbin/init`
   and `/usr/sbin/init` link to `/usr/bin/dinit`; every tool is there
   (`python3` is 3.14); `sshd_config` has no Include and no active
   `PermitRootLogin`. **(rehearsal kaos-wt-run4, 2026-12-11; root-image
   read in a chroot on copland)** The run stopped with "sshd -T says ,
   and its sshd_config has no Include of sshd_config.d". KaOS's OpenSSH
   10.6p2 prints `sshd -T`'s keywords as `sshd_config` spells them
   (`PermitRootLogin prohibit-password`, `PubkeyAuthentication yes`), not
   lower-cased as older OpenSSH does, and the check wanted
   `permitrootlogin` in lower case. With the stock `sshd_config` and
   `ssh-keygen -A`'s keys, `sshd -T` exits 0 with nothing on stderr and
   prints 98 lines, among them `PermitRootLogin prohibit-password` and
   `PubkeyAuthentication yes`: the stock system already lets root in by key
   only, so nothing is added. The check is now `sshd_option` (unit-tested
   with that output), which matches the keyword in any case, drops a CR,
   and refuses unless there is exactly one value and it is the right one.
   Also read there: `/sbin/init` and `/usr/sbin/init` link to
   `/usr/bin/dinit`; `/etc/dinit.d/sshd` (`/usr/sbin/sshd -D`, depends on
   `loginready` and `rcboot`, both present) is not in `boot.d`, so the
   script links it; `avahi-daemon` and `networkmanager` are in `boot.d`
   already as `../NAME`, so the script leaves them.
   `kaos-bootstrap-qemu.sh`'s check after bs1-adopt wanted lower case too;
   it now reads `PermitRootLogin` (`prohibit-password` or
   `without-password`) and `PubkeyAuthentication yes` in any case.
7. **Config location:** `/etc/calamares` or `/usr/share/calamares`. Both
   are searched. **(read)** `/usr/share/calamares` (`modules-search: [ local
   ]`); no `/etc/calamares`; modules in `/usr/lib/calamares/modules`.
8. **systemd-detect-virt** on the live root, which is needed only in a VM
   for the VirtualBox test. **(read)** In root-image (`/usr/bin`), and so is
   `VBoxClient`: the VM branch runs.
9. **The ISO label:** `KAOS_YYYYMMDD`. **(read)** The first rehearsal
   passed this check.

## The stock install does not unlock (rehearsal 5)

**Seen (kaos-wt-run5, 2026-12-11, copland).** The install ended with
`BKO-KAOS-INSTALL-OK`. The "kaos" boot loaded Boot0002 "KaOS with Limine
Bootloader", Limine started the kernel, and then no passphrase prompt came:
the typer's keys were echoed on the console, and SSH never answered.

**Cause.** KaOS's dracut has no systemd module, so its crypt module (70crypt)
does not read crypttab to find the volume. Its `parse-crypt.sh` writes the
udev rule that queues `cryptroot-ask` only for `rd.luks.uuid=`,
`rd.luks.partuuid=`, `rd.luks.serial=` or `rd.auto`; the image's
`/etc/crypttab` is read by `cryptroot-ask` only once it runs. In host-only
mode, `module-setup.sh` would put `rd.luks.uuid=luks-U` in
`etc/cmdline.d/20-crypt.conf`, but only when `hostonly_cmdline` is yes. The
installer's dracut module and the linux hook's `dracut-install` (both
images) pass `--no-hostonly-cmdline`, so `etc/cmdline.d` is empty in both.
The limine module writes `cryptdevice=`, which is mkinitcpio's and which
dracut ignores. Nothing asks for the passphrase. dracut waits for
`/dev/mapper/luks-U` for `rd.retry` (180 s), then cancels the resume wait
and drops to its emergency shell. `resume=` is not the cause: its wait
ends as soon as the volume is open. No plymouth is in the images
(`cryptroot-ask`'s `type plymouth` fails), and the prompt would go to
`/dev/console`.

**Evidence** (an overlay of run 5's disk; `limine.conf` on the overlay's ESP
given test entries; `rd.debug` with `console=ttyS0`):

- Stock entry, `rd.debug console=tty0 console=ttyS0,115200 rd.shell` added,
  `quiet` dropped. The trace of `30-parse-crypt.sh` shows `PARTUUID=`,
  `SERIAL=`, `LUKS=` empty, `getargbool 0 rd.auto`, then straight to
  `echo 'LABEL="luks_end"'`: an empty `70-luks.rules`. No `cryptroot-ask`
  anywhere in the log. The initqueue loops on `devexists-/dev/mapper/luks-U`
  until `dracut Warning: Could not boot.` and `/dev/mapper/luks-U does not
  exist`. The fallback image traces the same.
- The same, with `rd.luks.uuid=luks-U` added: the rule queues
  `initqueue/settled/cryptroot-ask-nvme0n1p2.sh`, which runs
  `/sbin/cryptroot-ask /dev/nvme0n1p2 luks-U 0` and waits in `cryptsetup
  luksOpen -T5 -t 0 /dev/nvme0n1p2 luks-U` for the passphrase.
- The installer's command line, unchanged but for `rd.luks.uuid=luks-U`,
  with the rehearsal's typer (20, 30, 45 ... s): root's SSH answered 39 s
  after power-on, `/` on `/dev/mapper/luks-U`. So the typer, the screen and
  `resume=` are fine.
- The installer's command line, unchanged, with the typer: the screen shows
  each typed passphrase echoed, `dracut Warning: Cancelling resume
  operation. Device not found.`, `Could not boot.`, `/dev/mapper/luks-U does
  not exist`, `Dropping to debug shell.`, and the later rounds typed into
  `dracut:/#` as commands. The serial log shows only the firmware's lines
  (`quiet`, no `console=ttyS0`).

**The Thinkpad.** Affected too. Nothing here depends on QEMU: the same
installer writes the same `limine.conf` and the same images (the dracut
module's and the hook's commands are checked against the ISO), and nvme is
built in, so the disk is seen; nothing asks for it to be opened. A stock
KaOS 2026.11 "Encrypt system" install with Limine would show a black screen
for about three minutes and then dracut's emergency shell.

**Decision (user, 2026-12-12): add `rd.luks.uuid=luks-U` to both entries
of `limine.conf`.** It is the one fix proved to boot here (above). It is a
deliberate deviation from the installer, the only one in the installed
system; everything else on the command line stays the installer's. The
alternatives were `rd.auto` on the same line, or a dracut drop-in that puts
it in the images (`kernel_cmdline+=`; not checked against dracut 112's
handling with `--no-hostonly-cmdline`). Not taken.

`kaos-bootstrap.sh` does it in `limine_rd_luks` and checks the result to the
byte (above, "Where the script differs from the installer"; its header
records the deviation). The rehearsal checks that both entries carry the
token and that every boot's `/proc/cmdline` has it. bs1-manifest's
`KAOS_KEPT` holds `limine.conf` to the baseline's bytes, and the baseline
now has the token, so no change was needed there. Not known: whether KaOS
has fixed this upstream since 2026.11.

## Rehearsal (QEMU, on a KVM host)

`kaos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]` (PORT 2997) runs on a
40 GiB NVMe disk with serial `BKOKAOSTEST`, with a fake mybig512 and OVMF's
Secure Boot build with an empty store. Its boots:

1. **rescue:** the install. Then it checks the teardown and the NVRAM entry.
2. **kaos:** the passphrase is typed at dracut's prompt. It checks:
   - dinit `boot` STARTED, no service failed (`dinitctl list`'s `X` state
     marker, a non-zero exit status, a signal, "could not be launched", or
     the word "fail"), and the firmware booted
     `\limine\BOOTX64.EFI`;
   - the layout above, the ESP's files and `limine.conf`'s command line
     (both entries with `rd.luks.uuid=luks-U`), and `rd.luks.uuid=luks-U`
     on `/proc/cmdline` (every boot);
   - no installer packages, sshd and avahi in `boot.d`, and no leak.

   Then it runs bs1-adopt twice and records the family.
3. **kaos-drive:** runs only if the family is not A.
4. **kaos-nodrive:** the passphrase is typed. `bs1-verify --unlock` must say
   `UNLOCK=attended`, `luks-U typed`.

Order: run the first rehearsal before the real run, then fix what items 1-9
turn up.

### Rehearsal 6 (kaos-wt-run6, 2026-12-12)

The install, the LUKS unlock (`rd.luks.uuid=`) and the boot worked; root's
SSH answered 41 s after power-on. Four checks failed:

- **dinit's `hwclock` failed: a QEMU artifact.** The service is
  `/sbin/hwclock --hctosys` (util-linux; no `/etc/adjtime`, as the
  installer leaves it: the RTC is UTC). hwclock waits for the RTC's update
  interrupt and exits 1 when `select()` on `/dev/rtc0` times out after 10 s.
  With QEMU's HPET that interrupt never arrives: on copland, under the
  rehearsal's own q35/OVMF/KVM machine, `RTC_UIE_ON` then `select()` timed
  out twice; with `-machine hpet=off` it fired in 0.13 s. A real RTC ticks,
  so the Thinkpad is not affected. The rehearsal now runs with `hpet=off`
  and keeps "no dinit service failed" strict; it also saves each failed
  service's `dinitctl status` and `catlog` in `NAME-dinit-failed.txt`.
- **The ESP check was wrong.** The kernel shows `umask=0077` as
  `fmask=0077,dmask=0077`, and the check grepped for `umask=`. Start
  (4096 sectors, 2 MiB), size and GPT name were right. It now checks
  fmask and dmask, and `/tmp`'s mode 1777 by `stat` (tmpfs hides its
  default `mode=1777` in the options).
- **bs1-adopt said "kaos, under sysv"** and "couldn't start any of: ssh
  sshd". KaOS's `/sbin/init` is a link to `/usr/bin/dinit`, so PID 1's
  comm is `init`. `init_system` now takes PID 1's executable
  (`/proc/1/exe`) when the comm is `init`; dinit's `start_service` arm was
  already there. The missing `/etc/backshot1/luks-unlock` and the failed
  second adopt followed from it. `start_mdns` also names KaOS's D-Bus
  service, `dbusd`, should D-Bus not be running.

## HoltTest guest

**The exception (user, 2026-12-12).** An OS branch adds no farm guests
(docs/os-branches.md). For KaOS the user allowed one: a `kaos` guest for
HoltTest1, built on ONE farm host only and kept there, never put in the
vm-store (no `vm-store publish`, no other host's copy). It is the
installer's system as `kaos-bootstrap.sh` leaves it, booted once.

**How it is built.** `GUEST_OUT=DIR kaos-bootstrap-qemu.sh TEST_IMG ISO
WORK_DIR [PORT]`, DIR `~/backotter-work/vms/kaos` on that host. It is the
rehearsal's install (the same `kaos-bootstrap.sh`, the same serial check:
`BKOKAOSTEST`), with three differences:

- **The disk is virtio-blk** (`TARGET_BUS=virtio`, `/dev/vda`, the serial
  given to the device). dracut is host-only, so an NVMe install's images
  have no `virtio_blk`, and ht1.sh boots every guest on virtio.
  `kaos-bootstrap.sh`'s own image check then requires the virtio drivers
  the stick's sysfs names.
- **The firmware is vm-run's `--uefi --no-secure-boot`:** `OVMF_CODE_4M.fd`
  on a plain q35 (no SMM), with `OVMF_VARS_4M.fd`'s store. The limine
  module's entry is made in the store HoltTest boots from. `hpet=off`
  stays (see below).
- **The boots:** rescue, as in the rehearsal; then `kaos` without the
  drive, the passphrase typed, with the rehearsal's checks. `/tmp` is
  checked as the installer decides it: a tmpfs only when the stick saw the
  disk as an SSD (a virtio disk may be rotational, and then fstab has no
  `/tmp`). No bs1-adopt, no `kaos-drive`, no `kaos-nodrive`: BackShot1
  changes the system, and HoltTest restores the installer's.

When every check passes, it reads the store back (virt-fw-vars: the entry
`KaOS with Limine Bootloader` for `\limine\BOOTX64.EFI` on a partition,
which is ht1.sh's `GV_ENTRY`). It then makes DIR as `DIR.part` and renames
it. It refuses a DIR or `DIR.part` that exists. DIR holds what ht1.sh reads
of a guest's folder:

| file | what |
|---|---|
| `kaos.qcow2` | the installed disk after the clean power-off (`qemu-img convert`) |
| `uefi-vars.fd` | the store, with the Limine entry (there is no EFI/BOOT fallback) |
| `vm-run-options` | `--uefi --no-secure-boot` |
| `id_ed25519`, `.pub` | root's login key |
| `luks-passphrase` | the volume's passphrase, as typed (24 lower-case letters and digits, no final newline) |

ht1.sh boots the source and the restored disk each on a copy of
`uefi-vars.fd` (`--no-secure-boot` and a disk entry are what it needs for
that). It types `luks-passphrase` on the keyboard through QEMU's monitor
every 30 s from 25 s until SSH answers. It gives it to `vm-mount --key` and
to load's `--key-file`.

**Where.** ram-sizes.tsv's `kaos` row is measured, D 16 (kaos2's RAM-disk
peak, 14.0 GiB). That is over the small hosts' 10 GiB RAM
disks, and CLAUDE.md does not route around their ceilings, so the guest
belongs on a big host (it was built on Cinqcent). The rescue image and the ISO are copied
there from Copland's `~/backotter-work/kaos-wt`.

**dinit's hwclock under HoltTest.** vm-run gives QEMU's HPET, so dinit's
`hwclock` service fails on HoltTest's boots ("Rehearsal 6"). It fails on
the source's and the restored boots alike, and ht1.sh compares the two.

**bko-holt.** holt-bin's Linux build, promoted to every host (`COMMIT`
25848b09, 2026-12-12), has KaOS (`osrel.rs`) and `KAOS_DRACUT`
(fa55a1f0..dcb8aa99), so ht1.sh needs no `HT_HOLT`.

**Result (2026-12-12, approved by the user).** The guest was built on
cinqcent (`~/backotter-work/vms/kaos`, from 81f0214f; not in the vm-store).
HoltTest1 run `kaos1` (holt-bin 0b642f729731) gave `RESULT: PASS`: the
refusals and the dry run wrote nothing; partition, assemble (LUKS1),
format, mount, restore, boot and close passed; the restored disk unlocked
at dracut's prompt and booted alone through "KaOS with Limine Bootloader".
fsmeta: 0 differences, 9 from the boot stage (both initramfs images,
bko-holt's load log, `/tmp`, `/var/tmp`, `/var/log`). judge: 0 differences
of 762 fields, 10 ignored (usage counters, XFS's allocated-inode count, the
rebuilt initrd's size, the dumps' times). The user approved this restore
output on 2026-12-12. Records: cinqcent `/bkoscratch/holttest1d/kaos1`.

kaos1's boot-state check compared nothing ("boot state as the source's ()"):
dinit's `rcboot.sh` makes `/run/systemd/system`, so ht1.sh's `BOOTSTATE`
asked a `systemctl` that KaOS doesn't have, on both sides. Fixed 2026-12-13:
systemd must be PID 1, and KaOS gets the dinit branch (8d34ec22). The rerun
`kaos2` (cinqcent, 2026-12-13, the same holt-bin) gave `RESULT: PASS`, with
the same fsmeta and judge figures, and its check lists `down hwclock` (QEMU's
HPET, "Rehearsal 6") on the source and the restored system alike.

## Disk and network drivers (2026-12-13)

Found by tracing the x13 run on paper, before it ran. After package_removal
the script looks in both images for the drivers of the disk and of every
device above it, by the names the stick's sysfs gives. x13's NVMe is behind a
PCIe root port, whose driver `pcieport` is the module `pcieportdrv`: built in,
but with no `.ko` and no line in `modules.builtin`. The check would have
stopped the run with the disk erased and no `limine.conf`, NVRAM entry or
SSH. The earlier rehearsals had the NVMe directly on the root bus.

- A name for which KaOS's kernel has neither a `.ko` nor a `modules.builtin`
  line is dropped and printed, as bko-holt's `mkinitrd_rh.rs` does. The disk's
  own driver and its controller's are never dropped: without them the run
  stops, as it does when no driver is left. A module that exists but isn't in
  an image still stops it.
- The same list is worked out before the erase against `root-image.sqfs`'s
  kernel (`dm_crypt` and `xfs` too), and so is the driver of every network
  interface that has a device and a carrier (x13's is `cdc_ncm`, a USB
  adapter). One that is missing stops the run with the disk untouched.
- The NVMe rehearsal puts the disk behind a `pcie-root-port`, at the same PCI
  address in every boot, and checks that `bootstrap.log` says `pcieportdrv`
  was dropped. Rehearsal 8 (2026-12-13) PASSed with this change.

## Real run (a named testbed: x13)

The testbed is the one the user names; `x13.conf` (on `main`) has its serial
and drive label. `kaos-bootstrap.sh` and the ISO go in `backshot1/kaos/` and
the keys in `backshot1/keys/` on `bs1-x13`, partition 4 (ext4) of x13's own
rescue stick. Boot that stick, then run as root, detached, so that a dropped
SSH session doesn't stop it:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-x13 /mnt/bs1-backup
rm -f /run/kaos-bootstrap.log /run/kaos-bootstrap.exit
setsid -f sh -c 'd=/mnt/bs1-backup/backshot1
    bash $d/kaos/kaos-bootstrap.sh 214532A60C34 $d/kaos/KaOS-2026.11-x86_64.iso $d/keys x13
    echo $? >/run/kaos-bootstrap.exit' </dev/null >/run/kaos-bootstrap.log 2>&1
```

It is done when `/run/kaos-bootstrap.exit` exists: it must say 0, and the log
must have the line `BKO-KAOS-INSTALL-OK`. Then, BootNext to the new entry, so
that the firmware doesn't start the stick again:

```
n=$(efibootmgr | sed -n 's/^Boot\([0-9A-F]\{4\}\)\*\{0,1\} KaOS with Limine Bootloader.*/\1/p')
echo "$n"                      # exactly one number
efibootmgr -n "$n" && umount /mnt/bs1-backup && systemctl reboot
```

Someone at the machine types the passphrase (`keys/disk-passphrase`'s; it is
written nowhere else) at dracut's prompt. Every boot is attended (below), so
this run goes first in a series of restore tests.

### Result: x13, 2026-12-13, PASS

The user ruled on 2026-12-13 that this run counts as the gate's "A100 run"
(docs/os-branches.md): KaOS needs no run on the A100 before it merges.

Run `kaos-20261213-162117` (attended; the user typed the passphrase at three
boots). The bootstrap was 79377dde, the driver og1's 17ddf4b1 (its bs1-*
staged again from 9ef16a87 for `verify`), bko-holt 0b642f729731,
rustic-bko 0.12.0+backotter.8.

- Install: about 5.5 min from the stick. `pcieportdrv` was met and dropped,
  as foreseen; the host-only image and cdc_ncm (a USB adapter) worked.
- Phase 1: 295868 files, 9.6 GiB, 3.5 GiB in the repository on Bigfoot's
  REST server; `check --read-data` passed. The first run of a network
  repository through phase 1, plan, phase 2 and verify.
- Phase 2: `bko-holt load` wiped and rebuilt the disk (the restore stage 88 s),
  `rustic-bko diff` 0 differences, RESULT: PASS.
- verify on the first boot: RESULT: PASS. 312157 files compared, 0 missing,
  2 added and 19 changed, none unexpected; booted from the restored ESP's
  entry; the package list is the same. One check was n/a (failed services:
  the baseline was taken by a driver that didn't ask dinit); by hand,
  `dinitctl list` was the same before and after, all 41 services up.
- The stick must be in a laptop port: on a USB hub it dropped off the bus for
  10 s before the install, and the live system lost its root.
- Records: Bigfoot `~/backotter-work/backshot1-runs/214532A60C34/`, the
  restore's in `~/backotter-work/kaos-tools/x13-restore`.

## BackShot1 and bko-holt on KaOS

Done 2026-12-11 (og1/20261208; unit-tested only, not yet run on a KaOS
system):

- **bko-holt `osrel.rs`** has `("kaos", "*", "KaOS")`, so `dump` accepts
  KaOS; `"*"` also takes the missing `VERSION_ID`.
- **bko-holt load's initramfs remake** (`KAOS_DRACUT` in
  `holt/src/load/commands.rs`): on `os.id == kaos`, with the dump's
  generator dracut (or mkinitcpio), the boot stage runs linux's hook script
  `/usr/share/libalpm/scripts/dracut-install` in the chroot. KaOS/core's
  script builds `/boot/initramfs-linux.img` with `dracut -f
  --no-hostonly-cmdline ... --kver K`, then the fallback with
  `--no-hostonly` added, for the `KERNEL_VERSION` its PKGBUILD writes in;
  it runs `mkinitcpio -p linux` when `/usr/bin/dracut` is missing, reads no
  stdin and takes no arguments. Without the script, the stage runs the same
  two dracut commands for the one kernel in `/lib/modules`, and fails if
  there are several. It also fails, and makes nothing, when
  `/boot/initramfs-linux.img`, the fallback image or `/boot/vmlinuz-linux`
  is not already there: then those are not this system's names, and the
  restore gets no new files. The script returns only its last command's
  status, so both images must come out newer than a mark made before the
  run, or the step fails. No other system's remake changed.
- **The restored image's modules are kept**, as `DRACUT_EACH_KERNEL` keeps
  them (t2h-20261118T2037-e7d1). If KaOS's dracut is host-only, the rescue
  system's chroot would build an image with the rescue kernel's modules,
  and a driver built into that kernel but modular on KaOS would be missing.
  Because the hook takes no arguments, the stage reads the restored
  `/boot/initramfs-linux.img` with `lsinitrd` before the remake. It writes
  the image's kernel modules that are still in the tree (`add_drivers+=`),
  and its `resume` module if it had one (`add_dracutmodules+=`), to a
  temporary `/etc/dracut.conf.d/zz-bko-holt-keep.conf`. After the remake,
  whatever the outcome, the drop-in is removed and `dracut.conf.d` gets back
  its mtime. If `dracut.conf.d` did not exist, it is made, then removed,
  and `/etc` gets back its mtime. A drop-in of that name that the system
  already has is left alone, a dangling symlink included, and so is a
  `dracut.conf.d` that is not a directory: no drop-in then. dracut sources
  the drop-in as bash, so a module name outside `[A-Za-z0-9_-]` fails the
  step before anything is written. `95resume.conf` is not carried over,
  nor read: both commands use `--no-hostonly-cmdline`, so `resume=` comes
  from `limine.conf`, as on the source. With an image `lsinitrd` cannot
  read (or mkinitcpio without dracut), no drop-in is written. The drop-in
  (with the mtimes put back), the mark and the temporary file are removed
  on every exit path, a signal's too: an EXIT trap runs the cleanup at most
  once, and HUP, INT and TERM exit with 129, 130 and 143, since dash runs
  no EXIT trap on a fatal signal (unit-tested under dash, bash and busybox
  sh). The cleanup ignores those three from its start, and so does the
  making of `dracut.conf.d` until the cleanup knows to remove it (they are
  trapped again before the hook runs), so a signal there cannot leave an
  empty `dracut.conf.d` or a changed mtime. `DRACUT_REBUILD_RESUME` (EndeavourOS, Garuda) got the same signal
  handling; `UPDATE_INITRAMFS_RESUME` did not, as its text is in a dozen
  golden plans.
- **Limine and the NVRAM entry.** The dump finds Limine by the NVRAM
  entry's `\limine\BOOTX64.EFI` (any `LIMINE` in the loader path; unit
  test in `boot.rs`'s `loader_other_cases`), online or, from the stick, by
  the first `BootOrder` entry on the system's ESP. Its
  ESP inventory walks only `EFI/` and `loader/`, so
  `ESP:/limine/limine.conf` is not in it, and the ESP-file fallback never
  sees it. That fallback matters only when no entry names Limine. Load
  installs nothing for Limine on UEFI: the binary and `limine.conf` come
  back with the ESP. It recreates the source's entries as they were, so the
  label "KaOS with Limine Bootloader" and the loader
  `\limine\BOOTX64.EFI` come back (unit test
  `a_plan_for_kaos_remakes_its_images_and_keeps_limine`).
- **bs1-luks.**
  - `lk_kaos` checks os-release `ID=kaos`.
  - `lk_current_image` returns `/boot/initramfs-linux.img` on KaOS (only
    there), ahead of any image named after the running kernel. Its fixed
    candidates sit under `LK_CUR_ROOT` (empty: the system's), so the unit
    test plants a stray image in a temporary directory.
  - `lk_remake`, for dracut or mkinitcpio on KaOS, runs `lk_kaos_remake`:
    the hook script, or the two dracut commands, with the same check that
    both images were remade. Without the hook it also needs both images
    and `vmlinuz-linux` to exist already. It never runs dracut's `--kver`
    loop. It writes no modules drop-in: it runs on the booted KaOS, whose
    host-only dracut sees KaOS's own kernel.
  - The family stays A: dracut without its systemd module, the passphrase
    typed at every boot. That is accepted for now. Unattended unlock would
    need a new family for non-systemd dracut, which is not built. Its crypt
    module reads `rd.luks.key=` from the kernel command line in
    `/boot/limine/limine.conf`, and bs1-adopt edits no limine.conf. An
    alternative is a crypttab key field that names the drive, if dracut's
    `cryptroot-ask` honours it. Either needs `cryptroot-ask` to run, which
    the stock install never makes it do; the script's `rd.luks.uuid=` does
    ("The stock install does not unlock").
- **bs1-manifest.** On a KaOS baseline (linux's `99-linux.hook` and
  `dracut-install` in it), `boot/limine/limine.conf` and
  `boot/limine/BOOTX64.EFI` are held to the baseline's bytes and mtimes
  (`KAOS_KEPT`; names matched without regard to case). The cycle thus
  compares the kernel command line, `rd.luks.uuid=` included. The mtimes are
  held too: nothing writes these files, and load mounts the ESP with the
  source's `tz=` or `time_offset=` (`fat_time_option`), so vfat's local-time
  stamps read back the same. A KaOS baseline that lacks either file fails
  the comparison (its ESP was probably not mounted at /boot), as a Solus one
  does. `boot/initramfs-*` was already EXPECTED.
- **bs1-adopt** already handled dinit (`dinitctl enable`), elogind sleep and
  XFS on the drive, but took KaOS's PID 1 (`init`, a link to dinit) for
  sysvinit until rehearsal 6 (above).

Settled on the installed x13 system (2026-12-13):

- os-release: `VERSION="2026"`, `PRETTY_NAME="KaOS (2026)"`, `BUILD_ID=rolling`,
  no `VERSION_ID` (the scenario's copy differs in the fields bko-holt
  doesn't match on).
- The hook script is as described above: `dracut -f --no-hostonly-cmdline
  --omit "systemd ..."` for the main image, `--no-hostonly` added for the
  fallback, for the one `KERNEL_VERSION` written in it.
- The dump names dracut as the generator and limine as the loader.

Still open:

- **Unattended unlock.** bs1-luks's family R (dracut without systemd) writes
  `rd.luks.key=` through GRUB only, so KaOS is family A. A Limine path would
  make it unattended; the user decides.
- A dump with no BootCurrent doesn't identify Limine, and load refuses it.
