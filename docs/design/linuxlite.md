# Linux Lite 8.2 on a BackShot1 testbed

2026-12-11. `testvm/realworld/linuxlite-bootstrap.sh` installs Linux Lite 8.2
(Ubuntu 26.04.1 LTS "Resolute Raccoon" underneath) on a BackShot1 testbed
(a100, x13 or g3; written for the A100, adapted for all three on
2026-12-19) from its rescue stick. It lays out the disk the way Linux Lite's own installer does
when a person picks "Erase disk", ticks "Encrypt system" and leaves the rest
at the defaults. The installer is Calamares 3.3.14 (Ubuntu package
4.3.14-0ubuntu25, the same as Kubuntu 26.04.1's) with kpmcore 25.12.3.
libcalamares reports 3.3.14; dpkg shows the package version.
The result is a stock installer-made system for BackShot1. It is attended:
GRUB asks for the passphrase before Linux, so bs1-adopt records family A.
`linuxlite-bootstrap-qemu.sh` rehearses the install, bs1-adopt and three
typed boots in QEMU. The unit tests are in
`testvm/test2/tests/test_linuxlite_bootstrap.py`.

**Status:** written and unit-tested. The first rehearsal (cage,
2026-12-11) stopped at the initramfs check: the swap's line was missing from
cryptroot's crypttab, and the rescue's zram0 didn't come back (both fixed,
see "Where it is not the installer"). The second (cage, 2026-12-11) passed
those and stopped at the users step's hash check, which asked `getent
shadow` of an image with no `/etc/shadow` (fixed: the check reads the
target's files, see "users"). The third (cage, 2026-12-11) installed
(`BKO-LINUXLITE-INSTALL-OK`), booted the installed disk typed (GRUB and the
two initramfs prompts) and passed about 40 checks and bs1-adopt (family A),
but two checks of its own were wrong about the image: see "Open items"
(fixed, not rerun yet). No testbed has been touched. The user asked for
"Run BackShot1 on g3 for Linux Lite 8.2" on 2026-12-19: "Real run" has
g3's steps, not run yet.

## The ISO

- `linux-lite-8.2-64bit.iso`, 2,564,407,296 bytes, sha256
  `c0967038ec23522648285d306021829bf4602327a137ecb1bdc3d4be4026e9b0`, in
  Czerny's `/bkoscratch/rebuild-inputs/linuxlite82/`. The `.sha256` file
  there matches. The script refuses any other ISO.
- The vendor publishes a sha256 sum and **no GPG signature**. Only the sum
  is checked, so the ISO's origin rests on the download.
- `.disk/info`: "Linux Lite 8.2 - Release amd64". `casper/` has
  `filesystem.squashfs`, `vmlinuz` and `initrd.gz`. `EFI/boot` has
  `bootx64.efi`, `grubx64.efi` and `mmx64.efi`.
- Everything below was read from the ISO's files as data: settings, module
  configs, the Python modules and helper scripts. Nothing from the ISO was
  run on the Mac or a farm host. The C++ modules were checked against
  upstream Calamares v3.3.14's sources (`PartitionActions.cpp`,
  `PartitionLayout.cpp`, `LuksBootKeyFileJob.cpp`, `InitramfsJob.cpp`,
  `SetKeyboardLayoutJob.cpp`, `SetPasswordJob.cpp`, `CreateUserJob.cpp`,
  `Config.cpp`) and against the ISO's libcalamares and partition-module
  disassembly where the build could differ.

## Verified facts about the image

- os-release: `PRETTY_NAME="Linux Lite 8.2"`, `ID=ubuntu`,
  `VERSION_ID="26.04"`, `VERSION="26.04.1 LTS (Resolute Raccoon)"`.
- The kernel is `7.3.0-linuxlite`. It is **unsigned**, so Secure Boot must
  be off; the A100 keeps it off (since 2026-12-01), and so does g3
  (`SecureBoot` 0, read on its stick 2026-12-15, docs/design/obarun.md).
  The script refuses a machine with it on, before anything is erased.
  `/boot/vmlinuz` and `/boot/initrd.img` are dangling links.
  `/usr/lib/modules` keeps many stale 6.x directories, but `/boot` has the
  one kernel.
- `grub-efi-amd64-signed` and `shim-signed` are installed. Ubuntu's signed
  GRUB has `/EFI/ubuntu` as its prefix.
- `openssh-server` is installed and `ssh.socket` is enabled, but the image
  ships no host keys. `sshd-keygen.service` has `ConditionFirstBoot=yes`,
  and the image's `/etc/machine-id` (mode 444, from 2020) is copied into
  every install, so no boot is ever a first boot. Every Linux Lite install
  shares that machine-id.
- `avahi-daemon` is installed but not enabled.
- There is no `/etc/shadow` and no `/etc/gshadow` (only a 2020
  `shadow.org`); every `/etc/passwd` line says `x`, and `/etc/passwd` and
  `/etc/group` are mode 664. LightDM's greeter user is
  `lightdm:x:110:122` (`/var/lib/lightdm`, `/bin/false`).
- So **every boot of an install has one failed unit**,
  `user@110.service` (the greeter's user manager, which logind starts for
  LightDM's greeter session). common-account's `pam_unix` account step finds
  no shadow entry for lightdm: there is no `/etc/shadow`, and nss-systemd
  synthesizes one (`!*`) for root and nobody only, which is why root's
  `user@0.service` and the boot's `su nobody` pass. Its helper `unix_chkpwd`
  logs "could not obtain user info (lightdm)", systemd logs
  "user@110.service: Failed to set up PAM session: Operation not permitted"
  (status 224/PAM), and the boot ends `degraded`. The greeter itself starts
  and works (its session is `lightdm-greeter`, `pam_permit` for account).
  Nothing the installer does makes an `/etc/shadow`: unpackfs copies the
  ISO's squashfs (`unpackfs.conf`: `/cdrom/casper/filesystem.squashfs`),
  useradd and usermod keep the hash in `/etc/passwd`, and `users.conf` has
  `setRootPassword: false`. Seen on the rehearsal's third run (its journal,
  read from the disk read-only); the squashfs and those configs read from
  the ISO as data. The rehearsal accepts exactly this unit, and only while
  that cause holds (`KNOWN_FAILED`).
- The image's `/etc/init.d/LiteDistroBuilder-firstboot` (SysV, run once on
  the installed system's first boot, then `update-rc.d ... remove`) runs
  `sed -i ... /etc/shadow` (fails: "can't read /etc/shadow") and rewrites
  the mirror in `/etc/apt` (fails on `ubuntu.sources`, which
  choose-apt-mirror.sh made immutable: "cannot rename ... Operation not
  permitted"). Both failures are the stock install's; the script leaves
  them be. `login.defs` has `ENCRYPT_METHOD YESCRYPT` and
  no `YESCRYPT_COST_FACTOR`; `nsswitch.conf` says `files systemd` for
  passwd, group and shadow. shadow 4.17.4 (`passwd 1:4.17.4-2ubuntu3`).
- NetworkManager manages every device. Netplan has renderer networkd and no
  ethernets.
- The live GRUB command line has `systemd.mask=swap.target`: the live
  session has no swap of its own.
- No install step downloads anything: there is no packages, networkcfg or
  hwclock module, and nothing in shellprocess needs the network.

## How the script replays the installer

`settings.conf`'s exec sequence is: partition, mount, unpackfs, machineid,
fstab, locale, localecfg, keyboard, luksbootkeyfile, luksopenswaphookcfg,
initramfscfg, initramfs, users, displaymanager, grubcfg, bootloader,
shellprocess, umount. The script runs the same steps in the same order. The
tools are the ISO's own: a tmpfs overlay of `casper/filesystem.squashfs`,
chrooted into, as the live session runs them. The Python modules are in
`/usr/lib/x86_64-linux-gnu/calamares/modules/<name>/main.py` on the ISO.

**partition** (`partition.conf`: `efiSystemPartitionSize: 512M`, one layout
entry `rootfs`, ext4, `/`, 100%; `initialSwapChoice: small`; no
`luksGeneration`, so LUKS1). `doAutopartition` in `PartitionActions.cpp`:

- `firstFree` is 2 MiB in sectors. The ESP runs from there for 512 MiB:
  FAT32 (kpmcore: `mkfs.fat -F32 -I`), no name, no label, GPT type
  C12A7328 (the ESP flag).
- The last usable sector is the disk's last less 67 (its GPT margin).
- The swap's size is `swapSuggestion` for "small": twice the RAM up to
  4 GiB, else 8 GiB up to 8 GiB, else the RAM; at most 8 GiB; then times
  1.1 (`getTotalMemoryB`'s overestimation factor, a double, read at
  libcalamares 0xdc238), rounded by `qRound64`; at most a tenth of the free
  space (integer division). The RAM is MemTotal.
- A swap is made only if the free space is more than 12 GiB
  (`requiredStorageGiB`) + 600 MiB + the swap.
- The root runs to `lastSectorForRoot` = the last usable sector less
  (swap / sector size + 1). GPT name `rootfs`, type 0FC63DAF. LUKS1 (kpmcore
  `luks.cpp`: `cryptsetup -s 512 --batch-mode --force-password --type luks1
  luksFormat`, cryptsetup's other defaults), opened as `luks-<LUKS UUID>`,
  ext4 (`mkfs.ext4 -qF`) labelled `rootfs` (`e2label`).
- The swap runs from there to the last usable sector. Type 0FC63DAF, no GPT
  name. LUKS1 as the root, `mkswap`, labelled `swap` (`swaplabel`).
- kpmcore's type map has no LUKS type, so both LUKS partitions are 0FC63DAF.
- The passphrase goes to cryptsetup on its stdin, as Calamares gives it.

**mount** (`mount.conf` has no `mountOptions`, so every mount is
`defaults`). The swap is turned on first (`swapon` of the mapper, on the
live host), then the root at `/tmp/calamares-root-*`, then `/boot/efi`,
then `extraMounts`: proc, a fresh sysfs at `/sys` (no efivarfs), a bind of
`/dev`, a tmpfs at `/run`, a bind of `/run/udev`.

**unpackfs:** `rsync -aHAXSr --filter=-x trusted.overlay.* --exclude /proc/
--exclude /sys/ --exclude /dev/ --exclude /run/ --exclude /run/udev/`, exit
0 or 23 accepted; the root's mode 777 becomes 755. The image's
`/boot/efi/startup.nsh` lands on the ESP.

**machineid:** no config, every option false: nothing happens. The image's
machine-id stays.

**fstab** (no config: crypttab option `luks`; `/crypto_keyfile.bin` doesn't
exist yet, so the key field is `none`). The same header and column formats
as Kubuntu's (`print_fstab_line`, `print_crypttab_line`):

```
UUID=<vfat>                               /boot/efi      vfat    defaults   0 2
/dev/mapper/luks-<R>                      /              ext4    defaults   0 1
/dev/mapper/luks-<S>                      swap           swap    defaults   0 0
tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0
```

The tmpfs line is there because the root's disk is an SSD (the fstab
module's NVMe name is right). crypttab has `luks-<R> UUID=<R> none luks`,
then the same for the swap.

**locale, localecfg:** Linux Lite ships no `locale.conf` module config, so
the module's built-in behaviour applies. A person picks Europe/Paris, keeps
the English UI and leaves the locale page as it is. LANG is en_US.UTF-8.
Every `LC_*` is fr_FR.UTF-8: Calamares takes the "numbers and dates" locale
from the zone's country (`LocaleConfiguration::fromLanguageAndLocation`).
The image's SUPPORTED has no en_FR and several `*_FR`, so the country table's
FR to fr gives fr_FR.UTF-8 (as `lubuntu-bootstrap.sh` does for the same
Calamares on Ubuntu 26.04). `locale.conf` has LANG, then the nine `LC_*` in
key order (localeConf is a QMap), written through the image's
`/etc/default/locale` link. In `locale.gen`, en_US.UTF-8 is already active,
so the "Locales enabled by Calamares" block holds only
`fr_FR.UTF-8 UTF-8`; locale-gen builds both. The script stops if the
image's SUPPORTED loses fr_FR.UTF-8 or gains an en_FR. Boot and unlock do
not depend on it: the shellprocess helpers read only LANG. Later,
shellprocess's `calamares-write-language-chain.sh` appends
`LANGUAGE=en_US:en` (from LANG: `en_US:en` for English, else
`xx_YY:xx:en`) to `/etc/default/locale`, so through the link the installed
`locale.conf` has eleven lines: LANG, the nine `LC_*`, then LANGUAGE (run
3's disk, byte for byte).

**keyboard** (X11 live session, so `useLocale1` is false and the module
writes the files itself; `SetKeyboardLayoutJob.cpp`):

- `/etc/vconsole.conf` is written first. In the image it is a link to
  `default/keyboard`, and the module writes it with a plain `QFile` (no
  rename), so its `KEYMAP=us` line (`findLegacyKeymap` gives `us` for
  us/pc105) goes through the link into `/etc/default/keyboard`. The
  `/etc/default/keyboard` write below then replaces that file whole, so the
  installed system keeps the link and has no `KEYMAP=` line. The script
  checks the link before and the result after.
- `/etc/X11/xorg.conf.d/00-keyboard.conf`: the "system-keyboard" InputClass
  with XkbLayout `us` and an empty XkbVariant, no XkbModel line.
- `/etc/default/keyboard`: XKBMODEL pc105, XKBLAYOUT us, empty XKBVARIANT,
  BACKSPACE guess. The image's `XKBOPTIONS=""` line goes.

**luksbootkeyfile** (`LuksBootKeyFileJob.cpp`): `/crypto_keyfile.bin`, 2048
bytes from `/dev/urandom` under umask 077 (mode 600). Root first, then swap:
in the target, `cryptsetup luksDump` (LUKS1 needs a free slot), then
`cryptsetup luksAddKey DEV /crypto_keyfile.bin`, the passphrase on stdin.
Each volume ends with two key slots.

**luksopenswaphookcfg:** the image has no `/etc/openswap.conf`, so the
module's default lines are written with `swap_device`, `crypt_swap_name`,
`keyfile_device` and `keyfile_filename` set (Arch's openswap hook; nothing
on Ubuntu reads it).

**initramfscfg:** / is LUKS and /boot isn't separate, so `encrypt_hook`
(copies `/crypto_keyfile.bin` and `/etc/crypttab` into the image) goes to
`/usr/share/initramfs-tools/hooks/encrypt_hook`, mode 755.

**initramfs** (`InitramfsJob.cpp`):
`/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf` (`UMASK=0077`),
then `update-initramfs -k all -c -t`. With `-c`, `linux-version` lists
`/boot/vmlinuz-*`: only `7.3.0-linuxlite`. cryptsetup-initramfs's
`cryptroot` hook puts the root's line in `cryptroot/crypttab` and also the
swap's, as the resume device. Its `get_resume_devno` (no uswsusp config, no
`resume=` on the live command line, no `RESUME` in initramfs-tools' config)
takes the biggest `/dev` entry of `/proc/swaps` (`grep ^/dev/ /proc/swaps |
sort -rnk3 | head -n 1`), which the mount module's swapon filled. The kernel
names each swap there by its path from the mount namespace's root, whoever
reads it; the swapon ran in the live session's root, so the chroot sees
`/dev/dm-N`, which its `/dev` bind resolves. initramfs-tools' own `resume`
hook picks nothing in a chroot (`ischroot`), so the image has no
`zz-resume-auto`; at boot the resume device comes from GRUB's `resume=`.
The key file is in the image, but crypttab says `none`, so nothing uses it
at boot.

**users:** `useradd -m -U -s /bin/bash -c tester tester`, the groups sudo,
adm, cdrom, dip, plugdev, lpadmin, sambashare, users, video (all already in
the image), the password hashed by libxcrypt's default (`crypt_gensalt(NULL,
0, ...)`: yescrypt at cost 5, `$y$j9T$`) and set by `usermod -p HASH tester`
in the target, `%sudo ALL=(ALL) ALL` in `sudoers.d/10-installer`
(440), `/etc/hostname`, the module's `/etc/hosts` (it replaces the image's
30 KB hosts file). Root stays locked (`x` in passwd, no shadow line).
The image has no `/etc/shadow`, so shadow's tools keep passwords in
`/etc/passwd`: useradd writes `!` there and the installer's usermod the
hash, in a file that stays mode 664. **A real Linux Lite 8.2 install has
tester's yescrypt hash world-readable in `/etc/passwd`**; the script keeps
that, as restore fidelity needs. It sets the password with `chpasswd -c
YESCRYPT` (no PAM with `-c`; cost 5, as no `YESCRYPT_COST_FACTOR` is set),
which writes the same field with the password on its stdin rather than a
hash on a command line. It then reads the field from the target's own
`/etc/passwd` (or `/etc/shadow`'s line, when passwd says `x` and there is
one), not through NSS, wants `$y$j9T$`, and names only the field's kind
(`$6$`, `!`, `x`, `empty`) if not; it also stops if chpasswd made an
`/etc/shadow` the image didn't have.

**displaymanager** (LightDM, `basicSetup: false`). In the module's order:

- `sed` sets `user-session=xfce` (already so).
- The greeter: the first `.desktop` in `usr/share/xgreeters` (or
  `usr/share/lightdm/greeters`), sorted. Its `greeter-session=` sed finds
  no line in `lightdm.conf`, so the effective greeter stays
  lightdm-gtk-greeter (`usr/share/lightdm/lightdm.conf.d`). With no greeter
  at all the module fails, so the script stops.
- `set_autologin(None, False)`: `readlines()` keeps each newline, so
  `"[Seat:*]" in text` is false and a `[Seat:*]` line goes first. Every line
  with `autologin-user=` becomes `#autologin-user=`. The image's
  `autologin-user=linux` (twice) goes. `autologin-user-timeout=0` stays.

**grubcfg** (`overwrite: false`, so `update_existing_config`):

- The command line: `quiet cryptdevice=UUID=<R>:luks-<R>
  root=/dev/mapper/luks-<R> splash resume=/dev/mapper/luks-<S>`. splash is
  there because plymouth is in the image. The image's own `quiet splash` are
  dropped as duplicates.
- Every line is stripped. The first line whose key (leading `#`s dropped) is
  `GRUB_CMDLINE_LINUX_DEFAULT` or `GRUB_DISTRIBUTOR` is replaced.
  `#GRUB_DISTRIBUTOR='Linux Lite'` becomes `GRUB_DISTRIBUTOR='Linux Lite'`.
- lite-kernel-manager's `#lkm-original# ...` line and the image's later
  `GRUB_DISTRIBUTOR="Linux Lite"` are kept.
- `GRUB_ENABLE_CRYPTODISK=y` is appended at the end. There is no
  `GRUB_SAVEDEFAULT` (ext4).

**bootloader** (`efiBootLoader: grub`):

- `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=Linux_Lite --force`. The id is branding's
  `bootloaderEntryName` "Linux Lite", made safe for a file name.
- The target's `/sys` has no efivarfs, so grub-install says "EFI variables
  are not supported on this system" and makes **no NVRAM entry**, as in the
  installer.
- debconf `grub-efi/install_devices` is set to the ESP's first
  `/dev/disk/by-id` name.
- `installEFIFallback` copies `EFI/Linux_Lite/grubx64.efi` over
  `EFI/BOOT/bootx64.efi` (in whatever case the directories have).
- `grub-mkconfig -o /boot/grub/grub.cfg`.

**shellprocess** (Linux Lite's list, in the target; the commands marked `-`
in the config may fail):

1. `-` the time zone into `/root/.calamares-tz`
2. `-` `/usr/libexec/linuxlite/broadcom-ac-blacklist`
3. `-` `/usr/libexec/linuxlite/calamares-write-language-chain.sh` (adds
   `LANGUAGE=en_US:en`)
4. `systemctl enable lightdm`
5. `systemctl set-default graphical.target`
6. `systemctl enable NetworkManager`
7. `-` `apt purge -y ubiquity`
8. to 11. `-` remove `gdm3/custom.conf`, `mdm/mdm.conf` and the two
   lightdm autologin drop-ins
12. `-` copy `EFI/Linux_Lite/grub.cfg` to `EFI/ubuntu/grub.cfg`: the signed
    GRUB's prefix, so the fallback copy finds its config
13. `-` `/usr/libexec/linuxlite/choose-apt-mirror.sh`: en_US gives
    `us.archive.ubuntu.com`; it rewrites `ubuntu.sources`, then runs
    `chattr +i` on it, and logs to `/var/log/linuxlite-mirror.log`
14. `-` `calamares-purge-unused-langpacks.sh`
15. `-` remove `calamares.desktop`
16. `-` `apt purge -y calamares calamares-settings-linuxlite`
17. `-` `swapoff /dev/mapper/luks-*`

**umount:** `umount -lv` of everything. There is no log copy and no
luksClose.

## The layout

| | start | size | contents |
|---|---|---|---|
| p1 | 2 MiB | 512 MiB | FAT32, `/boot/efi` |
| p2 | 514 MiB | the rest less the swap | LUKS1 `luks-<UUID>`, ext4 `rootfs`, `/` (with `/boot`) |
| p3 | after p2 | the swap | LUKS1 `luks-<UUID>`, swap `swap` |

- The rehearsal (40 GiB NVMe, 512-byte sectors, about 8 GiB RAM): p1 at
  sector 4096, 1,048,576 sectors; p2 at 1,052,672, 74,550,007 sectors
  (35.5 GiB); p3 at 75,602,679, 8,283,335 sectors (3.95 GiB, a tenth of the
  free space). p3 ends 67 sectors before the disk's end.
- The A100 (its NVMe, 8 GiB RAM): the swap is 8 GiB x 1.1 = 9,448,928,051
  bytes, 18,454,938 sectors. The test is `test_a100_disk`.
- g3 (its SATA SSD, 477 GB, about 1,000,215,216 sectors; 16 GB RAM): the
  RAM is over 8 GiB, so the swap is the RAM capped at 8 GiB, times 1.1: the
  same 18,454,938 sectors; p1 to p3 are `/dev/sdX1` to `sdX3`, and the
  fstab module's disk is `sdX` (an SSD: `/tmp` on a tmpfs, as on the
  A100's NVMe). The tests are in `Testbeds`.
- A disk with less than 12 GiB + 600 MiB + the swap free gets no swap: p2
  runs to the end. The script handles that (no swap mapper, no
  openswap.conf, no `resume=`), but it will not happen on either disk.

## Unlocking: attended, three prompts a boot

- **GRUB.** The firmware boots `EFI/BOOT/BOOTX64.EFI` (the signed GRUB; no
  NVRAM entry exists). GRUB reads `EFI/ubuntu/grub.cfg`, whose `cryptomount
  -u` opens the root to find `/boot/grub`. It prints "Enter passphrase for
  hd0,gpt2 (...)" on the firmware console, and "Slot 0 opened" after. On
  a testbed a person types it. GRUB's PBKDF2 over LUKS1 is slow: expect tens
  of seconds.
- **The initramfs.** cryptroot asks for `luks-<R>`, then for `luks-<S>` (the
  resume device), behind Plymouth. Each has three tries.
- systemd-cryptsetup in the booted system finds both already open.

BackShot1's adopt (`bs1-luks`), read for this system:

- Both volumes are early (the root, and the active swap), so each would be
  family D.
- But `lk_grub_luks` finds `/boot/grub/grub.cfg` on the open `luks-<R>`
  (bs1-common's `grub_luks_boot`; Ubuntu's GRUB sets `LoaderInfo` to GRUB or
  leaves it unset). So it puts "GRUB asks for the passphrase of luks-<R>
  before Linux: /boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in
  /etc/default/grub)" first in `unhandled`.
- That makes family A. The record has `generator=initramfs-tools`, no
  volumes and no own volumes, and crypttab and the initramfs are left as
  they are. The key file isn't "own" here: on initramfs-tools bs1-luks
  doesn't count it, and crypttab says `none`.
- `bs1-verify --unlock` says `attended:` with that reason,
  `  luks-<R> typed`, `  luks-<S> typed`, `UNLOCK=attended`.
- **No hands-free unlock exists for this layout:** nothing adopt writes
  reaches GRUB. backshot1's `cycle` refuses an attended baseline ("restore
  it by hand"). So the round runs step by step with a person at the testbed,
  as Manjaro's GRUB-cryptodisk run did (bs1-all.md row 9;
  `backshot1/README.md`, "GRUB with /boot inside LUKS" and "Attended runs go
  first, in one block").
- Unlike Manjaro, the restored boot asks three times, not twice: mkinitcpio's
  `encrypt` used the key file, while cryptroot here does not.
- bs1-luks and the rest of BackShot1 are unchanged by this work.

In the rehearsal, `testvm/console-boot.py` wraps QEMU, with the serial
console on its stdio. It answers GRUB's "Enter passphrase" there: OVMF
mirrors its console to the serial port, and GRUB reads keys from it. Once
the console log says a key slot opened, `omarchy/type-luks-passphrase.py`
types the passphrase blind on the keyboard through the QEMU monitor, at
15, 30, 45, 60, 80, 100, 125, 150, 180 and 220 s. Plymouth's prompts never
reach the serial port. Extra keys land in LightDM's greeter.

## BackShot1's additions

- Root's `authorized_keys` from KEYS_DIR, and
  `sshd_config.d/10-backshot1.conf` with `PermitRootLogin prohibit-password`.
- The fixed host key `ssh_host_ed25519_key{,.pub}`, plus `ssh-keygen -A` for
  the other types. The image has none, and its key-making unit never runs
  (see the machine-id above).
- `ssh.socket` is already enabled in the image. `ssh.service` is enabled
  only if the socket isn't.
- `avahi-daemon` is enabled, for `HOSTNAME.local`.
- The user tester's random password is in `/root/tester-password` (600),
  printed nowhere.
- The passphrase is read only by cryptsetup, from `KEYS_DIR/disk-passphrase`
  on its stdin. It is never printed, logged or put on a command line. The
  script checks that it is in no file of the new `/etc`, `/root` and
  `/boot`.
- The script prints facts at the end: the layout, the luksDumps, the mounts,
  openswap.conf, GRUB, the ESP's files, the units, `lsattr` of
  `ubuntu.sources` and the host key's fingerprint. Then it prints
  `BKO-LINUXLITE-INSTALL-OK`.

## Where it is not the installer (deviations)

- `grub-mkconfig` runs with os-prober off, through a build-time grub.d
  drop-in (`zz-bko-build-no-os-prober.cfg`, removed after). So the stick and
  the backup drive aren't listed in the new `grub.cfg`. The installer's live
  session has no such disks attached.
- A `policy-rc.d` keeps maintainer scripts (the purges) from starting
  services while it builds; it is removed after. apt runs with
  `DEBIAN_FRONTEND=noninteractive`.
- The rescue's own swap (zram0) is off while the script installs, and comes
  back after with its priority. The live session has no swap
  (`systemd.mask=swap.target`), and cryptroot's `get_resume_devno` takes
  the biggest `/dev` entry of `/proc/swaps` for the resume device; unlike
  initramfs-tools' `resume` hook it doesn't skip zram. In the rehearsal the
  zram (half the RAM, 3.83 GiB) is only a little smaller than the LUKS swap
  (3.95 GiB); a bigger zram would take the swap's line out of the initramfs.
  zram0 goes off and on through systemd (`systemctl stop`/`start
  dev-zram0.swap`): zram-generator 1.2.1 makes
  `systemd-zram-setup@zram0.service` `BindsTo=dev-zram0.swap`, so a bare
  `swapoff` makes systemd stop that service, whose `ExecStop` resets the
  device, and a bare `swapon` later fails with "read swap header failed"
  (the first rehearsal). `systemctl start` sets zram0 up anew (empty, as a
  swap may be) with the unit's `Priority=` (100). A swap with no active unit
  goes off by `swapoff` and on by `swapon -p` with its old priority. The
  script warns, without failing, if a swap isn't back with its priority.
- The claimed swap's `swapon` runs on the rescue itself, not chrooted into
  the live root. The installer's runs in the live session's root namespace,
  so the target's chroot sees `/dev/dm-N` in `/proc/swaps`. One chrooted
  into the live root showed `/run/bko-linuxlite/live/dev/dm-N` there, which
  cryptroot's `^/dev/` skips: the first rehearsal's initramfs had no line
  for the swap. The swapon(2) call is the same (no options, no priority);
  only the rescue's util-linux makes it instead of the image's.
- The script closes both LUKS mappings at the end; the installer leaves
  them open (its umount module does no luksClose). The rescue system
  carries on afterwards. The EXIT trap stays armed until after
  `BKO-LINUXLITE-INSTALL-OK`, so a failed close still turns the rescue's
  swap on again and retries the closes.
- The script checks things the installer doesn't. It stops if one fails:
  - before `update-initramfs`, the target's chroot sees the swap's
    `/dev/dm-N` as `/proc/swaps`' biggest `/dev` entry (the hook's own
    line);
  - the initramfs's `cryptroot/crypttab` names both volumes;
  - `EFI/ubuntu/grub.cfg` equals `EFI/Linux_Lite/grub.cfg`;
  - no installer package is left;
  - the swap is off after shellprocess.
- The disk is chosen by serial, with the same refusals as
  `kubuntu-bootstrap.sh`:
  - not a USB disk;
  - not the disk holding the ISO or KEYS_DIR;
  - not the stick's disk;
  - nothing on it mounted.
- The disk is wiped first: `wipefs`, then zeros over the first 4 MiB and
  the last 1 MiB, then zeros over each new partition's start. This keeps
  old signatures from leaking into the new file systems.

## Rehearsal (QEMU, on a KVM host)

To be run only after the user says so. Do not run it before.

```
testvm/realworld/linuxlite-bootstrap-qemu.sh TEST_IMG \
    /bkoscratch/rebuild-inputs/linuxlite82/linux-lite-8.2-64bit.iso WORK_DIR [PORT]
```

The setup:

- `TEST_IMG` comes from `stick/make-img.sh --test`.
- The guest has 8 GiB of RAM, a 40 GiB NVMe disk with serial BKOLLTEST, and
  OVMF's Secure Boot build with an empty store, so Secure Boot is off.
- The drive is a fake mybig512: GPT, one 12 GiB XFS partition labelled
  `mybig512`, staged over SSH as the real one is. The script and the ISO go
  in `backshot1/linuxlite/`, the keys in `backshot1/keys/`, with a fresh
  24-character passphrase (lower-case letters and digits).
- `PORT` defaults to 2986, which no other bootstrap rehearsal uses. `vm()`
  stops if the port is taken.
- On the installed disk's boots the NVMe has `bootindex=1`, so OVMF boots
  its own NVMe entry (the fallback path) before trying the network.

The four boots:

1. **rescue.** The install. Then the teardown checks:
   - nothing of the disk or `/run/bko-linuxlite` is mounted, in any
     namespace;
   - no LUKS mapping and no swap of the target are left;
   - no loop device is left;
   - the stick's swap is back as it was;
   - there is no `Linux_Lite` NVRAM entry;
   - the drive unmounts.
2. **linuxlite.** The disk and the drive, typed at GRUB and twice in the
   initramfs. The checks are in the script's header:
   - the layout and sector numbers;
   - two LUKS1 key slots per volume, and the key file opens the root;
   - the swap in use;
   - fstab, crypttab and openswap.conf;
   - the initramfs's crypttab;
   - GRUB's settings, the ESP, the keyboard files (`vconsole.conf` still
     the link, no `KEYMAP=`), the locale (`locale.conf` whole: LANG en_US,
     the nine `LC_*` fr_FR, then `LANGUAGE=en_US:en`; both built) and
     LightDM;
   - the targets and units;
   - no installer package, `ubuntu.sources` immutable;
   - tester's yescrypt hash (`$y$j9T$`, from passwd, or shadow when
     passwd says `x` and shadow has the line), root locked;
   - no passphrase leak.

   Then BackShot1 is staged as `backshot1 stage` does, and bs1-adopt runs
   twice. The first run must record family A, initramfs-tools, no volumes,
   GRUB's reason, with crypttab unchanged. The second run must change
   nothing.
3. **linuxlite-drive.** The disk and the drive, typed again: the drive opens
   nothing. `bs1-verify --unlock` must say `UNLOCK=attended`, GRUB's reason,
   and both volumes `typed`.
4. **linuxlite-nodrive.** The disk alone, typed. The same `--unlock` result
   (run from a copy in `/run`), and the passphrase in no file of `/etc`,
   `/root`, `/var/log` or `/boot`.

Each installed boot (2 to 4) also checks:

- it finished with no failed unit but the image's own
  `user@<lightdm's UID>.service`, and that only while its cause holds
  (see "Verified facts about the image");
- `/` is on `luks-<UUID>`;
- GRUB asked on the console;
- the passphrase is not in the console log;
- the firmware booted its NVMe entry.

A failed check prints what it found (`found:` lines; never the
passphrase, a key or a password hash), and each installed boot leaves its
warnings (`NAME-journal-warnings.txt`) and its failed units' status
(`NAME-failed-status.txt`) in the work dir.

How to run it (after approval). Pick the host with `testvm/pick-host
--reserve 8 12 --guest ...`. The ISO is on Czerny only. Czerny is small
(cmp-run.sh ceiling about 9.0 10.1), so a run there would need a smaller
`--reserve`, or the ISO copied to the chosen host's
`/bkoscratch/rebuild-inputs/linuxlite82/` with its `.sha256` checked. Copy
the working tree to the host, since these files are not committed:

```
rsync -a --delete testvm stick HOST:backotter-work/linuxlite-wt/
```

Then, on the host, as `m`:

```
cd /mnt/bko-ram && WEAR_TAG=linuxlite:rehearse DISK_DIR=/bkoscratch/linuxlite-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/linuxlite-wt/testvm/realworld/linuxlite-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/linuxlite82/linux-lite-8.2-64bit.iso /mnt/bko-ram/linuxlite-wt
```

- The bulk goes in `/bkoscratch/linuxlite-wt`: the 40G NVMe qcow2, about
  8 GiB written. Delete it on a pass.
- The RAM work dir holds the stick's copy, the drive and the logs.
- The script cannot tell whether it runs under a reservation, so the caller
  must start it that way.
- Every ssh to the guest goes under `timeout`.

## HoltTest guest

Not built or run yet. The guest `linuxlite82` is for the fsmeta/judge
comparison that the CRYPT_SWAPS_VIEW restore change still owes ("The first
restore's swap"): the same backup restored by bko-holt without the change
(OLD, 66adafc2, the commit before e34247ed) and with it (NEW, this branch's
head), each through ht1.sh. Linux Lite is the only layout that triggers the
change: its swap is in a LUKS1 container of its own, listed in crypttab,
under initramfs-tools with no RESUME set, so the installed initrd's
cryptroot/crypttab lists the swap only because the swap was on when the
installer made it.

`testvm/make-linuxlite.sh` builds it, as make-tuxedo.sh builds tuxedo:
`linuxlite-bootstrap.sh` on the rescue stick, in QEMU, through
`linuxlite-bootstrap-qemu.sh`'s `LINUXLITE_GUEST` mode. That mode is the
rehearsal with four changes:

- the host name is `linuxlite82`;
- the firmware is `OVMF_CODE_4M.fd` on plain q35 (vm-run
  `--no-secure-boot`'s);
- the first installed boot has the disk alone, with no drive;
- in bs1-adopt's place, the setup script runs, and the run stops there with
  `INSTALLED`.

The disk is the rehearsal's: 40 GiB, NVMe, serial `BKOLLTEST`. So the
layout, the partition names (`nvme0n1p1`-`p3`) and every check of the first
boot stay as they are. ht1.sh boots it as NVMe (`--disk-bus nvme`, its
SBUS, as for easyos and deepin25); the rescuer's targets stay virtio.

The setup changes one thing. `GRUB_CMDLINE_LINUX_DEFAULT` keeps the
installer's words in their single quotes and gets `console=tty0
console=ttyS0,115200n8 plymouth.enable=0` after them; then `update-grub`.
Every later boot then asks all three times on the serial console:

1. GRUB's "Enter passphrase for hd0,gpt2";
2. cryptroot's "Please unlock disk luks-<root>:";
3. the same for `luks-<swap>`.

console-boot.py types `console-passphrase` at each one. **So HoltTest does
not test the Plymouth-only prompts:** g3's BackShot1 runs typed those. The
initramfs, crypttab, fstab, the ESP, the users (root locked, tester's random
password) and the graphical target stay the installer's. ht1.sh needs no
root password, and logs in as root by `id_ed25519` only. The image's own
failed `user@110.service` is on the source's boots and the restored disk's
alike, and ht1.sh's boot state allows a restored line only if the source
has it too.

`vm-run-options` is `--uefi --no-secure-boot --disk-bus nvme --disk-serials
BKOLLTEST --memory 4096`. There is no `--guest-vars` and no
`uefi-vars.fd`: the installer made no NVRAM entry, so each boot gets a
fresh store and the firmware finds `EFI/BOOT/BOOTX64.EFI`, as peppermint's
guest and g3 do. ht1.sh would boot on a `uefi-vars.fd` if one were in the
dir, so the builder refuses a dir that has one.

The guest dir, `/bkoscratch/linuxlite-wt/vms/linuxlite82/`, holds:

- `linuxlite82.qcow2`, with the qcow2 snapshot `fresh-install`;
- `console-passphrase`;
- `vm-run-options`;
- `id_ed25519` and `id_ed25519.pub`;
- the logs (`install.log`, `bootstrap.log`, `install-serial.log`,
  `first-boot-serial.log`, `guest-setup.log`, `check-boot.txt`,
  `check-boot-serial.log`).

The check boot (vm-run-options, `--snapshot`, through console-boot.py)
checks these:

- GRUB's prompt and both cryptroot prompts, by name, are on the serial
  console;
- the command line is the installer's words, then the serial console;
- `/` and the swap are each on their LUKS1 container, and the swap is in
  use;
- crypttab has its two lines;
- **the initrd's cryptroot/crypttab lists both volumes;**
- the ESP's fallback is GRUB;
- root logs in by key only.

It prints U (GiB used in `/`, which holds `/boot`) and the HoltTest D that
the rule below gives.

**Reservations.** The build runs under `--reserve 8 12`, as the rehearsal
does: the RAM disk (`TMPDIR`) holds the stick's copy and the fake
mybig512 with the 2.4 GiB ISO, and memory is the install VM's 8 GiB plus
QEMU's overhead. The disk is in the guest dir on `/bkoscratch`: about
8 GiB written, as in the rehearsal.

For HoltTest, ram-size.sh has no row and its default is too small, so D
comes from tuxedo.md's rule: D = ceil(1.10 x 1.3 x U + 0.25). Suggested:
`--reserve 14 4`, which covers U up to 9.6 GiB. Raise D if the builder's
line says more. M is 4, as for any 4 GiB guest. The run's peak
(`report.txt`) replaces the estimate.

**The build.** From a controller, in this worktree. Pick the host first.
Its `cmp-run.sh --ceiling` must hold both the build's 8 12 and HoltTest's
14 4. The ISO is on Czerny only, and Czerny is too small for either, so
the ISO is copied over:

```
cd ~/git/backotter-os-linuxlite
H=$(testvm/pick-host --reserve 8 12 --needs rescuer-uefi --needs debs) && echo "$H"
ssh "$H" '~/backotter-work/cmp-run.sh --ceiling'    # D 14 and M 12 must fit
Z=$(. testvm/hosts.sh; hosts_get czerny ssh)
IMG=<the rescue test image, in the host's ~/backotter-work/images/linux/test/>
ssh "$H" "df -h /bkoscratch /mnt/bko-ram; ls -l ~/backotter-work/images/linux/test/$IMG"
rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/linuxlite-wt/
ssh "$H" 'mkdir -p /bkoscratch/linuxlite-wt/inputs /bkoscratch/linuxlite-wt/vms'
scp -3 "$Z":/bkoscratch/rebuild-inputs/linuxlite82/linux-lite-8.2-64bit.iso "$H":/bkoscratch/linuxlite-wt/inputs/
ssh "$H" 'cd /bkoscratch/linuxlite-wt/inputs && echo "c0967038ec23522648285d306021829bf4602327a137ecb1bdc3d4be4026e9b0  linux-lite-8.2-64bit.iso" | sha256sum -c'
ssh "$H" "mkdir -p /mnt/bko-ram/linuxlite-guest && cd ~/backotter-work &&
  WEAR_TAG=linuxlite:guest setsid -f ./cmp-run.sh --reserve 8 12 env TMPDIR=/mnt/bko-ram/linuxlite-guest \
    ~/backotter-work/linuxlite-wt/testvm/make-linuxlite.sh linuxlite82 \
    /bkoscratch/linuxlite-wt/inputs/linux-lite-8.2-64bit.iso \
    ~/backotter-work/images/linux/test/$IMG \
    /bkoscratch/linuxlite-wt/vms/linuxlite82 \
    >/bkoscratch/linuxlite-wt/make-linuxlite.log 2>&1 </dev/null"
ssh "$H" 'tail -n 3 /bkoscratch/linuxlite-wt/make-linuxlite.log'    # once it has finished
ssh "$H" 'rmdir /mnt/bko-ram/linuxlite-guest'
```

- `TMPDIR` goes inside the reservation, because cmp-run.sh's `sudo -E`
  drops it.
- The build ends with `Done: /bkoscratch/linuxlite-wt/vms/linuxlite82/linuxlite82.qcow2`,
  or with `make-linuxlite:` and a log to read. On a failure, read
  `install.log` and `failed-*/` in the guest dir with grep and tail, never
  whole.
- The builder refuses an existing `linuxlite82.qcow2`. Move the dir away
  before a rebuild.
- The guest is not published and not registered. `/bkoscratch/*-wt` is
  under janitor-rules.tsv (21 days).

**The two bko-holts**, OLD and NEW, are built on the host by
`build-holt.sh linux`, as tuxedo.md does it. The OLD tree is taken from git
here:

```
git archive 66adafc2 holt | ssh "$H" 'mkdir -p /bkoscratch/linuxlite-wt/old && tar -x -C /bkoscratch/linuxlite-wt/old'
for v in old new; do
  case $v in old) src=/bkoscratch/linuxlite-wt/old/holt ;; new) src='$HOME/backotter-work/linuxlite-wt/holt' ;; esac
  ssh "$H" "mkdir -p /mnt/bko-ram/linuxlite-holt && cd ~/backotter-work &&
    WEAR_TAG=ht1:ll1-$v:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/linuxlite-holt \
      HOLT_SRC=$src HOLT_OUT=/bkoscratch/linuxlite-wt/holt-bin-$v \
      HOLT_LOGS=/bkoscratch/linuxlite-wt/holt-logs-$v ~/backotter-work/linuxlite-wt/testvm/holttest1d/build-holt.sh linux;
    rm -rf /mnt/bko-ram/linuxlite-holt"
done
ssh "$H" 'ls -l /bkoscratch/linuxlite-wt/holt-bin-*/bko-holt'
```

**The runs.** This is tuxedo.md's "The run" form. First link the guest,
then run ht1.sh once per bko-holt, one after the other, with all four
phases. `HT_PORT` is a free by-hand port from 2690 to 2699:

```
ssh "$H" 'test -e ~/backotter-work/vms/linuxlite82 || ln -sn /bkoscratch/linuxlite-wt/vms/linuxlite82 ~/backotter-work/vms/linuxlite82'
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:ll1-old:linuxlite82 HT_PORT=2696 HT_HOLT=/bkoscratch/linuxlite-wt/holt-bin-old/bko-holt \
    setsid -f ./cmp-run.sh --reserve 14 4 sudo -E ~/backotter-work/linuxlite-wt/testvm/holttest1d/ht1.sh linuxlite82 ll1-old \
    >/bkoscratch/linuxlite-wt/ht1-ll1-old.log 2>&1 </dev/null'
ssh "$H" 'tail -n 1 /bkoscratch/holttest1d/ll1-old/linuxlite82/report.txt'    # once it has finished; then the same with new
```

Each run's records are in `/bkoscratch/holttest1d/RUN/linuxlite82/`:
`report.txt`, `logs/fsmeta-compare.txt`, `logs/fsjudge.txt` and
`logs/judge.txt`. The user approves NEW's three, and the diff of OLD's and
NEW's.

What to expect, not yet seen:

- In NEW, the restored initrd lists the swap again.
- `logs/restored-serial.log` should show the difference. NEW should have
  both cryptroot prompts. OLD should have only the root's, and the swap
  opened later by systemd-cryptsetup.
- On this guest, systemd's prompt ("Please enter passphrase for disk ...")
  is on the serial console too, and console-boot.py's prompt pattern takes
  it. So OLD's restored boot may well get its swap, unlike g3's 90 s wait.
  The comparison rests on the restore's output, not on OLD failing to boot.

Remove the `vms/linuxlite82` link when done.

## The fsmeta/judge comparison of CRYPT_SWAPS_VIEW (2026-12-20)

Asked for by the user, 2026-12-20. HoltTest1 on Chopin, guest `linuxlite82`
(built by make-linuxlite.sh, "HoltTest guest" above; its build check passed:
`/` and the swap on LUKS1 containers of their own, the swap in use, the
initrd's cryptroot/crypttab with both). OLD is bko-holt from 66adafc2 (the
commit before e34247ed; sha256 a2bd9bc9...), NEW from d31d60db (7c61a8b7...,
the same bytes as g3's second restore used). `--reserve 14 4`; peaks 12.7 and
12.8 GiB.

| | OLD `ll1-old` | NEW `ll1-new` |
|---|---|---|
| fsmeta | 0 differences (376 from the boot stage) | 0 differences (375 from the boot stage) |
| health | FAIL: the swap's LUKS not open, no swap | ok |
| judge | 42 of 693 fields | 2 of 693 fields |
| cryptsetup prompts on the restored boot's serial | 1 (root only) | 2 (root and swap), as the source's |
| RESULT | FAIL (2) | FAIL (1) |

- OLD's 40 extra judge fields are all the swap: its container not open
  (`dm_devices.1`, the partition's holder), so no swap and fstab's swap line
  resolving to nothing. That is g3's first restore again. NEW has none.
- The one boot-stage excuse NEW no longer needs is `tmp`'s times (NEW puts
  them back after unpacking the images there); `var/tmp` stays, as before.
- **Both** runs have the same 2 fields: `keyslots_active` 2 -> 1 on both
  containers. It is not from this change (OLD has it too); see "The key
  file's key slot" below. It is what fails NEW's judge.

Records: `chopin:/bkoscratch/holttest1d/ll1-{old,new}/linuxlite82/`
(`report.txt`, `logs/fsmeta-compare.txt`, `logs/fsjudge.txt`,
`logs/judge.txt`, `dumps/`); ledger rows chopin-20261220T075827Z-83c44a90
(old) and chopin-20261220T080942Z-f7ac7e66 (new). **Approved by the user
2026-12-20.** The key-slot difference is not part of that approval.

### The key file's key slot (found 2026-12-20; fixed in 59a65038 and a7d7cf9e; HoltTest PASS)

Calamares's luksbootkeyfile adds `/crypto_keyfile.bin` to each volume
(slot 1; "luksbootkeyfile" above), and the source has two slots on each.
crypttab's key field is `none` and the initramfs's cryptroot doesn't name the
key file, so nothing on the system uses it at boot. A restore makes each
container with the passphrase only: one slot. The file
`/crypto_keyfile.bin` is restored, but it no longer opens either volume.
g3's restored system shows the same (`cryptsetup luksDump`: slot 0 only on
sda2 and sda3), which BackShot1's verify doesn't check. Boot is unaffected.
Putting the slot back (luksAddKey of the restored key file, as load does
where crypttab names the key file) would change restore output: it needs
the user's say-so and its own comparison.

**Fixed in 59a65038** (the user approved the fix, 2026-12-20; layload.md,
"Keys follow the original system").  The dump now tries each candidate
key file on each LUKS device no crypttab line gives a key
(`cryptsetup open --test-passphrase --verbose --key-file=F DEV`; since
2026-12-22 on a private copy of the header, holt/src/lukscopy.rs), and
records what opened in the device's content: `key_files`, here
`[{"key_file": "/crypto_keyfile.bin", "slot": 1, "iterations": N}]` on
both containers (N slot 1's PBKDF2 count from the header).  load acts on
that record only: the container is made with the temporary key in slot
7 and the new passphrase in slot 0 (or, with `--key-file`, as BackShot1
runs it, that key in slot 0), and the boot stage adds the restored
`/crypto_keyfile.bin` in slot 1 at N iterations, then removes the
temporary key.  So both containers end with slots 0 and 1 as the source
had them, slot 0 at the source's slot-0 cost.  A dump made before this
(no `key_files`) restores exactly as before.

**Review follow-up in a7d7cf9e.**  A test cryptsetup fails other than
with exit 2 ("No key available"), or that runs out of time, is now a dump
warning (nothing recorded, so no slot: look for it in the dump's
warnings).  With a record, only a recorded file gets a slot, and only
when the source had a keyslot beside it; a null slot still puts the
temporary key in 7 and the passphrase in 0; a recorded slot a token
holds is refused; the LUKS2 passphrase's cost never comes from the key
file's slot.  A restored `/crypto_keyfile.bin` that isn't a plain file
now gives a `warning:` in the boot stage and no slot, and the stage goes
on (it failed before).

**Other systems' restore output changes too (pearOS approved 2026-12-20; MocaccinoOS at its merge).**  The
change isn't Linux Lite's alone: any source whose crypttab gives a
container no key while `/crypto_keyfile.bin` (or the encrypt hook's file)
opens it gets the slot back.  pearOS (docs/design/pearos.md: slots now
the source's, 7/0/1, instead of the key file in slot 2) and MocaccinoOS
are the known ones.  pearOS's comparison ran 2026-12-20 (pearos.md: both
PASS, judge 0 differences; NEW puts the key file in slot 1 at the
source's cost); the user approved it 2026-12-20. MocaccinoOS's support is on os/mocaccino, not here, and
its own bko-holt already restores the slot by another path
(mocaccino.md, "Correction (2026-12-20)"); the two changes conflict, so
its comparison belongs to the merge that combines them.

**The comparison (2026-12-20).** HoltTest1 on Chopin, guest `linuxlite82`;
OLD is `ll1-new` above (bko-holt d31d60db, 7c61a8b7...), NEW is `ll2-new`
(bko-holt from 512bf7ba, code a7d7cf9e; sha256 c028aaa3...). Both dumps of
NEW's run come from NEW, live and as root (ht1.sh's dumps). ht1.sh gives
load `--key-file` (the guest's console-passphrase), so the luksAddKey
prompt wasn't met.

| | OLD `ll1-new` | NEW `ll2-new` |
|---|---|---|
| fsmeta | 0 differences (375 from the boot stage) | 0 differences (375 from the boot stage) |
| health | ok | ok (swap on, both containers open) |
| judge | 2 of 693: `keyslots_active` 2 -> 1 on both | 0 of 699 |
| key slots, `/` and swap | source 2, restored 1 | source 2, restored 2; `key_files` `/crypto_keyfile.bin` slot 1 on both, the same iterations (5753502, 5809284) |
| RESULT | FAIL (1) | PASS |

The six extra fields are NEW's `key_files` records, equal on both sides.
Records: `chopin:/bkoscratch/holttest1d/ll2-new/linuxlite82/`; ledger row
chopin-20261220T111011Z-9fbcb1c2. **Approved by the user 2026-12-20**
(Linux Lite's restore output only; pearOS was compared and approved
separately, above; MocaccinoOS isn't covered).

## Real run (the testbed the user names; g3's steps)

**Not run yet.** The user asked on 2026-12-19: "Run BackShot1 on g3 for
Linux Lite 8.2". Naming g3 is the OK to erase its internal disk, for that
one run (CLAUDE.md, "Naming"); the session still reads the serial on g3's
stick and the user confirms it before the erase. Before anything is erased
the session says in one line what it resolved (backshot1/README.md, "Asking
for a run"): g3, Linux Lite 8.2, Calamares's "Erase disk" with "Encrypt
system" (ESP, LUKS1 ext4 `/` with `/boot`, LUKS1 swap; attended), from
`linuxlite-bootstrap.sh`.

**The gate's order.** docs/os-branches.md puts a passing rehearsal before
the hardware run. Run 3 failed two checks of its own (fixed on this branch,
the last in 0db198e2) and its boots 3 and 4 haven't run. Run 4 (2026-12-19,
cinqcent) stopped before the erase on the fail-closed Secure Boot check,
fixed in 00134ce7. The user then chose to go straight to hardware ("go
straight to x13 or g3, whichever is free", 2026-12-19): g3 was free (on its
stick for two days, the D7 void-zbm test install on its disk), x13 was
running the Xubuntu restore of that day.

### g3, as recorded

| | |
|---|---|
| Machine | GMKtec NucBox G3 Pro (`choubox` until 2026-12-13), i3-10110U, 16 GB, UEFI (firmware "G3 Pro" 1.01), Secure Boot off |
| Erased, twice (install, restore) | SATA (AHCI) TWSC TSC10N512-H6Q10S, serial **`TTSMA259LX00914`** (g3.conf's `INTERNAL_SERIAL`, read on the machine 2026-12-13), 477 GB; `sda` beside the stick's `sdb` so far, but only the serial counts |
| The drive | the rescue stick's own partition 4, ext4, `LABEL=bs1-g3` (`BACKUP_LABEL`, `BACKUP_FSTYPE`); the stick's serial `FC012A3B5455B` (`STICK_SERIAL`) |
| The backup | Bigfoot's REST server (`BACKUP_REPO`) |
| NIC | Intel I226-V (`igc`), `e0:51:d8:20:b1:d5`; Bigfoot's `/etc/hosts` names `g3.local` |
| Boot | `STICK_SWITCH=yes`: the firmware starts the stick whenever it is in; the stick's switch (backshot1/README.md, "g3's switch") leaves it for the internal disk, and then the firmware follows BootNext, else BootOrder |

**What g3 changes for the script: nothing but its arguments.** The drive
is only where ISO and KEYS_DIR are, and `backshot1 bootstrap` names both.
For g3, read against the code:

- SATA, not NVMe: the partitions are `/dev/sdX1` to `sdX3` (`part`), the
  fstab module's disk is `sdX` and its rotational flag 0, so `/tmp` on a
  tmpfs, as the installer writes for an SSD (tests: `Testbeds`).
- 16 GB of RAM: swapSuggestion's swap is 8 GiB x 1.1 again ("The layout").
  The rescue's zram0 is half the RAM, bigger than in the rehearsal; it is
  off during the install anyway.
- The ISO and the keys are on the stick's own disk, which is USB: both
  refusals hold. They fail closed since 2026-12-19 (`on_disk`, as
  sparky-bootstrap.sh's).
- Secure Boot on stops the script before the erase.

### Step 0. On Bigfoot: the session's files and the tools

g3 isn't touched. The driver is this worktree's; bko-holt is built from
this branch's head for x86-64 (Bigfoot is arm64), as for CentOS
(docs/design/centos.md, "Step 0"), on the host `testvm/pick-host --reserve
3 4` gives; rustic-bko is the 0.12.0+backotter.8 that every g3 run used.

```
W=~/backotter-work/linuxlite-g3; mkdir -p $W/state $W/tools
cat >$W/env.sh <<'ENV'
set -o pipefail
W=~/backotter-work/linuxlite-g3; R=~/git/backotter-os-linuxlite; D=$R/testvm/realworld/backshot1
K=~/.ssh/backshot1; P=$K/disk-passphrase; SER=TTSMA259LX00914
B=/mnt/bs1-backup/backshot1
export BS1_STATE=$W/state; unset BS1_HOST
OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i $K/id_ed25519 -o IdentitiesOnly=yes
      -o HostKeyAlias=bs1-thinkpad -o UserKnownHostsFile=$K/known_hosts -o StrictHostKeyChecking=yes)
rescue() { ssh "${OPTS[@]}" "backotter@$(cat $W/state/rescue-ip)" "$@"; }
put() { rescue "sudo -n sh -c 'umask 077; cat >$B/$2'" <"$1"; }
G() { ssh "${OPTS[@]}" root@g3.local "$@"; }
bs() { "$D/backshot1" --on g3 "$@"; }
ENV
. $W/env.sh
git -C $R status --short; git -C $R rev-parse HEAD | tee $W/tools.commit       # clean
# bko-holt: built as centos.md's Step 0 builds it, from $R, into $W/tools/
cp ~/backotter-work/tuxedo-g3/tools/rustic-bko $W/tools/
sha256sum $W/tools/* | tee $W/tools.sha256     # rustic-bko: 7098bc27ea65...
```

`P` is the usual BackShot passphrase (one for every new BackShot install
since 2026-12-14), 12 bytes with no final newline, printable ASCII: the
script's `check_passphrase` takes it. It is never typed into a command line
or shown.

### Step 1. Look at g3; nothing is changed

Nobody else may drive g3 meanwhile: no live pid in
`~/backotter-work/backshot1-locks/TTSMA259LX00914.lock`, no BackShot1All g3
lane running, no other session's run in progress (ask the user if in
doubt). g3 must be on its stick: if its installed system lets the driver in,
`bs to-stick` (it sets the switch to "stick"); otherwise a person restarts
it and presses Esc while the stick says it is leaving. Then:

```
. ~/backotter-work/linuxlite-g3/env.sh
bs find-rescue                                   # RESCUE=ADDRESS, saved in $W/state/rescue-ip
rescue 'hostname; lsblk -o NAME,SIZE,TYPE,TRAN,SERIAL,FSTYPE,LABEL,MOUNTPOINTS; sudo -n efibootmgr;
  findmnt -S LABEL=bs1-g3; cat /sys/kernel/security/lockdown;
  od -An -t u1 /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c' </dev/null | tee $W/look.txt
```

- one disk with serial `TTSMA259LX00914`, `TRAN` `sata`, nothing mounted
  from it; one BackOtter stick (`FC012A3B5455B`), its partition 4 `bs1-g3`;
- Secure Boot: the last line's fifth number `0` (`6 0 0 0 0`, or no such
  variable). `1`: stop, and ask the user to turn it off in g3's firmware
  setup. The whole variable, no `-j`: the rescue's od (uutils 0.12) can't
  skip in an efivarfs file (00134ce7);
- what the internal disk holds now: a test install, nothing else. Anything
  that doesn't look like one: stop and ask.

Tell the user the serial and what is on the disk; go on once they confirm
the erase of `TTSMA259LX00914`.

### Step 2. The keys on bs1-g3

```
rescue 'findmnt -S LABEL=bs1-g3' </dev/null                # nothing, or TARGET /mnt/bs1-backup
```

`B`, `put` and Step 4's `bs1-efi` copy all use `/mnt/bs1-backup`. If
`findmnt` shows bs1-g3 mounted anywhere else (`/run/bs1-backup`, say),
unmount it there first, `rescue "sudo -n umount TARGET" </dev/null`, or
the keys would land in a plain directory on the stick's own root file
system. A busy umount: stop and ask (something on the stick uses it).
Then:

```
rescue "sudo -n sh -c 'mkdir -p /mnt/bs1-backup; findmnt -S LABEL=bs1-g3 -M /mnt/bs1-backup >/dev/null || mount -t ext4 LABEL=bs1-g3 /mnt/bs1-backup || exit 1;
  findmnt -S LABEL=bs1-g3 -M /mnt/bs1-backup && mkdir -p -m 700 $B/keys && df -h /mnt/bs1-backup && ls -la $B/keys'" </dev/null    # 6 GB free or more
```

The passphrase there now must be saved on Bigfoot before it is replaced:
older g3 backups need theirs.

```
rescue "sudo -n cat $B/keys/disk-passphrase" </dev/null | cmp -s - $P && echo USUAL-ALREADY
for f in g3-disk-passphrase g3-centos-disk-passphrase; do
    rescue "sudo -n cat $B/keys/disk-passphrase" </dev/null | cmp -s - $K/$f && echo "SAVED-AS $f"; done
```

Go on after `USUAL-ALREADY` or a `SAVED-AS` line (or when there is no such
file); otherwise first copy it into a file of its own in `~/.ssh/backshot1`
(umask 077), and note which backups need it. Then:

```
put $P keys/disk-passphrase
put $K/id_ed25519.pub keys/authorized_keys
put $K/ssh_host_ed25519_key keys/ssh_host_ed25519_key
put $K/ssh_host_ed25519_key.pub keys/ssh_host_ed25519_key.pub
rescue "sudo -n ls -l $B/keys" </dev/null                  # all four, mode 600
```

### Step 3. The install. THIS ERASES g3's INTERNAL DISK

```
bs bootstrap bs-linuxlite linuxlite-bootstrap.sh --erase-serial TTSMA259LX00914 \
    --input cage:/bkoscratch/rebuild-inputs/linuxlite82/linux-lite-8.2-64bit.iso \
    --input cage:/bkoscratch/rebuild-inputs/linuxlite82/linux-lite-8.2-64bit.iso.sha256 \
    --ok BKO-LINUXLITE-INSTALL-OK -- {SERIAL} {INPUT:linux-lite-8.2-64bit.iso} {KEYS} {HOST} 2>&1 | tee $W/bootstrap.log
```

- `bootstrap` refuses unless `--erase-serial` is g3.conf's serial and g3 is
  on its stick. It copies the script, the ISO (2.4 GiB) and its `.sha256`
  from cage into `backshot1/bootstrap/bs-linuxlite/` on bs1-g3, through
  Bigfoot (Czerny's `/bkoscratch/rebuild-inputs/linuxlite82/` has the same
  file; both `.sha256` files say `c0967038...e9b0`), checks the SHA-256 on
  both ends, starts the script detached on the stick and polls it (120
  min). It fills the placeholders as `linuxlite-bootstrap.sh
  TTSMA259LX00914 $d/backshot1/bootstrap/bs-linuxlite/linux-lite-8.2-64bit.iso
  $d/backshot1/keys g3`.
- The script refuses, with nothing erased: Secure Boot on, efivarfs not
  mounted, not exactly one disk with the serial, a USB disk, the ISO, the
  keys or the stick on that disk, something on it mounted, another ISO.
- Its log: the script writes it to `/run/bs1-bootstrap/bs-linuxlite.log` on
  the stick (a tmpfs, gone at the next boot); at the end `bootstrap` copies
  it to `$W/state/bootstrap-bs-linuxlite.log` here and beside the script on
  bs1-g3 (`$B/bootstrap/bs-linuxlite/bs-linuxlite.log`). It must have `erasing /dev/sdX (TTSMA259LX00914, ...)`, `fstab
  module: sdX ssd=yes`, three partitions (p3 about 8.8 GiB), `the fallback
  /boot/efi/EFI/BOOT/ holds GRUB (grubx64.efi)`, no rescue swap left off,
  and last `BKO-LINUXLITE-INSTALL-OK`. Nobody needs to watch it.

### Step 4. The first boot: three prompts, typed at g3

**From here a person is at g3, with its screen and keyboard.**

```
rescue 'sudo -n efibootmgr' </dev/null | tee $W/nvram-installed.txt     # no Linux_Lite entry: none is made
bs reboot                                        # the switch to "internal" ("BKO rescue" deleted), then restarts
```

At g3: the stick says "leaving the stick for the internal disk" and waits
5 s: **don't press Esc.** The firmware then starts the disk's
`EFI/BOOT/BOOTX64.EFI` (Ubuntu's GRUB), which asks "Enter passphrase for
hd0,gpt2 (...)": the usual BackShot passphrase, Enter. GRUB's PBKDF2 takes
tens of seconds. Linux then asks twice behind the Linux Lite splash, for
the root and then for the swap: type it at each, Enter, and wait for the
next. A dark screen (below): type blind, about 15 s apart. Then, on Bigfoot:

```
. ~/backotter-work/linuxlite-g3/env.sh
BS1_ATTENDED=yes bs wait-host                    # waits up to 1800 s
G 'head -n 3 /etc/os-release; findmnt -no SOURCE /; swapon --show; efibootmgr;
  lsblk -o NAME,SIZE,TYPE,TRAN,SERIAL,FSTYPE,MOUNTPOINTS; systemctl --failed --no-legend' </dev/null | tee $W/first-boot.txt
```

- Linux Lite 8.2; `/` on `/dev/mapper/luks-<UUID>`, the swap in use;
  BootCurrent the firmware's own entry for the new ESP's fallback;
- the one failed unit is `user@<lightdm's UID>.service`, the image's own
  ("Verified facts about the image"): nothing else.

**If the firmware doesn't reach the disk** (the stick's rescue system comes
up, or "no bootable device"): get to the rescue system (Esc at "leaving the
stick"), then point BootNext, once, at the new ESP's fallback. That writes
the firmware's NVRAM only, out of BootOrder; the disk stays as the install
left it.

```
bs find-rescue
rescue 'findmnt -S LABEL=bs1-g3' </dev/null                # mounted elsewhere: umount it there first (Step 2)
rescue "sudo -n sh -c 'mkdir -p /mnt/bs1-backup; findmnt -S LABEL=bs1-g3 -M /mnt/bs1-backup >/dev/null || mount -t ext4 LABEL=bs1-g3 /mnt/bs1-backup'" </dev/null
put $D/bs1-efi bs1-efi
DEV=$(rescue 'lsblk -dnrpo NAME,SERIAL' </dev/null | awk -v s=$SER '$2 == s { print $1 }'); echo "$DEV"      # /dev/sdX
rescue "sudo -n python3 $B/bs1-efi oneshot 'Linux Lite first boot' ${DEV}1 '\\EFI\\BOOT\\BOOTX64.EFI'" </dev/null
bs reboot
```

### Step 5. Stage, adopt

```
bs stage $W/tools 2>&1 | tee $W/stage.log
bs adopt 2>&1 | tee $W/adopt1.log                # family A: "GRUB asks for the passphrase of luks-<UUID> before Linux"
bs adopt 2>&1 | tee $W/adopt2.log                # nothing changed
bs unlock                                        # UNLOCK=attended; both volumes typed
bs hold on
bs preflight 2>&1 | tee $W/preflight.log         # UNLOCK=attended, OK
```

Family A changes nothing that boots: crypttab and the initramfs stay as
the installer left them, so no restart is needed here (each costs three
prompts).

### Step 6. Phase 1

```
bs phase1 --detach 2>&1 | tee $W/phase1.log      # UNLOCK=attended; RUN=...
RUN=$(sed -n 's/^RUN=//p' $W/phase1.log | tail -n 1); echo "$RUN" | tee $W/RUN
```

Phase 1's `UNLOCK=attended` marks the state attended: `to-stick` and
`wait-host` then wait 1800 s.

### Step 7. Restore and verify, step by step. THIS ERASES g3's INTERNAL DISK AGAIN

`cycle` refuses an attended run (backshot1/README.md, "The hands-free
cycle"), so:

```
. ~/backotter-work/linuxlite-g3/env.sh; RUN=$(cat $W/RUN)
bs to-stick                                      # the switch to "stick", the restart, find-rescue
rescue 'lsblk -dnro NAME,SERIAL,TRAN' </dev/null      # TTSMA259LX00914, sata
bs plan $RUN 2>&1 | tee $W/plan.log              # writes to that disk alone
bs phase2 $RUN 2>&1 | tee $W/phase2.log          # RESULT: PASS
bs reboot                                        # the switch to "internal"; BootNext is the restore's
```

At g3: the three prompts again, as in step 4. Then:

```
bs wait-host && bs verify $RUN 2>&1 | tee $W/verify.log      # UNLOCK=attended, RESULT: PASS
```

g3 is left on the restored Linux Lite, its switch at "internal". The run
goes in the attended block (backshot1/README.md, "Attended runs go first,
in one block"); after a PASS, the gate's last step (bs1-all's row, the
memory note).

**A person is needed at g3:** at step 4's boot and step 7's (three prompts
each); only if something fails, Esc at "leaving the stick", or the power
button. Step 1 needs one only if g3's installed system doesn't let the
driver in.

### The first restore's swap (run ubuntu-26.04-20261219-194009)

The first g3 run's restore booted with its swap locked: systemd waited
90 s for `dev-mapper-luks\x2d13f9....device`, swap.target failed, and
verify FAILed "the same swap is in use". The source's
`/boot/initrd.img-7.3.0-linuxlite` had both lines in cryptroot/crypttab,
`/` and the swap `luks-13f9d6c2-...`; the restored system's had only `/`.
cryptsetup's cryptroot hook adds the resume device's line, from RESUME, or
with none set (this system has no conf.d `resume` and its image no
`zz-resume-auto`) from /proc/swaps' biggest `/dev` entry: the installer
had the swap on (`swapon` from the rescue's root, as the bootstrap's
"mount" step does), and bko-holt's boot stage ran `update-initramfs -u -k
all` in a chroot with no swap on. The same hook behaviour the bootstrap
met itself (07dadd63).

The fix, in bko-holt load (`CRYPT_SWAPS_VIEW`, holt/src/load/commands.rs;
docs/design/layload.md, the boot stage's step 3): for an initramfs-tools
source with a swap in a LUKS container of its own in crypttab, the boot
stage first reads the restored images' cryptroot/crypttab
(unmkinitramfs, in the chroot); a container whose line is there has its
open mapping (`/dev/dm-N`, opened by assemble) shown in the chroot's
/proc/swaps while the initramfs is remade, by a file of the rescue's
bound over it, taken away after, on every exit. Its line is written as
the kernel's: the path padded with spaces to column 40, because the
hook's `cut -d " " -f 1` would take a tab-joined line whole and find no
device (the first version did that; review caught it). Nothing is turned
on, nothing written on the target beyond the images (the unpacked images
go in its /tmp, whose times are put back), no key used. A remade
image set without the line is a warning in restore.log. Systems whose
images had no such line, and other generators, run the command as
before. The user approved this restore-output change (2026-12-19), and its
fsmeta/judge comparison (below) on 2026-12-20.

### The second restore: PASS (2026-12-20)

Same backup (ubuntu-26.04-20261219-194009), bko-holt rebuilt from
d31d60db and staged, bs1-manifest with the Linux Lite allowances
(66adafc2). The plan showed the CRYPT_SWAPS_VIEW step; phase 2 passed
(restore 20261219-204414) with no warning in restore.log. The restored
boot asked its three prompts (GRUB, then root and swap behind the
splash; the first wait-host's 30 min ran out before they were typed),
and verify passed every check: `swapon --show` has `/dev/dm-1`, and the
restored initramfs's cryptroot/crypttab has both lines again, `/` and
the swap. bs1-manifest compared 291117 files: 36 missing, 29 added, 373
changed, 1 xattr difference, none unexpected; os-release and the icon
link are the two Linux Lite allowances. The only failed unit is the
image's own `user@110.service`, as before the backup. `ubuntu.sources`
kept its immutable flag (`lsattr`: `----i---------e-------`).
bs1-all's row for this is `lib-linuxlite-g3` (it replaces the waiting
`bs-linuxlite`: a library row, no reinstall; steps mode for the three
prompts). Then owed, all done 2026-12-20: the fsmeta/judge comparison for the restore
change, HoltTest and the osrel row.

**The osrel row (2026-12-20).** None of its own is needed: Linux Lite's
`/usr/lib/os-release` (from the ISO's squashfs; `/etc/os-release` links
to it) says `ID=ubuntu`, `VERSION_ID="26.04"`, `NAME="Ubuntu"`; only
`PRETTY_NAME="Linux Lite 8.2"` names it. `holt/src/osrel.rs`'s
`("ubuntu", "26", "Ubuntu 26.04")` row takes it, as it does Lubuntu. The
SUPPORTED doc comment names it, and the test `osrel::tests::linuxlite82`
pins that exact file: accepted, matched by that one row, not listed in
`supported_names()`, and named "Linux Lite 8.2" in the refusal at another
Ubuntu major (1c9ef1d7; holt suite 1945 passed, reviewed).

### g3's risks

- **The first boot has no NVRAM entry.** The installer's grub-install sees
  no efivarfs, so the firmware must find the fallback by itself, as on a
  real Linux Lite install. g3's firmware does make such entries: Debian
  14's bootstrap log on g3 (Bigfoot `~/backotter-work/debian14-g3/`,
  2026-12-16) lists `Boot000E* UEFI OS HD(1,GPT,...)/\EFI\BOOT\BOOTX64.EFI`
  for the ESP then on the disk, made by the firmware. That a new one is made
  for this install, before the stick's switch hands over, is not shown; the
  fallback is in step 4. The restore's boot stage remakes the "UEFI OS"
  entry, as for Peppermint on the A100 (docs/design/peppermint.md).
- **The screen.** g3 loses its picture when the monitor sleeps; i915 then
  finds both connectors disconnected, with no EDID (docs/design/centos.md,
  "The screen"). openmamba's first boot on g3 went dark after GRUB's prompt
  (2026-12-15, on its branch). GRUB's prompt is the firmware's console;
  the two after it are behind Plymouth. Keep the monitor awake, its own
  power saving off. A dark screen with the keyboard alive: type blind. The
  installed boot line isn't changed for g3 (installer fidelity); only to
  find out where a boot stops, `e` on the entry in GRUB's menu and `quiet
  splash` taken out for that one boot, which writes nothing to the disk.
- **Secure Boot** must stay off on g3: the fallback is Ubuntu's GRUB
  without shim, and the kernel is unsigned. Step 1 reads it; the script
  refuses it.
- **One stick is everything:** the live system, the ISO, the keys and the
  run's records. If it drops off the bus during the install, the install
  fails, with the disk erased; the stick still starts by Esc, and the
  bootstrap can run again.
- **The passphrase on bs1-g3 changes** to the usual one. Restoring an older
  g3 backup afterwards needs its own put back first (step 2).
- **The tester user's password** is the script's random one
  (`/root/tester-password`), not the fixed BackShot test password: nothing
  of the run logs in as tester. Setting it after the first boot (as
  CentOS's run did) would change `/etc/passwd`, where this image keeps the
  hash: the user's call.

### On the A100 or the x13

The same steps with `--on a100` or `--on x13`, that conf's serial
(`S7XMNF0Y787118`, `214532A60C34`), drive (`bs1-a100`, `bs1-x13`, ext4) and
host name. Neither has a stick switch: they follow BootNext, and the stick
is reached by hand with F12. The A100's NVRAM: "Open items".

## Open items

- **The rehearsal has not passed.** The first run (cage, 2026-12-11)
  matched the layout to the sector (sfdisk's lines as above) and copied the
  image, then stopped at cryptroot's resume line (fixed). The second run
  (cage, 2026-12-11) passed that and stopped at the users step: its check
  asked `getent shadow tester`, and the image has no `/etc/shadow`, so
  shadow's chpasswd wrote the hash to `/etc/passwd` and getent found no
  line (found from the image's files and shadow's rules; the run's disk
  wasn't opened). Fixed: the check reads the files.
  The third run (cage, 2026-12-11) installed, booted the installed disk
  (GRUB's prompt on OVMF's serial console, then the two initramfs prompts
  typed blind behind Plymouth), and passed the layout, LUKS, swap, fstab,
  crypttab, the initramfs's `cryptroot/crypttab` (both volumes), GRUB, the
  ESP, the keyboard, LightDM, the users and bs1-adopt (family A, twice). Two
  checks failed, both wrong about the image, not the install (its disk
  opened read-only afterwards): "no unit failed" met the image's own
  `user@110.service` (see "Verified facts about the image"), and the locale
  check wanted ten lines in `locale.conf`, which has eleven: it forgot
  shellprocess's `LANGUAGE=en_US:en`. Fixed: the boot checks accept that
  one unit only while its cause holds, and compare `locale.conf` whole.
  Not rerun yet; boots 3 and 4 (after bs1-adopt) haven't run.
- **`chattr +i` on `ubuntu.sources`** (choose-apt-mirror.sh): kept. g3's
  second restore has the flag back (`lsattr`, 2026-12-20).
- **The shared machine-id.** Every install has the image's 2020
  `/etc/machine-id`. A restore keeps it, which is right, but it may confuse
  anything that keys on it across the farm's Linux Lite systems.
- **Ubuntu's grub-install into `EFI/Linux_Lite`.** It is expected to put
  shim, the signed GRUB, `mmx64.efi` and a stub `grub.cfg` with
  `cryptomount` there. Whether it also writes the removable path's shim or
  `fbx64.efi` is unverified. The script only requires `grubx64.efi` and
  `grub.cfg`.
- **The testbeds' NVRAM.** No `Linux_Lite` entry is made, so the
  firmware must reach the disk's fallback by itself. The A100 has many
  stale entries from earlier runs: its boot order, F12, or `bs1-efi
  oneshot` by hand. g3's firmware makes its own "UEFI OS" entries ("g3's
  risks").
- **Timing at the initramfs prompts.** cryptroot gives each volume three
  tries. A typed passphrase that arrives while the last one is still being
  checked could be lost. The rehearsal's delays are spaced about 15-40 s
  apart for that; on a testbed a person types.
- **The initramfs `cryptroot/crypttab` line form.** The script and rehearsal
  accept any source field, as long as the name and `none` match.
- **No GPG signature** exists for the ISO. Only its sha256 is pinned.
