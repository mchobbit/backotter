# SparkyLinux 8.4 Xfce on the A100 (BackShot1)

**Gate (docs/os-branches.md) met 2026-12-14; ready to merge.** Rehearsal PASS
2026-12-13 ("Rehearsal"); every `holt/src` change reviewed; BackShot1 PASS on
the A100 and HoltTest PASS three times, both approved by the user 2026-12-14
("Real run", "HoltTest"). Holt suite on the branch with `main` at its head
merged in (9d3c6dd3, 7e2cc035 of `main`): 1808 passed, 0 failed. Merged into
`main` (3229ffbd); the `bs-sparky` row of bs1-all's rows.json no longer waits
and runs after `bs-peppermint` in the g3 lane (2026-12-23).

2026-12-11. `testvm/realworld/sparky-bootstrap.sh` installs SparkyLinux 8.4
"Seven Sisters", the Xfce edition, on the A100 from the rescue stick. It lays
the disk out the way the ISO's own installer does when a person picks "Erase
disk" and "Encrypt system". That installer is Calamares 3.3.14 (package
`calamares 3.3.14~sparky8~4-1`, kpmcore 24.12.3) on Debian 13 trixie, with
Sparky's own shell-script modules. The result is a stock installer-made
system for BackShot1. `sparky-bootstrap-qemu.sh` rehearses the install and
bs1-adopt in QEMU. Unit tests are in
`testvm/test2/tests/test_sparky_bootstrap.py`.

The script takes the same arguments as kubuntu-bootstrap.sh: `SERIAL ISO
KEYS_DIR HOSTNAME`. It makes the same disk-serial safety checks:

- It picks the target disk by serial.
- It refuses a USB disk, a mounted disk, and the disk holding the ISO, the
  keys or the stick.
- Before the wipe it stops if an md array or an LVM volume on the disk also
  sits on another disk. It closes the holders that sit only on this disk
  (crypt, LVM, md), children first.
- Each check stops the run if its own command fails.

Secure Boot is off on the A100 (since 2026-12-01). The firmware still has a
`SecureBoot` EFI variable, so Sparky's `securebootinstall` and
`securebootfix` modules run, as they would for a person installing there.

## Release, checksum, signature

| | |
|---|---|
| ISO | `sparkylinux-8.4-x86_64-xfce.iso`, 2089811968 bytes |
| sha256 | `7103af4d18741842202fca3cbe838855c51724d66563931c24522c0437796537` |
| Download | https://sourceforge.net/projects/sparkylinux/files/xfce/sparkylinux-8.4-x86_64-xfce.iso/download |
| Signature | Sparky signs the edition's sum list (`xfce.allsums.txt`, signature `xfce.sig`, key `iso.key`). The signature was checked good, by key `1F61A0A8478AE18EA3E77CF9C39D3F722C86EECA`, and the ISO's sha256 is the signed list's. |
| Copy | chopin, `/bkoscratch/rebuild-inputs/sparky-8.4/` (the ISO, `xfce.allsums.txt`, `xfce.sig`, `iso.key`) |
| Image | os-release `ID=sparky`, `VERSION_ID="8.4"`, `PRETTY_NAME="SparkyLinux 8.4 (Seven-Sisters)"`; kernel `6.12.101+deb13-amd64`; live-boot (`/run/live/medium`, `/live/filesystem.squashfs`) |

The script checks the ISO's size and sha256 before it does anything else.
It then checks each installer file it replays by sha256 (`INSTALLER_SUMS`,
35 files: `settings.conf`, the branding, the module confs, and the module
code under `/usr/lib/x86_64-linux-gnu/calamares/modules`). If any of them
differs, the run stops: the replay would no longer be that installer's.

## How the script replays the installer

The live system is the ISO's `live/filesystem.squashfs` under a tmpfs
overlay, chrooted into, with live-boot's paths bound in. The tools the
installer runs on the live system (sfdisk, mkfs, cryptsetup, rsync, sed,
systemd-machine-id-setup) are run from there. The target is mounted inside
the live root at the installer's `/tmp/calamares-root-XXXXXXXX`.

The exec sequence, from the ISO's `settings.conf`:

```
partition mount unpackfs machineid fstab locale keyboard localecfg users
displaymanager networkcfg hwclock services-systemd grubefiinstall packages
luksbootkeyfile sparkyhooks securebootinstall initramfscfg initramfs grubcfg
bootloader securebootfix umount
```

Step by step:

- **partition** (partition.conf: efi block 300 MiB with label `EFI`,
  `luksGeneration: luks1`, `initialSwapChoice: none`, ext4, no
  `partitionLayout`):

  | Partition | Start | Size | GPT name | Contents |
  |---|---|---|---|---|
  | p1 | 2 MiB (sector 4096) | 300 MiB (614400 sectors) | `EFI` | FAT32, `mkfs.fat -F32 -I -v`, no label, `/boot/efi` |
  | p2 | 302 MiB (sector 618496) | to sector total−67 | `root` | LUKS1 (`cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat`), opened as `luks-<UUID>`, holding ext4 (`mkfs.ext4 -qF`), no label, `/` |

  On a 4096-byte-sector disk: p1 at sector 512, 76800 sectors; p2 from
  77312. 3.3.14 does not align the root's end to 4 KiB (3.4 does). There is
  no swap. `/boot` is inside the LUKS volume.
- **mount**: the partitions, then mount.conf's extra mounts, sorted by mount
  point. mount.conf has no `mountOptions`, so every mount takes `defaults`.
- **unpackfs**: `rsync -aHAXSr '--filter=-x trusted.overlay.*'` from
  `/run/live/rootfs/filesystem.squashfs/` with the module's excludes; exit
  23 is allowed; `/` is made 755 only if it is 777.
- **machineid**: in MachineIdJob's order. The entropy files,
  `/etc/machine-id` and `/var/lib/dbus/machine-id` are removed first. The
  image's D-Bus file is a regular file holding its fixed ID
  (`ff8057572243789f9012bd8251a353af`). If it were left there,
  `systemd-machine-id-setup` would take it, and every install would share
  the ISO's ID. Then both entropy files are written, `/var/lib/urandom/`
  made for the first (the image has none). Then a new `/etc/machine-id` by
  `systemd-machine-id-setup --root` (checked not to be the image's ID), and
  `/var/lib/dbus/machine-id` linked to it.
- **fstab**: `/boot/efi` by UUID (check 2), `/` as `/dev/mapper/luks-<UUID>`
  (check 1), and `/tmp` on a tmpfs, since the root's disk is an SSD.
  crypttab: `luks-<UUID> UUID=<UUID> none luks,discard,keyscript=/bin/cat`.
  The fstab module runs before luksbootkeyfile, so the key field is still
  `none` here. Both files match the module's Python format strings to the
  byte (unit tests).
- **locale**: `/etc/localtime` linked to `Europe/Paris`; `/etc/timezone`.
- **keyboard**: `KEYMAP=us` in `/etc/vconsole.conf`,
  `/etc/X11/xorg.conf.d/00-keyboard.conf`, and `/etc/default/keyboard`
  (pc105, us), which is byte for byte the image's own.
- **localecfg**: `en_US.UTF-8` enabled in `/etc/locale.gen` in the module's
  "Locales enabled by Calamares" block, `locale-gen`, then `/etc/locale.conf`.
  `/etc/default/locale` is the image's link to `../locale.conf`, written
  through.
- **users**: `wheel` made with `groupadd --system`, then `autologin` (a
  plain group). `useradd -m -U -s /bin/bash -c tester tester`, added to
  users.conf's `defaultGroups` and `autologin`, home chowned.
  `%wheel ALL=(ALL) ALL` in `/etc/sudoers.d/10-installer` (mode 440). One
  random password for `tester` and for root (`setRootPassword`,
  `doReusePassword`), as yescrypt (`chpasswd -c YESCRYPT`, checked `$y$`),
  kept in `/root/tester-password` (mode 600) and printed nowhere. Autologin
  is on (`doAutologin`'s default). `/etc/hostname` and `/etc/hosts`.
- **displaymanager**: lightdm only. The script checks that no session the
  module's list names before Xfce is installed, so the module would pick
  Xfce. The module's two seds on `lightdm.conf` (`user-session=xfce`,
  `greeter-session=` the first greeter in `/usr/share/xgreeters`, expected
  to be `lightdm-greeter`), then `set_autologin`: `[Seat:*]` put first, and
  every line holding `autologin-user=` made `autologin-user=tester`.
- **networkcfg**: the live session's NetworkManager connections (none) and
  its `/etc/resolv.conf` (see the differences).
- **hwclock**: `hwclock --systohc --utc`, then `--directisa`; failures are
  ignored, as by the module.
- **services-systemd**: nothing configured.
- **grubefiinstall** (`bootloader-eficonfig`): grub-probe replaced by
  `exit 0`, `EFI/sparky` made on the ESP, the ISO's `/offline/*.deb` copied
  to `/debs`, then in the chroot `dpkg -i /debs/*.deb; dpkg --configure -a;
  apt install -f -y`, and grub-probe put back. This puts grub-efi-amd64 and
  efibootmgr in. grub-pc goes out (grub-efi-amd64 conflicts with and
  replaces it). The module's status is the last `mv`'s, so dpkg's errors are
  only logged.
- **packages**: `apt-get --purge -q -y remove 'sparky-backup-*' 'live-*'
  calamares`, then `apt-get --purge -q -y autoremove`. These must succeed.
- **luksbootkeyfile**: `/crypto_keyfile.bin` (`dd bs=512 count=4` from
  `/dev/urandom`, mode 600), added as a second key slot with `cryptsetup
  luksAddKey`, the passphrase on its stdin.
- **sparkyhooks**: `/` chmod 755. Its GRUB check compares a grep's output to
  `" "` and never appends anything. crypttab: `mv crypttab crypttab.bak`,
  then `awk '{gsub("none", "/crypto_keyfile.bin", $0); print}'` back into
  `crypttab`, so the line becomes `luks-<UUID> UUID=<UUID>
  /crypto_keyfile.bin luks,discard,keyscript=/bin/cat` and `crypttab.bak`
  stays. The user is the `/etc/passwd` line holding 1000 (the script checks
  it is exactly `tester`). The live `/etc/skel` is rsynced into its home,
  then `/tmp/sparkyfix` chowns the home in the chroot.
- **securebootinstall**: it runs when `/sys/firmware/efi/efivars/SecureBoot-*`
  exists, which is true with Secure Boot off. It installs the ISO's
  `/offlinesigned/*.deb` (shim-signed, grub-efi-amd64-signed, fwupd,
  mokutil and their dependencies) the same way. If `EFI/debian` is missing
  it makes it and copies `EFI/sparky/*` there.
- **initramfscfg**: Calamares's `encrypt_hook` into
  `/usr/share/initramfs-tools/hooks/` (mode 755). It copies
  `/crypto_keyfile.bin` and `/etc/crypttab` into the image.
- **initramfs**: `UMASK=0077` in
  `/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf`, then
  `update-initramfs -k all -c -t`. The script checks the image holds
  `cryptroot/crypttab`, `etc/crypttab` and `crypto_keyfile.bin`.
- **grubcfg** (`/etc/default/grub` exists, not overwritten): Plymouth is
  there and dracut is not, so:
  - `GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=<UUID>:luks-<UUID> root=/dev/mapper/luks-<UUID> splash'`
  - `GRUB_DISTRIBUTOR='Sparky'` (the image's line used `lsb_release`)
  - `GRUB_ENABLE_CRYPTODISK=y`, appended (the image has no line for it)
- **bootloader**: `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=Sparky --force`; the fallback copy of
  `EFI/Sparky/grubx64.efi` to `EFI/boot/bootx64.efi`; `grub-mkconfig -o
  /boot/grub/grub.cfg`. os-prober is off by grub-mkconfig's own default (the
  image's `GRUB_DISABLE_OS_PROBER=false` line is commented out). The script
  checks the menu, the `cryptomount -u` line, the NVRAM entry for
  `\EFI\Sparky\shimx64.efi` or `grubx64.efi` on the ESP, and that no other
  disk's system is listed. On FAT, `EFI/Sparky` and grubefiinstall's
  `EFI/sparky` are the same directory.
- **securebootfix**: `cp EFI/sparky/* EFI/debian/`. Its test is on a
  literal name, so it always copies.
- **umount**: the teardown.

Then, for BackShot1 only: openssh-server from Debian's archive, root by key
only (`PermitRootLogin prohibit-password` in
`/etc/ssh/sshd_config.d/10-backshot1.conf`), the fixed host key, and `ssh`
and `avahi-daemon` enabled. The passphrase is read only by cryptsetup, from
KEYS_DIR on its stdin. The script checks it is in no file of the new
system's `/etc`, `/root` or `/boot`. It prints `BKO-SPARKY-INSTALL-OK`.

### Where it differs from the installer

These are also listed in the script's header.

- Sparky's process-module scripts are replayed line by line, not run. They
  find the target with `mount | grep proc | grep calamares`, which would see
  the rescue's mount table, and they read the medium at `/run/live/medium`
  (here, the loop-mounted ISO).
- The in-chroot dpkg runs (grubefiinstall, securebootinstall, and
  BackShot1's openssh-server) get `DEBIAN_FRONTEND=noninteractive` and no
  terminal. The installer's get the live session's environment.
- machineid's entropy step would copy the live session's random seeds.
  Fresh 512-byte seeds (mode 600) stand in for them, in both entropy files
  (`/var/lib/urandom/` is made for the first, as the installer makes it).
- networkcfg would copy NetworkManager's DHCP `/etc/resolv.conf` from the
  live session. The rescue's resolv.conf, its contents as a plain file,
  stands in. The image's NetworkManager connections (none) stand in for the
  live session's.
- openssh-server is not on the image. The script runs `apt-get update` and
  `apt-get -y install openssh-server` (this needs the network and may pull
  newer dependencies from trixie than the ISO has), with a `policy-rc.d`
  that stops daemons from starting in the chroot. The package lists and
  downloaded `.deb`s are removed afterwards.
- No Calamares log is written into the target (no `preservefiles` in the
  sequence), and the script writes none either.

## How BackShot1 unlocks it

It does not. This is an attended install (family A), as Manjaro's GRUB
cryptodisk install and MocaccinoOS's are.

**What is typed at the screen.** At each boot, the firmware starts GRUB from
`\EFI\Sparky\`. If grub-install took the signed path, that is shim with
Debian's signed GRUB, which reads the `grub.cfg` beside it,
`EFI/Sparky/grub.cfg`. Only if that is missing does it read
`EFI/debian/grub.cfg` (securebootfix's copy). This is GRUB 2.12's rule, seen
by booting MX and antiX, antiX with the same package version as Sparky; Sparky
itself wasn't tried without the file. GRUB 2.06 reads only the latter
(docs/design/mx.md, "Which grub.cfg the signed GRUB reads"). Otherwise it is an
unsigned `grubx64.efi` with its config built in.
Either way, GRUB asks "Enter passphrase for ..." before Linux, because
`/boot` is inside the LUKS1 volume. The person types the passphrase there,
once. The initramfs then opens the same volume by itself: cryptroot reads
crypttab's `/crypto_keyfile.bin` with `keyscript=/bin/cat`, and
encrypt_hook put the key file in the image. So no second prompt is
expected.

**What bs1-adopt records.** Because crypttab's key field is a key file that
is not BackShot1's, bs1-luks puts the volume in its "own" list (it unlocks
without anyone typing, once Linux runs). Then `lk_grub_luks` sees, through
bs1-common's `grub_luks_boot`, that GRUB reads `grub.cfg` from that volume,
and puts `grub_luks_reason`'s text first in the reason. The record is:

```
family=A generator=initramfs-tools volumes= reason=GRUB asks for the passphrase of luks-<UUID> before Linux: /boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)
```

bs1-adopt changes nothing in crypttab or the initramfs. `bs1-verify
--unlock` says `UNLOCK=attended`. backshot1's cycle refuses an attended
record ("restore it by hand"), so the backup and restore are run by hand,
with the passphrase typed at GRUB after the restore too. The unit test
`AdoptFamilyA` runs bs1-luks's `luks_adopt` on a fake root shaped like this
install and gets that record (it needs bash 4, so it is skipped on the
Mac's bash 3.2; it passed on chopin).

**What a hands-free Sparky would need:** a family that rewrites GRUB to
`cryptomount -k` with a key from the drive, as family G does for Guix,
while the initramfs keeps using `/crypto_keyfile.bin`. It is not built.

## Rehearsal

**PASS on 2026-12-13** (user's go-ahead), on Cinqcent (`pick-host --reserve
8 12`), under `cmp-run.sh --reserve 8 12` with `WEAR_TAG=sparky:rehearse`,
WORK_DIR `/mnt/bko-ram/sparky-wt`, `DISK_DIR=/bkoscratch/sparky-wt`, from an
rsync copy of os/sparky at 3847525d, with the rescue test image
`backotter-live-linux-dev.20261212.cf9c247-amd64.img`. 45 checks ok, none
failed. The bootstrap took 324 s (the squashfs copy 228 s, 5.7G in /). The
logs are kept in `/bkoscratch/sparky-wt/pass1/` on Cinqcent; the bulk was
deleted.

- The first run (on 93e1053c) stopped in the bootstrap: `check_writes`
  refused the image's `/etc/localtime`, an absolute link to
  `/usr/share/zoneinfo/Etc/UTC`, followed on the stick's root. 3847525d
  checks only the parent directory of files that are replaced rather than
  written through (PLACE_FILES), and replaces `/etc/localtime` in the
  chroot as Calamares 3.3.14's SetTimezoneJob does (`rm -f`, `ln -s`). It
  also set the executable bit both scripts lacked.
- Settled by the run: GRUB is shim plus Debian's signed GRUB
  (shim-signed 1.51~1+deb13u1, grub-efi-amd64-signed 2.12+9+deb13u2), the
  one NVRAM entry `Sparky` to `\EFI\Sparky\shimx64.efi` (shim's postinst
  added none), `cryptomount -u` in `EFI/Sparky/grub.cfg`; EFI/debian holds
  the securebootfix copy, and the fallback EFI/boot holds GRUB. GRUB's
  passphrase prompt works on QEMU's serial. The greeter is
  `lightdm-greeter`.

```
sparky-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

It runs on a KVM host from `testvm/pick-host --reserve 8 12 --guest …`, in
`/mnt/bko-ram`, under `cmp-run.sh --reserve 8 12` with
`WEAR_TAG=sparky:rehearse` and `DISK_DIR` on `/bkoscratch`. The figures are
estimates, matching mocaccino's:

- Memory: QEMU's 8 GiB guest and its overhead.
- The RAM disk (WORK_DIR): the stick's copy, and the fake mybig512 holding a
  copy of the 2 GB ISO.
- `DISK_DIR`: the 40G NVMe qcow2, which an Xfce install grows to about
  8 GiB. It is deleted on a pass.

The guest needs QEMU's user network to reach Debian's archive (for
openssh-server). The SSH port defaults to 2992, which no other bootstrap
rehearsal uses, and `vm()` stops if the port is taken. The firmware is OVMF's
Secure Boot build with an empty variable store: Secure Boot off but
supported, as on the A100.

```
cd /mnt/bko-ram && WEAR_TAG=sparky:rehearse DISK_DIR=/bkoscratch/sparky-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/sparky-wt/testvm/realworld/sparky-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/sparky-8.4/sparkylinux-8.4-x86_64-xfce.iso /mnt/bko-ram/sparky-wt
```

The NVMe disk has serial `BKOSPKTEST`, the host name is `spktest`. The drive
is a fake mybig512 (GPT, XFS, 12 GiB), staged as the real one is. Three
boots:

- **rescue**: the stick runs sparky-bootstrap.sh. Then it checks
  `BKO-SPARKY-INSTALL-OK`, no passphrase in the logs, the teardown (no
  mounts in any mount namespace, no LUKS mapping, no loop device), the NVRAM
  entry for `\EFI\Sparky\`, and that the drive unmounts.
- **sparky** (the disk and the drive, from NVRAM): `testvm/console-boot.py`
  types the passphrase at GRUB's prompt on the serial console, and nothing
  else is typed. Root's SSH must answer with the fixed host key, which shows
  the initramfs asked nothing. Then it checks the boot state, the layout
  (LUKS1, two key slots, GPT names, ESP start and size, `/tmp` tmpfs, no
  swap), fstab, crypttab and `crypttab.bak`, the key file, the initramfs,
  GRUB's settings, the ESP files (`EFI/Sparky`, `EFI/boot/bootx64.efi`,
  `EFI/debian`), that no installer or live-boot is left, the user, lightdm's
  autologin, and no passphrase leak. Then bs1-adopt runs twice: the record
  must be family A as above, crypttab unchanged, and the second run must
  change nothing.
- **sparky-nodrive** (the disk alone, typed at GRUB as above):
  `bs1-verify --unlock` must say `UNLOCK=attended`, and the passphrase must
  be in no file of `/etc`, `/root`, `/var/log` or `/boot`.

There is no drive-unlock boot: family A unlocks nothing from the drive.

## The farm guest (sparky)

`testvm/make-sparky.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm guest
`sparky` from the bootstrap's own install, as `make-peppermint.sh` and
`make-tuxedo.sh` build theirs (docs/design/peppermint.md and tuxedo.md, "The
farm guest"). It runs the rehearsal above in its guest mode:
`SPARKY_GUEST=NAME` and `SPARKY_GUEST_SETUP=FILE` (the farm's setup script).
A rehearsal never sets them. Run with every outside tool stubbed, the script
before and after the change makes the same 103 calls with the same words. The
name has no version: osrel.rs takes every SparkyLinux 8.

**Not built yet.**

- **The install** goes onto a 32 GiB virtio disk (vda, serial BKOSPKTEST),
  with the host name NAME. The fstab module's SSD test reads vda's rotational
  flag, 1 on the farm, so fstab has no `/tmp` line there; the checks follow
  the flag.
- **The rescue boot keeps the rehearsal's firmware**, OVMF's Secure Boot build
  with an empty store. Peppermint's and TUXEDO's guests install on
  `OVMF_CODE_4M.fd` instead. Here that would give another system: that
  firmware has no `SecureBoot` variable, so `securebootinstall` would do
  nothing, and the guest would have no shim, no signed GRUB and no fwupd,
  which the A100's install has.
- **Every later boot is on `OVMF_CODE_4M.fd`** (vm-run `--no-secure-boot`'s),
  on the rescue boot's variable store. Both builds use the one empty template,
  `OVMF_VARS_4M.fd` (Debian's ovmf README: "with any OVMF_CODE image"). That a
  store written by the one boots on the other is not yet seen here: the
  guest's first boot shows it.
- **The NVRAM entry.** That firmware has an EFI shell, into which
  Peppermint's first build fell. Sparky has an entry of its own, so the store
  is kept, as TUXEDO's is, and the rescue boot has one more check: BootOrder
  starts with the entry for `\EFI\Sparky\shimx64.efi` (it did in the
  rehearsal: `0002,0001,0000`).
- **Its first boot** is the disk alone, the passphrase typed at GRUB by
  console-boot.py, with the rehearsal's checks. **The setup script** then runs
  in bs1-adopt's place:
  - root and `tester` get one password (SHA-512), and
    `/root/tester-password` goes;
  - `console=tty0 console=ttyS0,115200n8` goes after the installer's
    `GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=... splash'`, then
    update-grub. It stops if the file has not exactly one such line, if
    `GRUB_ENABLE_CRYPTODISK=y` is gone or if grub.cfg has no `cryptomount`.

  **GRUB's prompt needs no change of the system**: it is on OVMF's console,
  which the serial port carries, as for Peppermint, pearOS and the
  rehearsal. The kernel's words are for what follows. cryptroot asks on the
  last `console=`, so a key file that no longer opened the volume would put
  "Please unlock disk" in the serial log. That is where ht1.sh looks to tell
  that the initramfs asked nothing; without the words that check could not
  fail. Nothing else changes: lightdm's autologin, Xfce, Plymouth, GRUB's
  terminal, the ESP and the NVRAM entry stay. There is no nodrive boot. The
  run prints `INSTALLED`.
- **The check boot** boots the guest as `vm-run-options` says, with
  `--snapshot`, the passphrase typed at GRUB. Over SSH (`check-boot.txt`): no
  failed unit, the host name, os-release, the command line, the LUKS1 `/` on
  vda2 and the ESP on vda1, crypttab's one line and its key file opening the
  volume, BootCurrent `\EFI\Sparky\shimx64.efi`, the ESP's files, ssh, the
  passwords. The serial log must have ttyS0's `sparky login:` and no "Please
  unlock disk". Then `uefi-vars.fd` must have an entry on a partition (ht1.sh's
  `GV_ENTRY`), and the qcow2 snapshot `fresh-install` is taken.

The guest dir holds what ht1.sh reads, `sparky.qcow2`, `uefi-vars.fd`,
`console-passphrase`, `id_ed25519` and `vm-run-options`
(`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOSPKTEST --memory 4096`),
and `root-password`. On a failure `failed-<time>/` there keeps the logs,
screenshots, facts, `vars.fd` and the keys (mode 600), and the disk stays.

**The build** reserves `--reserve 8 12`, the rehearsal's figures: QEMU's
8 GiB, and in `TMPDIR` the stick's copy and the fake mybig512 with the ISO
(about 5 GiB); the disk is on `/bkoscratch`. The ISO is on Chopin and
Cinqcent, the rescue image (the rehearsal's) on every host. From Bigfoot, in
this worktree:

```
H=$(testvm/pick-host --reserve 13 4 --hosts cinqcent,chopin --needs rescuer-uefi --needs debs) &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/sparky-wt/ &&
  ssh "$H" 'mkdir -p /bkoscratch/sparky-wt/vms && cd ~/backotter-work &&
    WEAR_TAG=sparky:guest setsid -f ./cmp-run.sh --reserve 8 12 env TMPDIR=/mnt/bko-ram \
      ~/backotter-work/sparky-wt/testvm/make-sparky.sh sparky \
      /bkoscratch/rebuild-inputs/sparky-8.4/sparkylinux-8.4-x86_64-xfce.iso \
      ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261212.cf9c247-amd64.img \
      /bkoscratch/sparky-wt/vms/sparky \
      >/bkoscratch/sparky-wt/make-sparky.log 2>&1 </dev/null'
```

- The host is picked for the HoltTest's reservation, since the guest isn't
  copied. `TMPDIR` goes inside the reservation, because cmp-run.sh's
  `sudo -E` drops it.
- It ends with `Done: .../sparky.qcow2`, or `make-sparky:` and the log to
  read. It refuses an existing `sparky.qcow2`.
- The guest is not published and not registered. It lives only in
  `/bkoscratch/sparky-wt/vms/sparky` on that host (janitor: `*-wt`, 21 days).

## HoltTest (HoltTest1 from the -wt copy)

**PASS three times, 2026-12-14, on Chopin** (guest built there the same day,
the install 620 s; bko-holt f576a883013e, the A100 run's build):

| Run | What it covers | fsmeta | judge |
|---|---|---|---|
| `spk1` | `--key-file`, booted through the install's NVRAM entry | 0 differences, 360 from the boot stage | 0 differences of 620 fields, 8 ignored |
| `spk2` (guest dir `sparky-nonvram`) | the same disk with no NVRAM store, so no entry names it | 0, 360 | 0 of 596, 8 ignored |
| `spk3-typed` | load asks for the passphrase (no `--key-file`) | 0, 360 | 0 of 620, 8 ignored |

Records: `chopin:/bkoscratch/holttest1d/{spk1/sparky,spk2/sparky-nonvram,spk3-typed/sparky}`.
The user approved the comparison on 2026-12-14, the key slots 1 and 2
included. A PASS doesn't show these, so
they were read by hand:

- **GRUB's directory.** `spk1` ran `grub-install --bootloader-id=Sparky` (from
  the NVRAM entry), `spk2` `--bootloader-id=sparky` (from the ESP scan), not
  `debian`. In both, the ESP's files are the same set with the same contents;
  `EFI/sparky`'s files and the fallback have new times, and every file in
  `EFI/debian` keeps its own. `spk2`'s source and restored disk both booted by
  the fallback loader.
- **Key slots.** `spk3-typed`: source passphrase in slot 0 (5,295,838
  iterations) and key file in slot 1 (5,229,804); restored passphrase in slot 1
  (5,295,838) and key file in slot 2 (5,957,818), slot 0 empty. Both open the
  volume, and the restored disk's GRUB said `Slot 1 opened`
  (`spk3-typed/sparky/slots.txt`).
- **The 360 boot-stage paths:** `/boot/grub` (329), Samba's sockets in
  `private/msg.sock` (17; no archiver restores a socket), the ESP's loaders
  (7), the initrd (2), load's log and its directory (3), and the times of
  `/boot` and `/var/tmp`.

`spk3-typed` can't be done by ht1.sh alone, which always gives `--key-file`. It
was `ht1-debug.sh sparky setup 13`, `again partition`, the load typed in a tmux
terminal, then `verify`; `typed.sh` beside its records has the load command.

ht1.sh finds the guest by the link `~/backotter-work/vms/sparky`
to the built dir, as for Peppermint and TUXEDO (docs/design/tuxedo.md,
"HoltTest"): nothing published, nothing registered.

**The reservation: `--reserve 13 4`.** Measured: 9.5 GiB of RAM disk and
2.5 GiB of memory at the peak, 555 and 581 s, so `11 4` would do (ceil(1.10 x
9.5 + 0.25)). ram-size.sh has no row for the guest and would say D 6. The
estimate before the runs: Sparky has 5.7 GiB in `/`. Peppermint, the
nearest guest (Xfce on Debian, LUKS1 with `/boot` inside, 4.7 GiB backed up),
peaked at 8.3 GiB, 1.77 times that. So about 10.1 GiB here, and
ceil(1.10 x 10.1 + 0.25) = 12, and 1 for the estimate.

**bko-holt** is this branch's: the promoted one refuses `ID=sparky`.
`cinqcent:/bkoscratch/sparky-wt/holt-bin/bko-holt` is the A100 run's (36f3f859,
sha256 f576a883...), and `holt/` hasn't changed since. On another host, or
after a change, build it from the copy:

```
ssh "$H" 'mkdir -p /mnt/bko-ram/sparky-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:spk1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/sparky-holt \
    HOLT_SRC=$HOME/backotter-work/sparky-wt/holt HOLT_OUT=/bkoscratch/sparky-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/sparky-wt/holt-logs ~/backotter-work/sparky-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/sparky-holt'
```

**The run**, all four phases (`HT_PORT`: a free by-hand port from 2690 to
2699; `spk1`: the run's name):

```
ssh "$H" 'test -e ~/backotter-work/vms/sparky || ln -sn /bkoscratch/sparky-wt/vms/sparky ~/backotter-work/vms/sparky
  cd ~/backotter-work && WEAR_TAG=ht1:spk1:sparky HT_PORT=2696 HT_HOLT=/bkoscratch/sparky-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 13 4 sudo -E ~/backotter-work/sparky-wt/testvm/holttest1d/ht1.sh sparky spk1 \
    >/bkoscratch/sparky-wt/ht1-spk1.log 2>&1 </dev/null'
ssh "$H" 'tail -n 1 /bkoscratch/holttest1d/spk1/sparky/report.txt'    # once it has finished
```

Remove the `vms/sparky` link when done. The user approves `report.txt`,
`logs/fsjudge.txt` and `logs/judge.txt`. What they must show:

- **fsmeta: 0 differences.** The boot stage's rules (judge.py has none for
  Sparky) may excuse the rebuilt initrd, `/boot/grub`, the ESP's loaders
  (`EFI/sparky` and the fallback), `var/lib/initramfs-tools` and
  `var/log/bko-holt`.
- **What no rule excuses:** the initrd's mode (600), and any other mode, owner
  or missing file. `EFI/debian` should be the source's, times included, and
  there should be no new directory in `EFI`; the EFI rule would excuse both,
  so read the `boot stage` lines.
- **The boots:** source and restored disk both through
  `\EFI\Sparky\shimx64.efi`, and crypttab's key file as on the source: it
  and the passphrase each open the volume, the initramfs asked nothing.
- **The key slots**: their numbers and the key file slot's iterations may
  differ ("Known restore differences"). Whether ht1.sh's load gives
  `--key-file` or asks decides which numbers to expect. Since the keyslot
  fix (2026-12-16; not on `main` as of 2026-12-25) both are the source's on
  either path.

## Real run (the A100)

**PASS on 2026-12-14** (the user: "Yes. Use a100."), BackShot1 on a100
(internal disk `S7XMNF0Y787118`, Secure Boot off), driven from Bigfoot
(`linux-og`), the backup on Bigfoot's REST server, the keys on the rescue
stick's partition 4 (`bs1-a100`). It had a KDE Linux test install, its backup
saved. Attended, family A.

| | |
|---|---|
| Install | 5 min (the copy 150 s), `BKO-SPARKY-INSTALL-OK`, 5.7 GiB in / |
| First boot | passphrase typed at GRUB; the `Sparky` entry; `running`, no failed unit |
| Adopt | family A, the second run a no-op |
| Backup | `sparky-8.4-20261214-110145`: 172,652 files, 5.6 GiB, 2.3 GiB added; check with all data read: no error |
| Restore | 2 min, `RESULT: PASS`; the plan writes to nvme0n1 alone; rustic's diff against the target, before any boot: 0 files, directories or symlinks differ (3 FIFOs of parcellite's are listed `M`; their mode, owner and size are the source's) |
| Verify | `RESULT: PASS`: 187,458 files compared, 0 unexpected (22 missing, 29 added, 383 changed, 2 xattrs, all expected); the firmware booted the restored `\EFI\Sparky\shimx64.efi`; packages unchanged |

Binaries: bko-holt 0.2.6 from 36f3f859 (sha256 f576a883...), rustic-bko
0.12.0+backotter.8 (7098bc27...). Records on Bigfoot:
`~/backotter-work/backshot1-runs/S7XMNF0Y787118/sparky-8.4-20261214-110145`
and `~/backotter-work/sparky-a100/` (every step's log, the LUKS headers'
dumps, the ESP's sums, the restore's record).

Looked at by hand beyond `verify`:

- **The ESP is the source's byte for byte**: `EFI/Sparky`, `EFI/debian` (the
  securebootfix copy) and the fallback, after grub-install ran again.
- **The layout** (`bko-holt dump` before and after): partitions, GPT names and
  UUIDs, the LUKS UUID, cipher and digest iterations, ext4's UUID and
  features are the same. Only free space, mkfs's time, the initramfs's size
  (95,360,038 to 95,355,878 bytes) and NVRAM's numbers differ.
- **Key slots**: 0 and 1, as the source's. Slot 0 has its iterations
  (6,432,980); slot 1, the key file's, 7,653,838 for 6,553,600 ("Known
  restore differences").
- **One mode that `verify` files under /var's expected changes**:
  `/var/lib/AccountsService/users/tester`, 0644 to 0600, same time and
  content. Not the restore's: its ctime is the second accounts-daemon
  started in the restored system's first boot, and rustic's diff before
  that boot found no difference.

**The user approved this restore result on 2026-12-14**, the key file slot's
iterations included.

Not shown by this run: the no-NVRAM choice of GRUB's directory (the A100 has
a `Sparky` entry), and a restore that asks for the passphrase.

At the install's first boot the machine answered about 10 min after its
reboot, once the user had chosen the first item of GRUB's menu
(`GRUB_TIMEOUT=5`; whether the menu was waiting wasn't looked into). The
restored system answered within 3 min. Nobody reported a second passphrase
prompt at either.

### The steps

Stage the drive: `sparky-bootstrap.sh` and the ISO in
`backshot1/sparky/` on the stick's partition 4, the keys in
`backshot1/keys/` (the usual disk passphrase, `~/.ssh/backshot1/disk-passphrase`).
Then, on the stick:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/sparky/sparky-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/sparky/sparkylinux-8.4-x86_64-xfce.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

The stick needs a wired network (openssh-server). Run it apart from the ssh
session (`setsid`, log and exit status in /run). Then `reboot`, the passphrase
typed at GRUB, `wait-host`, `hold on`, `stage`, `adopt`, `phase1 --detach`,
`to-stick`, `plan`, `phase2`, `reboot`, the passphrase typed again, `hold on`
and `verify`, by hand (attended): `cycle` refuses family A.

## Open doubts (those the rehearsal didn't settle; see "Rehearsal" for the settled ones)

- **mkfs.fat's flags.** kpmcore's FAT32 create is taken as `mkfs.fat -F32
  -I -v`; whether 24.12.3 passes `-v` (or a sector or cluster size) was not
  confirmed. It changes no file a restore keeps.
- **What `apt-get remove 'live-*'` takes.** apt reads the pattern as a regex
  as well as a glob, so it may also match packages such as `liblivemedia*`
  and whatever depends on them. The script logs what goes. It does what the
  installer does either way.
- **Whether `apt install -f` in grubefiinstall and securebootinstall
  succeeds offline.** If a dependency is missing it would try the network;
  failures are only logged, as by the installer. The script then checks
  that grub-efi and efibootmgr went in.
- **shim-signed's postinst** runs grub-install itself, because `EFI/sparky`
  exists. It may fail (no cryptodisk yet) or add an extra NVRAM entry.
  Harmless, but not known.
- **Signed or unsigned GRUB.** Whether Debian's grub-install, with the
  signed packages present, installs shim plus signed GRUB (NVRAM to
  `shimx64.efi`, `cryptomount` in `EFI/Sparky/grub.cfg`, which the signed
  GRUB then reads) or a plain `grubx64.efi` (NVRAM to
  `grubx64.efi`, `cryptomount` built in). The script accepts either and
  prints which.
- **GRUB's prompt on the serial console** in the rehearsal (OVMF's console
  is carried on QEMU's serial; it worked for mocaccino's design, but is
  unproven for this one).
- **The greeter** is taken as the first `/usr/share/xgreeters/*.desktop` in
  byte order, expected `lightdm-greeter` (Debian's alternative link).
- **Autologin on** is `doAutologin`'s default; a person may untick it.
- **resolv.conf and the random seeds** are stand-ins (see the differences).
- **The `/etc/skel` copy** puts the live root's skel into the home; the live
  skel and the target's are the same files here (one squashfs), so it should
  change nothing but owners.

## Awaiting the user

### Known restore differences

These are restore output that is not the source's. They are expected
fsmeta/judge differences, the same as `docs/design/parrot.md` records for
Parrot (on branch `os/parrot`: "The known difference, pending the user's
decision"). The user approved them with the HoltTest
comparison (2026-12-14).
Load is not changed for them here.

- **Keyslot numbers, on a restore that asks for the passphrase** (no
  `--key-file`). The source has the passphrase in slot 0 and
  `/crypto_keyfile.bin` (Calamares's luksbootkeyfile) in slot 1. Load
  makes the container with a temporary key in slot 0 (`luksFormat`). The
  assemble stage adds the asked passphrase in slot 1 (`luksAddKey`, at the
  source's first slot's iterations). The boot stage adds the key file in
  slot 2, then removes the temporary key (`luksRemoveKey`, slot 0 freed).
  So the restore has slots 1 and 2. Nothing reads the numbers: GRUB and
  cryptsetup try every slot, and boot is unaffected.
- **The key file slot's PBKDF2 iterations.** They come from the rescue
  system's `luksAddKey` benchmark, not from the source's slot 1. This is
  true on both paths.
- **With `--key-file`** (BackShot1's typed passphrase, as for Parrot),
  `luksFormat` puts the passphrase in slot 0 and the boot stage the key file
  in slot 1. That layout matches the source; only the iterations above
  differ. Seen so on the A100, and approved by the user with that run's
  result (2026-12-14). The path that asks for the passphrase gave slots 1 and
  2 as described (HoltTest `spk3-typed`), approved by the user
  2026-12-14.

A possible generic fix, not made: load could pin the slots. The temporary key
would go to `--key-slot=7`, the passphrase to `--key-slot=0` and the key file
to `--key-slot=1`, so slot 7 is the one removed. That changes restore output
for every LUKS cryptodisk restore that adds a key file (Manjaro's and
Parrot's as well as Sparky's). It needs the user's approval and an
fsmeta/judge comparison.

**Update (2026-12-16): these differences are gone.** The keyslot fix made on
`os/nitrux` (`own_slots`, `key_file_keyslot_cost`) puts the temporary key in
a slot the source doesn't use (`--key-slot=2` here), the asked passphrase in
slot 0 and the key file in slot 1, the key file at the source slot's
iterations (`--pbkdf-force-iterations`). The restored slots and costs now
match the source. HoltTest1 `sj1` PASSed (fsmeta and judge 0 differences),
and the user approved the restore output on 2026-12-16
(`docs/design/nitrux.md`, "Sparky's key slots with the keyslot fix").
That fix isn't on `main` (2026-12-25; docs/design/nitrux.md, "Key-file keyslot
cost"): there the differences above still stand.

## Another system's fallback on Ubuntu's GRUB: the comparison (2026-12-14)

The user asked for the change and approved this comparison on 2026-12-14.
HoltTest1 on Chopin with guests from `testvm/make-foreign-fallback.sh`
(an Ubuntu guest whose ESP also has Debian's `EFI/debian`, and Debian's shim and
GRUB at the fallback path). OLD is e05504a1 (bko-holt 33303178e4d8), NEW is
afd4ff7e (ab156ba45e14). Ubuntu 24.04 has GRUB 2.12, 26.04 has 2.14, and both
grub-installs list `--no-extra-removable`.

| Guest | OLD: EFI/BOOT | OLD judge | NEW: EFI/BOOT | NEW judge |
|---|---|---|---|---|
| `ubuntu24-ffb-nvram` | BOOTX64, fbx64, mmx64 replaced | 8 differences | untouched | 0 of 559 |
| `ubuntu24-ffb-fallback` (no entry) | BOOTX64, mmx64 replaced, fbx64 added | 71 | untouched | 0 of 537 |
| `ubuntu26-ffb-nvram` | BOOTX64, fbx64, mmx64 replaced | 8 | untouched | 0 of 615 |
| `ubuntu26-ffb-fallback` (no entry) | BOOTX64, mmx64 replaced, fbx64 added | 71 | untouched | 0 of 594 |
| `ubuntu24-uefi` (its own fallback) | not run | | renewed, same bytes | 0 of 527 |
| `ubuntu26-uefi` (its own fallback) | not run | | renewed, same bytes | 0 of 584 |

"Untouched" is the same bytes and the same time. `EFI/debian` was untouched in
all runs, and `EFI/ubuntu` rewritten with the same bytes. fsmeta gave 0
differences in all ten, and every restored disk booted by itself. Records:
`chopin:/bkoscratch/holttest1d/gfb-{old,new}/`, with the per-file list in
`gfb-old/esp-compare.txt`; the OLD runs' disks were deleted.

Not run: Windows's loader as the fallback, arm64, a derivative (elementary,
Mint, Zorin), and `EFI/debian` picked as GRUB's directory. Unit tests cover
them.

### Started from another system's entry: the comparison (2026-12-14)

Asked for by the user, 2026-12-14, after the comparison above: the system's own
directory goes before another system's boot entry ("Another system's boot
entry", below). It changes where a restore writes GRUB, so it needs its own
fsmeta/judge comparison. **Run on Chopin, 2026-12-14;
approved by the user 2026-12-15.** HoltTest1 with guests from
`make-foreign-fallback.sh --case other` (Ubuntu started through Debian's entry,
the first of two). OLD is afd4ff7e (bko-holt ab156ba45e14), NEW 80d95f5a
(b678f24bdced).

| Guest | OLD: EFI/debian | OLD judge | NEW: EFI/debian | NEW judge |
|---|---|---|---|---|
| `ubuntu24-ffb-other` | shim, GRUB, mmx64, CSV replaced | 9 of 579 | untouched | 0 of 576 |
| `ubuntu26-ffb-other` | shim, GRUB, mmx64, CSV replaced | 9 of 635 | untouched | 0 of 632 |
| `ubuntu24-uefi` (control) | not run | | has none | 0 of 527 |
| `ubuntu26-uefi` (control) | not run | | has none | 0 of 584 |

fsmeta gave 0 differences in all six, and every restored disk booted. NEW
rewrites `EFI/ubuntu` with the same bytes. Records:
`chopin:/bkoscratch/holttest1d/god-{old,fin}/`, the per-file list in
`/bkoscratch/god-wt/esp-compare.txt`.

**The cost, booted too:** with Debian's entry first and its root's filesystem
not there (`ubuntu24-ffb-other`, its Debian stub given another UUID), the
firmware starts Debian's GRUB, which stops at `grub>`; it does not go on to
Ubuntu's entry. With Ubuntu's entry first the same disk boots. OLD would start
Ubuntu there (not booted), its GRUB being in `EFI/debian`. Load warned of
it; since 2026-12-15 (the user: "Yes, put it first") it puts this system's
entry first then ("This system's entry first", under "Another system's boot
entry" below). Its comparison follows.

### This system's entry first: the comparison (2026-12-15)

Run on Chopin, 2026-12-15; **approved by the user 2026-12-15.** OLD is
80d95f5a (bko-holt b678f24bdced), NEW 5016c1d5 (069ddeba367c). Guests from
`make-foreign-fallback.sh --case lost`: as `other`, but `EFI/debian/grub.cfg`
searches a filesystem on no disk (Debian not in the backup), BootOrder Debian,
Ubuntu, and BootNext Ubuntu, so the source started Ubuntu. HoltTest1 with
`HT_NVRAM=1` (load writes the rescuer's NVRAM), then
`holttest1d/boot-on-load-nvram.sh` booted each restored disk on the entries
load wrote, in their order.

| Guest | OLD: first entry | OLD boot | NEW: first entry | NEW boot | judge, both |
|---|---|---|---|---|---|
| `ubuntu24-ffb-lost` | debian | `grub>` | Ubuntu | `login:` | 0 of 576 |
| `ubuntu26-ffb-lost` | debian | `grub>` | Ubuntu | `login:` | 0 |

fsmeta gave 0 differences in all four. The only command that differs is the
order of the two `efibootmgr --create` steps (OLD made Ubuntu's, then
Debian's; NEW Debian's, then Ubuntu's, so Ubuntu's is first). NEW then ran
the comparison above again (`ubuntu2{4,6}-ffb-other`, `ubuntu2{4,6}-uefi`):
all PASS, 0 differences, `EFI/debian` untouched, the same per-file result.
Records: `chopin:/bkoscratch/holttest1d/god-{lost-old,lost-ff,ff}/` (the
lost runs' disks deleted), boot logs `/bkoscratch/god-wt/lost-boot*`, the
per-file list `/bkoscratch/god-wt/esp-compare-ff.txt`.

### On the A100: BackShot1, started from Debian's entry (2026-12-15)

Run from Bigfoot with bko-holt 069ddeba367c (5016c1d5), at the user's
request. KDE neon 24.04 installed on the A100, its root shrunk by 2 GiB
for an ext4 partition p3 (`debian_root`) holding a `/boot/grub/grub.cfg`
that leads to neon. `EFI/debian` holds Debian's signed shim, GRUB and
MokManager, with a `grub.cfg` stub that searches p3 by UUID. Entry
`debian` is first, and the source was started through it
(`BootCurrent` Debian's, `EFI/BOOT` a copy of neon's shim). Run
`neon-24.04-20261215-203231`.

- **Plan.** NEW: `grub-install --bootloader-id=neon --no-nvram`, with the
  note that the starting entry names `EFI/debian`, another system's
  directory, which is left as restored. The `debian` entry is still
  first: the menu was restored, so its order is kept. OLD (ab156ba45e14,
  plan only): `--bootloader-id=debian`, the bug.
- **Restore.** phase2 PASS. All 15 files on the ESP were byte for byte the
  source's. `EFI/debian` was untouched, and `EFI/neon` had the same bytes
  as before. BootOrder was `debian, neon, ...`, as on the source.
- **Boot.** The restored machine stopped at `grub>` (Debian's GRUB). The
  cause is the test setup, not this change: p3 was only mounted by hand
  at `/mnt/debian`, so BackShot1's coverage rule would back it up, and it
  wasn't in fstab. load mounts only fstab's filesystems. So it recreated
  p3 empty, with its UUID, and restored p3's files into neon's own
  `/mnt/debian` directory. The OLD plan mounts the same. After `exit` at
  `grub>`, the firmware booted neon's entry (`BootCurrent` neon's). verify
  PASS (0 unexpected). It can't see the gap: the files are at the same
  path, on another filesystem.
- **Not shown on hardware:** "this system's entry first" (the `lost` case
  above). BackShot1's coverage rule refuses a source with an unmounted
  filesystem, so Debian couldn't be left out of the backup. That case
  stays proven in QEMU only.
- **Found:** a filesystem mounted at backup time but not in fstab is
  recreated empty, and nothing says so. This is older than this change.
  Not fixed here.

Records: `bigfoot:~/backotter-work/god-a100/` (plan, plan-old, phase2,
verify, esp-before/after, restored-boot).

## Other repo changes Sparky support needs

- **bs1-adopt**: its package install goes by `apt-get`, which Sparky has; no
  change expected. Check that bs1-common's distro handling takes `ID=sparky`
  (os-release `ID_LIKE` is expected to be `debian`).
- **bko-holt: made on branch `os/sparky`** (2026-12-12, approved by the
  user; not on `main` until merged; its whole-machine HoltTest and
  fsmeta/judge comparison passed and were approved 2026-12-14):
  - `("sparky", "8", "SparkyLinux 8")` in `holt/src/osrel.rs` `SUPPORTED`,
    after Pop!_OS, so `bko-holt dump` takes `ID=sparky` at any 8.x
    (unit test `osrel::tests::sparky8`: 8.4 and 8.5 taken, 7 and 9 not,
    `ID_LIKE=debian` doesn't make it Debian's).
  - `"sparky"` in `DEBIAN_GRUB_IDS` (`holt/src/load/commands.rs`), so load
    runs `update-grub` rather than `grub-mkconfig -o /boot/grub/grub.cfg`
    (the same job) and takes grub-install as Debian's.
  - The scenario `holt/src/scenarios/sparky.rs` (`sparky_guest`, the signed
    path; `sparky_unsigned_grub`): this install in small, dumped and
    planned. It shows what was "to check once supported":
    - The LUKS1 container is made again with the source's UUID
      (`luksFormat ... --uuid=`, `luks()` in commands.rs), and the root's
      ext4 with its own (`mke2fs -U`). So the `cryptomount -u` and
      `search.fs_uuid` lines in the restored `EFI/debian/grub.cfg`
      (securebootfix's copy, which load leaves as restored) and in a
      built-in config still name the right volume. A new LUKS UUID would
      break them; that does not happen.
    - The key: as for Manjaro's cryptodisk pattern. luksFormat with a
      temporary key, then assemble asks for a new passphrase (a keyslot at
      the source's first keyslot's cost) for GRUB's prompt (`cryptodisk`:
      crypttab's key field is `/crypto_keyfile.bin`, `keyscript=/bin/cat`
      is not `decrypt_keyctl`, `GRUB_ENABLE_CRYPTODISK=y`, /boot inside).
      Under `--json` that passphrase is a `key_needed` problem until
      `--key-file` gives it. The boot stage adds the restored
      `/crypto_keyfile.bin` as a keyslot and removes the temporary key,
      before `update-initramfs -u -k all`. The slot numbers then are not
      the source's (1 and 2, not 0 and 1), nor is the key file slot's
      cost. With `--key-file` the numbers match the source's, but the
      cost still does not. See "Awaiting the user" above.
    - The initramfs: `update-initramfs` runs the restored system's hooks,
      Calamares's `encrypt_hook` in `/usr/share/initramfs-tools/hooks/`
      among them, so the new image carries `/crypto_keyfile.bin` and
      crypttab again (the file's bytes are the restored ones, which now
      have a keyslot).
    - GRUB: one `grub-install --bootloader-id=Sparky --no-nvram` (the
      bootloader id from the NVRAM entry's `\EFI\Sparky\`; on the ESP it
      writes into the install's lower-case `EFI/sparky`, since FAT ignores
      case, and the scenario's ESP has `EFI/sparky` as the install does),
      the fallback `EFI/BOOT/BOOTX64.EFI` (a copy of GRUB on the source,
      the same bytes as `EFI/sparky/grubx64.efi` and
      `EFI/debian/grubx64.efi`) renewed from it, `update-grub` with
      os-prober off, and the NVRAM entry made again for
      `\EFI\Sparky\shimx64.efi` (or `grubx64.efi`). `EFI/debian` is not
      rewritten (not needed, since the UUIDs are kept). Without an NVRAM
      entry for the disk the same holds, with
      `--bootloader-id=sparky` (next item).
  - **No NVRAM entry on the layout's disks: GRUB's directory is the
    installer's, not securebootfix's `EFI/debian`** (done; approved by the
    user 2026-12-13). With no entry naming a disk being restored,
    `bootloader_id()` (`holt/src/load/commands.rs`; the scan is
    `esp_bootloader_id()`) scans the ESP's file list, which is in
    `Sys::list`'s case-sensitive order (`EFI/boot`, `EFI/debian`,
    `EFI/sparky`). It used to take the first directory holding the GRUB
    or shim image, securebootfix's `EFI/debian`, so the plan was
    `grub-install --bootloader-id=debian --no-nvram` and the fallback
    copied from `EFI/debian/grubx64.efi`: `EFI/debian` rewritten,
    `EFI/sparky` left as restored. Now, when the scan finds several such
    directories (on the first ESP that has any; directories matched
    without case, as FAT does), the rule is the user's (2026-12-13):
    never another system's directory when the source's own is
    identifiable, even at the cost of a stale one of the source's own.
    In this order:
    1. Calamares's: the directory equal, without case, to the whole
       `GRUB_DISTRIBUTOR` mapped as Calamares's `efi_label` maps a name
       (space, `/`, `(` and `)` made `_`, `-`, `_` and `_`, char by char,
       docs/design/openmandriva.md; `calamares_efi_label()`), when the
       value has no `$` or backtick and has one of those characters in
       it. Calamares's grubcfg writes its branding name
       (`bootloaderEntryName`) as `GRUB_DISTRIBUTOR` and its bootloader
       module passes the same name through `efi_label` as
       `--bootloader-id`: pearOS NiceC0re's `'pearOS NiceC0re'` and
       `EFI/pearOS_NiceC0re` (docs/design/pearos.md). pearOS's
       os-release ID is `arch`, so beside a real Arch's `EFI/arch` step
       2 would write pearOS's GRUB into Arch's directory. The match is
       only as good as that: bootloader.conf's `efiBootloaderId`
       overrides the branding name when set (KDE neon's `neon`,
       docs/design/kde-neon.md; OpenMandriva's `OpenMandriva Lx [GRUB]`),
       and then this step misses and the next steps decide. A one-word
       value is left to step 4 (EndeavourOS's `'Arch'` names its parent,
       not its `EFI/endeavouros`). The os-release `PRETTY_NAME` is not
       matched: in the corpus, where it names a directory (pearOS's
       `pearOS NiceC0re`, EndeavourOS's `EndeavourOS`), so does
       `GRUB_DISTRIBUTOR` or the ID.
    2. The one the os-release ID names, matched without case, of all of
       them (`sparky`; a Debian's `EFI/debian` is so never passed over
       for a derivative's, such as Kali's, using Debian's signed shim,
       nor for another system's whose loader the fallback is a copy of).
    3. For steps 5 and 6 only: if the fallback `EFI/BOOT/BOOTX64.EFI` is
       a byte copy (esp_inventory's `same_as`) of the shim or GRUB in
       some of them, only those (with no NVRAM entry the fallback is
       what boots, but on a shared ESP it can be the other system's, so
       it says nothing about whose a directory is).
    4. The one `GRUB_DISTRIBUTOR`'s first word names, of all of them,
       when the value has no `$` or backtick (not `lsb_release` or
       `$(...)`): grub-install's default id, so the source's own, and
       the fallback does not hide it.
    5. A directory other than `debian` that holds the same image as
       `EFI/debian` (never reached by a source whose ID is `debian`
       while there is an `EFI/debian`: step 2 took it).
    6. The first, in the scan's case-sensitive order.
    The name is spelled as the ESP spells it (`sparky`, where Calamares
    passed `--bootloader-id=Sparky` and the NVRAM-entry path gives
    `Sparky`: on FAT the same directory). One directory, or an NVRAM
    entry, is unchanged. What it costs and what it can still get wrong:
    - A stale directory the os-release ID names beside the live one is
      taken (step 2): Arch installed with `--bootloader-id=GRUB`, its
      GRUB also copied to `EFI/BOOT` (two installs, or a copy by hand:
      upstream `--removable` writes only `EFI/BOOT`), beside a leftover
      `EFI/arch`, no NVRAM entry, the fallback a copy of `EFI/GRUB`'s
      image, gets `arch`; GRUB is
      written into `EFI/arch` and the booting fallback is not renewed
      (`fallback_is_grub_copy("arch")` is false, and it is not renewed
      from another directory's loader either: on a shared ESP it can be
      the other system's). The restored machine boots the fallback as
      restored, the source's GRUB image as it was, not the one just
      installed. Accepted by the user's rule: `EFI/GRUB` beside
      `EFI/arch` could as well be another system's. The plan says so:
      whenever, with no boot entry and without `--removable`, the
      fallback is a copy of another found directory's shim or GRUB than
      the one picked (`unrenewed_fallback()`), a note: "the booting
      fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/GRUB's loader, not
      renewed: GRUB is written to EFI/arch, and with no boot entry the
      firmware boots the fallback as restored (on a shared ESP it can be
      another system's)". With `--reformat` of the filesystem GRUB reads
      `/boot` from (fstab's `/boot`, else `/`; `reformat_reaches_grub()`)
      that old image, if it is the source's GRUB, reads only the old
      filesystem type, so the firmware would stop at `grub rescue`
      (`--reformat`'s own fallback check, `renew`, compares the fallback
      with `EFI/arch/grubx64.efi`, finds them different and copies
      nothing). That is a plan problem: "--reformat: the booting fallback
      EFI/BOOT/BOOTX64.EFI is a copy of EFI/GRUB's GRUB, not renewed;
      if it is this system's GRUB as it was, it reads /boot only as the
      old filesystem type and the firmware stops in grub rescue: give
      --removable (this system's GRUB at the fallback path, over
      EFI/GRUB's copy) or leave out --reformat". The problem only when
      the file the fallback copies there is that directory's GRUB image
      (`grubx64.efi`); a copy of its shim alone (Debian beside Zorin,
      the fallback Zorin's `shimx64.efi`) is another system's, which
      `--reformat` of this one does not break, and `--removable` would
      overwrite it: the note only. Both are uncoded (code `other` in
      `--json`), as the boot stage's other notes and problems.
    - Ubuntu's grub-install (Ubuntu, TUXEDO OS, Mint, elementary, Zorin,
      KDE neon) writes the fallback path by default: shim as
      `BOOTX64.EFI`, with `fbx64.efi` and `mmx64.efi`. **Decided (user,
      2026-12-14):** load keeps it from doing so over another system's
      fallback, with a boot entry (the usual dual boot) or without.
      `others_fallback()` says it is another's only when the dump's ESP
      inventory does: the fallback is a byte copy of no shim or GRUB in
      `EFI/<id>` or another directory by one of this system's names, and
      of an EFI binary in some other directory under `EFI/`
      (`EFI/debian`, `EFI/fedora`, `EFI/systemd`, Windows's
      `EFI/Microsoft/Boot/bootmgfw.efi`). Then the step is
      `chroot T sh -c GRUB_KEEP_FALLBACK sh grub-install ...`, which gives
      it `--no-extra-removable` when its own `--help` lists that option
      (asked at load time, as `debian_grub_removable()` does), and `EFI/BOOT`
      stays as restored. Whose grub-install it is comes from
      grub2-common's version (`grub_install_is_ubuntus()`; the os-release
      ID when the dump has none); Debian's and all others' commands are
      unchanged. The rest is as it was:
      - the system's own fallback (a copy of the shim or GRUB in
        `EFI/<id>` or a second directory by one of its names, below;
        also when another system's directory holds the same signed shim):
        plain `grub-install`, which renews it;
      - a copy of nothing found, so nobody's for certain (an old shim of
        the system's own, after an update): plain `grub-install`, which
        overwrites it, and the plan does not say so;
      - no fallback: plain `grub-install`, which writes one;
      - `--removable`: the user asked for it, `debian_grub_removable()`.

      `EFI/<id>`, where GRUB is written, can itself be the other
      system's: elementary beside Debian with no entry and Debian's
      fallback (S4 below), or TUXEDO started by Ubuntu's entry (its
      parent's, "Another system's boot entry" below). So whose the
      fallback is goes by
      `own_efi_dirs()`: `<id>` when it is one of this system's names
      (Calamares's label, the os-release ID, `GRUB_DISTRIBUTOR`'s first
      word, `ubuntu` for Mint and elementary), else the directory of one
      of those names, when the ESP has it with a shim or GRUB; else
      `<id>`. Debian's fallback is then kept there too, and Ubuntu's own
      is still renewed. **GRUB no longer goes to `EFI/debian`** when it
      was Debian's boot entry that named it and the system's own directory
      is there (2026-12-14, below). With no entry it still does, over
      Debian's loader in it, which the plan says in a note when the
      fallback is kept: that is S4, still open. The cost: a
      system in a directory of a name of its own (`--bootloader-id=foo`),
      beside another Ubuntu's `EFI/ubuntu` with another shim, has its own
      fallback taken for another's: left as restored, and the note.

      A system can also have two directories: the installer's, and the one
      grub-install makes of `GRUB_DISTRIBUTOR` when it is run without
      `--bootloader-id` (elementary's `EFI/ubuntu` and `EFI/elementary`,
      Linux Lite's `EFI/Linux_Lite` and `EFI/linux`). So a copy of the
      shim or GRUB in any directory by one of its names is not positively
      another system's: plain `grub-install`, which renews it. The cost:
      elementary, or Linux Lite (whose os-release ID is `ubuntu`), in a
      directory of its own beside a real Ubuntu whose loader is the
      fallback still overwrites it, as before; with no boot entry the
      plan says so (the note "... and is overwritten", and the
      `--reformat` problem for a GRUB copy, both as before).

      The note and the `--reformat` problem above are Debian's, word for
      word ("not renewed"), for a fallback that is kept; with a boot entry
      there is neither, and the step's own comment in the plan says what
      is kept and why. The problem is not raised where `<id>` is the
      other system's directory and the fallback a copy of its GRUB
      (elementary beside Debian, no entry): it was not before, and that
      GRUB does not read the filesystem made again; the notes say it.
      With a boot entry and `--no-nvram` a note says that no entry is
      made and the fallback is the other system's, so the firmware does
      not start this one by itself (before the change Ubuntu's loader was
      there).
      The pure-removable note below is not given for a fallback that
      Ubuntu's 2.12 or later writes (`grub_install_writes_fallback()`).
      2.12's default was seen (docs/design/tuxedo.md); 2.14's is assumed
      the same. Not covered: the restored system's own later GRUB updates,
      whose package scripts run grub-install with its default, as they did
      on the source. No dump in the corpus has another system's fallback,
      so no golden plan changed.
    - A pure-removable source: its GRUB only at the fallback path
      (`grub-install --removable`), no copy in any `EFI/<id>`, beside a
      stale directory (a leftover `EFI/arch`, the single candidate) or
      none (GRUB then goes to `EFI/debian`). `fallback_is_grub_copy()`
      is false and `renew`'s compare finds the fallback unlike the GRUB
      just written, so it is left as restored, and with `--reformat` of
      GRUB's filesystem it would stop at `grub rescue`. Not a problem
      (nothing says the fallback is this system's), but with no boot
      entry, no `--removable` and such a `--reformat`, when the fallback
      is a copy of no found directory's loader (`fallback_left_alone()`)
      and of nothing under `EFI/Microsoft` (Windows's `bootmgfw.efi`), a
      note: "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is no
      copy of EFI/arch's loader and is left as restored; if it is this
      system's GRUB it reads /boot only as the old filesystem type: give
      --removable to put this system's GRUB there".
    - Several ESPs: the candidates and the fallback come from the first
      ESP that has a directory holding the shim or GRUB image, `grub_esp`
      first; if `grub_esp` has none, another ESP's directories and
      fallback are read, while GRUB and `fallback_is_grub_copy()` work on
      `grub_esp`. Not seen in the corpus.
    - `reformat_reaches_grub()` reads only fstab (`/boot`, else `/`, and
      each `--reformat` mount point, by `resolves_to`). Where fstab does
      not list or resolve one of them (a systemd-gpt-auto root, no
      `resolves_to`), any `--reformat` is taken to reach GRUB's
      filesystem, so there the problem fires on every `--reformat` when
      the note applies.
    - A source whose directory neither Calamares's `GRUB_DISTRIBUTOR`,
      its ID nor `GRUB_DISTRIBUTOR`'s first word names, on an ESP shared
      with another system that has a shim or GRUB: steps 5 and 6 guess,
      and can take the other's directory. Step 5 can take Kali's
      `EFI/kali` (Debian's signed shim) for a Debian derivative whose ID
      is not `debian` but whose directory is `EFI/debian`. Nothing on
      the ESP's file list says whose those directories are (only
      `EFI/debian/grub.cfg` is read, and it is not consulted here). (RHEL,
      Fedora and openSUSE never get here: their `/boot/grub2` arm only
      remakes grub.cfg.)
    - **Open, for the user (the `--reformat` problem's false
      positive):** even a fallback that is a copy of another directory's
      GRUB can be another system's: pearOS (its own `EFI/pearOS_NiceC0re`,
      no NVRAM entry) beside a real Arch whose `--removable`-style GRUB
      copy is the fallback (`EFI/BOOT/BOOTX64.EFI` same as
      `EFI/arch/grubx64.efi`). Then `--reformat` of pearOS's root is
      refused although the fallback is Arch's and pearOS's reformat does
      not touch it; the only ways on are `--removable` (which overwrites
      Arch's fallback with pearOS's GRUB) or leaving out `--reformat`.
      A flag to override the problem (say, "the fallback is not mine")
      is the user's call; not done.
    - **Another system's boot entry (done 2026-12-14, asked for by the
      user; compared 2026-12-14 and 2026-12-15, approved by the user 2026-12-15).** `bootloader_id()` takes the
      entry that started the source, then `BootOrder`. When Ubuntu was
      started from Debian's GRUB menu that is `\EFI\debian\shimx64.efi`,
      and load wrote Ubuntu's GRUB over Debian's. Now the generic GRUB
      step, of every distribution, passes over the entry's directory D for
      this system's own O when all of these hold:
      1. D is none of this system's names (`own_efi_dirs()`: Calamares's
         label, the os-release ID, `GRUB_DISTRIBUTOR`'s first word,
         `ubuntu` for Mint and elementary).
      2. O, a directory by one of those names, is on GRUB's ESP with a shim
         or GRUB in it. It is spelled as the ESP spells it. Of several, the
         one another boot entry names comes first, then the names' order.
      3. D is a name that an installer gives its own system
         (`others_vendor_dir()`: an os-release ID of `osrel::SUPPORTED`
         except `aurora`, whose loader is in `EFI/fedora`,
         or `microsoft`, `opensuse`, `redhat`), and not the directory of
         this system's parent distribution.

      Otherwise the entry's directory stands, as before:
      - A neutral or chosen name: Arch in its live `EFI/GRUB` beside a
        stale `EFI/arch` keeps `GRUB`. So do `EFI/MX` and `EFI/antiX`,
        whose systems have the os-release ID `debian`.
      - The parent's: `ubuntu` for a system with Ubuntu's GRUB, `debian`
        for one with Debian's (Kali, Devuan, Mint's Debian edition),
        `arch` for Artix, CachyOS, EndeavourOS, Garuda, Manjaro and
        BigLinux, and `manjaro` for BigLinux. **Ambiguous, and the old
        behaviour kept:** the dump can't tell a derivative that lives in
        its parent's directory, beside a stale one by its own name, from a
        real dual boot with the parent. A wrong switch would leave the
        loader that starts the machine unrenewed; a wrong stay overwrites
        the parent's loader, as it always did. So TUXEDO, Zorin or neon
        started by a real Ubuntu's entry still writes its GRUB into
        `EFI/ubuntu`.
      - Sparky started by an entry for `EFI/debian` is that case too. It
        can be securebootfix's copy of `EFI/sparky`, so GRUB goes to
        `EFI/debian`, as before.

      The plan has a note when an entry is passed over: where GRUB goes,
      whether D's entry started the source or is only the first that names
      a directory, and that D's loader is left as restored (when the ESP has
      one). When no entry in `BootOrder` names O (those outside it are not
      made again), it says to make one, and which ways are known to start
      this system without it: the entry that started the source, made again
      (not with `--reformat` of GRUB's filesystem, and another system's not
      with any `--reformat`), and the fallback where load writes it (Ubuntu's grub-install from 2.12 by default, a copy of
      O's GRUB, `--removable`). No entry is added: the source's are made
      again as before, D's included, in their order. With such a
      `--reformat`, and another system's menu having started the source, the
      note also says that its loader and menu were made for the old type (a
      note, not a problem: D is another system's by its name).

      What an entry starts is asked of one function, `loader_of()`, by the
      entry's partition and path:
      - This system's: O on GRUB's ESP, and the fallback there when load
        writes it; elsewhere, a file in a directory by one of its names, on
        the list of that entry's own ESP.
      - Another system's: a file there in a directory by rule 3's names.
      - A file in `EFI/BOOT` is its byte copies' directory's, when they are
        all of one.
      - Not known: the rest (no list, a copy of nothing or of two systems'
        loaders, a name that is nobody's for certain).
      - Nothing: a file under `EFI/` that the ESP's list doesn't have. The
        next entry counts. And every entry, while a disk that holds
        something has no target: that plan is refused, and what it would
        restore isn't known, so it says nothing of a menu that isn't
        restored.

      "As the source did" is said only when that entry starts this system's
      loader, or another's whose menu is restored and no filesystem is
      reformatted (any `--reformat` may be of the one its menu is on).
      Peppermint's refusal when another's entry ranks first
      (`peppermint_grub()`) and NixOS's and Guix's GRUB still go by
      `bootloader_id()`, which is unchanged.

      **The cost:** with D's entry first, D's loader starts first on the
      restored machine. If D's system was mounted nowhere on the source
      (the usual dual boot), its root is not in the backup and load makes
      it empty: D's GRUB finds no `grub.cfg` and stops at its prompt, and
      the firmware does not go on to O's entry, since a loader did start
      (booted on Chopin, `ubuntu24-ffb-other` with its Debian stub given
      another UUID, 2026-12-14). Before this change Ubuntu's GRUB was in
      D's place, and started. Load warned of it until 2026-12-15; now it
      puts this system's entry first (next item).

    - **This system's entry first (done 2026-12-15, the user's decision:
      "Yes, put it first"; compared 2026-12-15, approved by the user 2026-12-15).** In the
      generic GRUB step on UEFI, of every distribution, whether or not an
      entry was passed over above (Ubuntu started by its own entry from the
      firmware's menu, Debian's still first in `BootOrder`, is the same
      case), `put_own_first()` looks at the first entry in `BootOrder` that
      starts anything (`loader_of()`, as above; an entry whose file isn't
      there is skipped, as the firmware does). When that is another
      system's loader whose menu or system is not in the backup
      (`menu_not_restored()`: the filesystem `EFI/debian/grub.cfg` searches
      for, where the dump has it, is made empty or not made at all), this
      system's own entry is made first. Not on a "may": for any other
      loader (Windows Boot Manager, a third GRUB), or Debian's with no
      grub.cfg in the dump, any filesystem made empty "may have been" its,
      even an unrelated data partition while that system is restored; then
      the source's order is kept and, where an entry was passed over, the
      old WARNING and its advice stay (review of 4c0d96e9; test
      `a_may_keeps_the_sources_order`). Otherwise:
      - the source's first entry that starts this system's loader
        (`Loader::Own`: its directory, by one of its names, or the
        fallback where load writes it), in `BootOrder`, else one outside
        it, made again with its label and optional data;
      - else a new one, for `EFI/<id>`'s loader (where GRUB is written):
        its shim when the ESP has one there, else GRUB, on GRUB's ESP,
        labelled `<id>`, as grub-install labels its own.
      `efi_entries()` makes it last, so it is first; the source's others
      are made again after it, in their order, D's included, and D's files
      are left as restored. The step's comment in the plan says why. The
      plan's note is no longer a WARNING but says what was done: "EFI/debian's
      loader is the first in the source's boot order that starts anything,
      by the entry for ..., and its menu was on ...: it can stop there with
      nothing to start, and not go on to this system's, so this system's
      entry for ... is made first, the source's others after it in their
      order, EFI/debian's files left as they are". The passed-over note
      then leaves out "no entry for EFI/<own>, and none is made".
      With `--no-nvram` nothing is made: the note says what load would
      make first and how (`efibootmgr --bootorder` for an entry the source
      has, or the `efibootmgr --create --disk ... --part ... --label ...
      --loader ...` that makes the new one, which goes first).
      Nothing changes when the first entry's loader is this system's or
      isn't known (the note above for a passed-over entry says that, as
      before), when D's menu is restored, or while a disk that holds
      something has no target (`loader_of()` is then None). With GRUB's
      ESP no partition of the layout's disks (an md array), no new entry
      can be made: the plan keeps the old WARNING and its advice. Not
      covered by a test: that md case. The other loaders' arms
      (systemd-boot, the store layouts, Peppermint, NixOS, Guix) keep the
      source's order. **The comparison** (HoltTest1 with
      `make-foreign-fallback.sh --case other` and its Debian stub given
      another UUID, then a boot): run 2026-12-15, above. No golden plan
      changed: no corpus dump has another system's entry first.

      With `--removable` and a grub-install that isn't Debian's, the copy
      to the fallback path takes O's shim only if the ESP has one:
      `via_shim` says how the source was started, which here was D's shim.

      What it can still get wrong: a system with the ID `debian` in a
      directory by none of its names (MX), started by Ubuntu's entry beside
      a real Debian, gets `EFI/debian` (before, `EFI/ubuntu`).

      Tests: `grub_passes_over_an_entry_that_is_anothers` (the table of
      systems and directories), `a_passed_over_entry_is_made_again`,
      `a_passed_over_entry_and_what_starts_this_system`,
      `a_passed_over_entry_that_did_not_start_the_source`,
      `an_entry_whose_menu_isnt_restored_comes_after_this_systems`,
      `a_menu_that_may_be_lost_is_a_warning`,
      `the_sources_order_stays_when_no_menu_is_lost`,
      `a_passed_over_entry_and_a_fallback_left_as_restored` (one ESP and
      two), `a_passed_over_entry_with_a_disk_not_mapped`,
      `a_passed_over_entry_and_a_reformat_elsewhere`,
      `own_entry_first_where_anothers_has_nothing_to_start` (this system's
      entry first: started by its own entry, one outside `BootOrder`, a new
      one for GRUB with no shim, `--no-nvram`, a restored menu and an
      unknown first loader left alone),
      `ubuntu_started_from_debians_menu_keeps_debians_fallback` (which
      pinned `EFI/debian` before)
      (`holt/src/load/commands/tests/efistart.rs`),
      `removable_copies_what_the_own_directory_has`
      (`holt/src/load/commands/tests/grub.rs`), and the scenarios `tuxedo_started_from_another_systems_entry`
      and `sparky_started_from_another_directory`, and for this system's
      entry first `tuxedo_first_where_debians_entry_has_nothing_to_start`
      (`holt/src/scenarios/tuxedo.rs`: TUXEDO started by its own entry,
      Debian's first, Debian's root on a disk not dumped). No golden plan
      changed.
    - **Open, for the user (S4, not done):** with no boot entry, an Ubuntu
      derivative in `EFI/ubuntu` (Linux Mint: ID `linuxmint`,
      `GRUB_DISTRIBUTOR` by
      `lsb_release`; elementary OS: ID `elementary`, `lsb_release -d`)
      beside Debian's `EFI/debian`, different images, the fallback a
      copy of neither, gets `debian` (step 6, the first): Mint's GRUB
      written into Debian's directory. With the fallback a copy of
      Mint's shim, step 3 gives `ubuntu`. Two candidate signals: (a)
      record the os-release `ID_LIKE` in the dump (`ubuntu debian` for
      Mint; the dump does not record it today, so it would need a dump
      change) and match it, the first word first, as the ID is; or (b)
      prefer `EFI/ubuntu` when the source's GRUB package version
      contains `ubuntu` (Ubuntu's builds carry it, Debian's do not).
      The change of 2026-12-14 above is for a boot entry only: step 6 and
      this case are not changed. (With Debian's entry and `EFI/ubuntu`
      there, Mint's GRUB now goes to `EFI/ubuntu`.)
    Tests: the scenarios `sparky_no_nvram` (no longer ignored),
    `sparky_no_nvram_unnamed_dir` (step 5 on the dump's own `same_as`:
    `GRUB_DISTRIBUTOR` by `lsb_release`, the installer's directory
    `EFI/sparkylinux`) and `sparky_no_nvram_debian_only`
    (`holt/src/scenarios/sparky.rs`), and the unit
    tests from `sparkys_directory_is_its_ids` on
    (`holt/src/load/commands/tests/efidirs.rs`: each step pinned, pearOS beside
    `EFI/arch`, `efi_label`'s char-by-char mapping, Mint's `EFI/ubuntu`
    with and without the fallback copy, the note, the `--reformat`
    problem for a GRUB copy and not for a shim copy, a boot entry
    silencing both, an unresolved root, and the pure-removable note,
    silent for Windows's fallback; the scenarios assert no fallback
    note on the real dumps). It changes restore output
    for a source with no NVRAM entry and several ESP directories holding
    its loader, so it needed an fsmeta/judge comparison: HoltTest
    `spk2`, PASS, approved by the user 2026-12-14.
- **testvm/janitor-rules.tsv**: done: `/mnt/bko-ram/sparky-wt` (listed only);
  DISK_DIR's NVMe image is under `/bkoscratch/*-wt`.
- **testvm/realworld/backshot1 README and docs/design/bs1-all.md**: a row
  for SparkyLinux (attended, family A) once the real run is done.
- **The farm guest**: `testvm/make-sparky.sh` ("The farm guest (sparky)").
  Publishing and registering it is the main machine's (the list in
  docs/design/tuxedo.md, "What only the main machine can do").
  **Registered on main 2026-12-23**, held (holds.json): classes.json (family
  Obscure, the UEFI list), holt/spec.json, guest/spec.json (established
  false), estimates.tsv (holt from spk1's 581 s, guest as peppermint's),
  holttest1all.batch, rebuild-one.sh's recipe, rescuegrind/img-wide.tsv.
  Not yet: ram-sizes.tsv's row (D 11, M 4, from the 9.5 GiB peak) and the
  holttest1d README's 1Obscure row, as testvm/holttest1d/ was another
  session's that day; the vm-store publish through Chopin, before the
  janitor's `*-wt` rule prunes chopin's `/bkoscratch/sparky-wt` (21 days,
  about 2027-01-04); then the first HoltTest2 and its corpus dump.
