# Linux Lite 8.2 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/linuxlite-bootstrap.sh` installs Linux Lite 8.2
(Ubuntu 26.04.1 LTS "Resolute Raccoon" underneath) on the A100 from the
rescue stick. It lays out the disk the way Linux Lite's own installer does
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
(fixed, not rerun yet). Nothing has touched the A100. Both wait for the
user's approval.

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
  be off; the A100 keeps it off (since 2026-12-01).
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
- A disk with less than 12 GiB + 600 MiB + the swap free gets no swap: p2
  runs to the end. The script handles that (no swap mapper, no
  openswap.conf, no `resume=`), but it will not happen on either disk.

## Unlocking: attended, three prompts a boot

- **GRUB.** The firmware boots `EFI/BOOT/BOOTX64.EFI` (the signed GRUB; no
  NVRAM entry exists). GRUB reads `EFI/ubuntu/grub.cfg`, whose `cryptomount
  -u` opens the root to find `/boot/grub`. It prints "Enter passphrase for
  hd0,gpt2 (...)" on the firmware console, and "Slot 0 opened" after. On
  the A100 a person types it. GRUB's PBKDF2 over LUKS1 is slow: expect tens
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
  it by hand"). So the round runs step by step with a person at the A100,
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

## Real run (the A100)

Not done; it waits for the user. Put these on mybig512's XFS
(`LABEL=mybig512`):

- `linuxlite-bootstrap.sh` and `linux-lite-8.2-64bit.iso` in
  `backshot1/linuxlite/`;
- `keys/disk-passphrase` (`printf '%s'`, no newline), beside
  `authorized_keys` and `ssh_host_ed25519_key{,.pub}`.

Boot the A100 from the rescue disk (one BackOtter disk only), then, as
root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/linuxlite/linuxlite-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/linuxlite/linux-lite-8.2-64bit.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

After `BKO-LINUXLITE-INSTALL-OK`:

1. Reboot. A person types the passphrase three times: at GRUB, then twice
   behind the splash.
2. Run `backshot1 stage` and adopt. Adopt records family A and changes
   nothing.
3. Take phase 1.
4. Restore and verify step by step. `cycle` refuses an attended run. The
   restored boot needs the three prompts again.
5. Put the run in the attended block.

The firmware must boot the NVMe's fallback path. No `Linux_Lite` NVRAM entry
is made, so the A100's boot order or F12 has to reach it; see the open
items.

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
- **`chattr +i` on `ubuntu.sources`** (choose-apt-mirror.sh). Does bko-holt's
  backup record the immutable flag, and its restore put it back? If not,
  verify should show a difference. Restore fidelity says it must be kept. To
  be checked in the first round trip.
- **The shared machine-id.** Every install has the image's 2020
  `/etc/machine-id`. A restore keeps it, which is right, but it may confuse
  anything that keys on it across the farm's Linux Lite systems.
- **Ubuntu's grub-install into `EFI/Linux_Lite`.** It is expected to put
  shim, the signed GRUB, `mmx64.efi` and a stub `grub.cfg` with
  `cryptomount` there. Whether it also writes the removable path's shim or
  `fbx64.efi` is unverified. The script only requires `grubx64.efi` and
  `grub.cfg`.
- **The A100's NVRAM.** It has many stale entries from earlier runs. With
  no `Linux_Lite` entry, the NVMe fallback must be reachable (boot order,
  F12, or a `bs1-efi` entry made by hand). Check before the real run.
- **Timing at the initramfs prompts.** cryptroot gives each volume three
  tries. A typed passphrase that arrives while the last one is still being
  checked could be lost. The rehearsal's delays are spaced about 15-40 s
  apart for that; on the A100 a person types.
- **The initramfs `cryptroot/crypttab` line form.** The script and rehearsal
  accept any source field, as long as the name and `none` match.
- **No GPG signature** exists for the ISO. Only its sha256 is pinned.
