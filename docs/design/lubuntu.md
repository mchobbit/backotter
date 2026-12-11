# Lubuntu 26.04.1 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/lubuntu-bootstrap.sh` installs Lubuntu 26.04.1
LTS ("Resolute Raccoon", release 20260826) on the A100 from the rescue
stick. It lays out the disk the way Lubuntu's own installer does when a
person picks "Erase disk" and "Encrypt system" and keeps the default file
system, ext4, with Secure Boot off. The installer is Calamares
3.3.14-0ubuntu25 with kpmcore 25.12.3 (the same packages as Kubuntu's) and
calamares-settings-lubuntu 1:26.04.12. The result is a stock installer-made
system for BackShot1. bs1-adopt adds family S's unlock afterwards.
`lubuntu-bootstrap-qemu.sh` rehearses the install and BackShot1's adopt and
unlock in QEMU. Unit tests are in
`testvm/test2/tests/test_lubuntu_bootstrap.py`.

**Status: the QEMU rehearsal passed on 2026-12-11 (all four boots, below).
No real run on the A100 has happened yet.**

The script follows `kubuntu-bootstrap.sh` (docs/design/kubuntu.md) and keeps
its disk-serial checks, its KEYS_DIR contract and its BackShot1 additions.

## What was verified from the ISO

ISO: `lubuntu-26.04.1-desktop-amd64.iso`, 3927552000 bytes, sha256
`a8038585420f2270845549c6f493e0ec98e68d4b2c49571cbe500a4b5fab3062`. Its
signature was checked with key 843938DF228D22F7B3742BC0D94AA3F0EFE21092.
It is in `/bkoscratch/rebuild-inputs/lubuntu2604/` on Czerny. These sources
were read:

- `/etc/calamares/settings.conf` and all of `modules/*.conf`. The configs
  are searched only where `modules-search: [ local ]` says. No `dracut.conf`
  or `keyboard.conf` exists, so those modules run on their defaults.
- The Python modules in `/usr/lib/x86_64-linux-gnu/calamares/modules`, and
  automirror in `/usr/lib/calamares/modules`. automirror is only in the live
  layer.
- The C++ modules, read by their strings and their disassembly: partition
  (with kpmcore), keyboard and dracutlukscfg.
- `fixconkeys-part1` and `-part2`, `calamares-logs-helper`, and the branding
  (`branding/lubuntu/branding.desc`).
- The target's dracut 110: `dracut.sh`, `01-debian.conf`, and the modules
  70crypt, 71systemd-cryptsetup and 77dracut-systemd.
- The package lists of the layers, and the control fields of the ISO
  pool's boot packages.

Findings that shape the script:

- **Three stacked layers.** casper holds `minimal.squashfs`,
  `minimal.standard.squashfs` and `minimal.standard.live.squashfs`. There is
  no `filesystem.squashfs`.
  - The live session is all three layers. The target is the first two:
    pkgselect's "Normal Installation" is the default and sets
    `unpack_regular`, because `stacked_squashfs.flag` exists.
  - unpackfs runs one `rsync -aHAXSr --filter=-x trusted.overlay.*` per
    layer, with mount.conf's extraMounts excluded.
  - minimal.standard carries 12 overlay whiteouts: character devices 0:0
    over `/var/lib/swcatalog/yaml/*.yml.gz`. The installer's rsync copies
    them as devices, and so does the script.
- **The target is a dracut system.** It has dracut 110, systemd-cryptsetup,
  Plymouth, grub-pc and sddm. initramfs-tools, cryptsetup-initramfs,
  Calamares and casper are only in the live layer.
  - `/usr/sbin/update-initramfs` is dracut's wrapper.
  - `01-debian.conf` sets `initrdname="initrd.img-${kernel}"`.
  - Nothing sets `hostonly`, so dracut defaults to host-only.
- **The exec sequence:** partition, mount, unpackfs, machineid, fstab,
  locale, keyboard, localecfg, luksbootkeyfile, users, displaymanager,
  networkcfg, hwclock, kerncopy, automirror, fixconkeys part 1 and 2,
  dracutlukscfg, dracut, LP#1829805, add386arch, before_bootloader, grubcfg,
  bootloader, packages, pkgselect (both), rmcdrom, logs, umount. The unit
  tests check that the script keeps this order.

## The disk and the installed system

| Partition | Start | Size | Format | Name and label | Mounted at |
|---|---|---|---|---|---|
| p1 | 2 MiB | 300 MiB (Calamares's built-in ESP size) | `mkfs.fat -F32 -I` | none | /boot/efi |
| p2 | after p1 | 4 GiB | ext4 (`mkfs.ext4 -qF`, `e2label`) | `lubuntu_boot`, not encrypted | /boot |
| p3 | after p2 | the rest | LUKS2 holding ext4 | GPT name `lubuntu_2604`; ext4 label `lubuntu_2604` | / |

- **LUKS2:** `cryptsetup --use-random --key-size 512 --hash sha512
  --batch-mode --force-password --type luks2 luksFormat`. The PBKDF is
  cryptsetup's default, argon2id. The volume is opened as
  `luks-<LUKS UUID>`. kpmcore puts the label on the ext4 inside it, not on
  the LUKS header.
- **The root file system:** the layout's "unknown" file system is
  `defaultFileSystemType`, ext4. It is made with `mkfs.ext4 -qF`.
- **Swap:** `initialSwapChoice: file`. The swap is `/swapfile` on the root:
  512 MiB of written zeros, mode 600, mkswap, and no chattr (that is only
  for btrfs).
- **Mount options:** the mount module has the same NVMe slip as in Kubuntu.
  It reads `/sys/block/nvme0n1p` and takes the disk for a hard disk, so on
  the A100 `/` and `/boot` get `defaults` (no `discard`). The ESP gets
  `defaults`. The fstab module reads the disk right, so it adds `/tmp` as a
  tmpfs. The root's check field is 1; /boot's and the ESP's are 2.
- **crypttab:** `luks-<UUID> UUID=<UUID> none `, with an empty options
  field. There is no `/crypto_keyfile.bin`: luksbootkeyfile skips it because
  /boot is not encrypted.
- **dracutlukscfg** writes `/etc/dracut.conf.d/calamares-luks.conf`: its
  header and `install_items+=" /etc/crypttab "`. There is no key-file line
  and no swap line.
- **dracut:** the module runs `dracut -f` in the target. In a chroot dracut
  takes the newest kernel in `/lib/modules`, 7.0.0-30-generic. It writes
  `/boot/initrd.img-7.0.0-30-generic`, host-only, with systemd,
  systemd-cryptsetup and the root's crypttab line in it. The image's
  `/boot` had no initrd before this.
- **Keyboard (US, pc105).** The module writes three files in this order:
  1. `vconsole.conf`. It is the image's link to `default/keyboard`, so the
     `KEYMAP=us` line is written through into that file.
  2. `/etc/X11/xorg.conf.d/00-keyboard.conf`, with XkbLayout `us`,
     XkbVariant empty and no XkbModel line.
  3. `/etc/default/keyboard`, written whole. It comes out byte for byte the
     image's file again.
- **grubcfg:** `GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=<UUID>
  splash'`. dracut is in the target, so this is the systemd form.
  `GRUB_DISTRIBUTOR='Ubuntu'` comes from the branding's
  `bootloaderEntryName`, which is not Lubuntu. No `GRUB_SAVEDEFAULT` and no
  `GRUB_ENABLE_CRYPTODISK` are written.
- **before_bootloader** installs grub-efi-amd64-signed 1.215+2.14-2ubuntu1
  and shim-signed 1.59+15.8-0ubuntu2 from the ISO's pool. This is unlike
  Kubuntu, where they were already in the image. apt also pulls in
  grub-efi-amd64-bin, grub-efi-amd64-unsigned and efibootmgr. The target's
  grub-pc satisfies `grub-efi-amd64 | grub-pc`. The packages' postinsts run
  in the chroot exactly as they do under the installer.
- **Boot loader:** `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=ubuntu --force`, then debconf's
  `grub-efi/install_devices`, then installEFIFallback (GRUB as
  `EFI/BOOT/BOOTX64.EFI`), then `grub-mkconfig`.
- **Other modules:**
  - users: as in Kubuntu (tester, the same groups, root locked).
  - displaymanager: `/etc/sddm.conf` with `[Autologin]` and
    `Session=Lubuntu`.
  - networkcfg: writes its renderer file over the image's
    `01-network-manager-all.yaml`, including its two comment lines.
  - automirror: the Lubuntu template, codename resolute,
    archive.ubuntu.com. It removes `sources.list`.
  - packages: only `apt-get update`. Its only operations are the `$LOCALE`
    packages, which are dropped for "en". Nothing is removed.
  - rmcdrom and logs, as in Kubuntu.

**BackShot1 additions** (as in Kubuntu): openssh-server from the archive,
root login by key only, the fixed host key, ssh and avahi enabled, and
tester's password in `/root/tester-password`.

## Where the script is not the installer

- **os-prober** is off while the script builds: a build-time grub.d drop-in,
  removed afterwards. It also covers the update-grub that the new boot
  packages' postinsts run.
- **fixconkeys:** part 1 reads the live X session's layout and copies part 2
  into the target. Part 2 runs `loadkeys` (skipped: it only changes the
  running console), then `setupcon --save-only`, then removes itself. The
  script runs only `setupcon --save-only`. It first checks that the live
  part 2 is the three-line script it stands in for.
- **Live-session inputs are stood in for:**
  - The keyboard (pc105, us) is what the live X session reports by default.
  - The mirror has no country subdomain, as for the A100's country.
  - The session logs in `/var/log/installer` are stub notes.
- **pkgselect's buttons** are all left off.
- **Choices a person makes in the installer:** time zone Europe/Paris
  (locale.conf's GeoIP default is America/New_York). The locale page's two
  settings are left at their defaults: LANG en_US.UTF-8 (the English UI)
  and every `LC_*` fr_FR.UTF-8. Calamares takes the "numbers and dates"
  locale from the zone's country (`fromLanguageAndLocation`: there is no
  en_FR in SUPPORTED, so its country table's FR to fr gives fr_FR.UTF-8).
  So locale.conf and `/etc/default/locale` hold LANG=en_US.UTF-8 and nine
  `LC_*=fr_FR.UTF-8`, and locale.gen's Calamares block enables
  en_US.UTF-8 and fr_FR.UTF-8 (in the file's order); both are built by
  locale-gen. The packages module is unchanged: its `$LOCALE` is LANG's
  "en". The script stops if the image's SUPPORTED loses fr_FR.UTF-8 or
  gains an en_FR.
- **The passphrase** is BackShot1's `keys/disk-passphrase`. It is read only
  by cryptsetup, on its stdin.

## BackShot1's unlock: family S

bs1-luks detects family S, and it needs no change.

- **Generator:** `lk_generator` checks `dracut` before `update-initramfs`,
  so it says dracut.
- **Family:** `lk_dracut_systemd` finds `systemd` in `lsinitrd -m` of
  `/boot/initrd.img-$(uname -r)`, so the family is S.
- **Command line:** it has only `rd.luks.uuid=`, which doesn't override
  crypttab, so bs1-adopt does not fall back to attended.
- **crypttab after adopt:** the line becomes
  `luks-<UUID>	UUID=<UUID>	/backshot1/keys/disk-passphrase:LABEL=mybig512	keyfile-timeout=30s`
  (tab-separated). The installer's file is kept for `--luks-off`.
- **dracut drop-in:** `/etc/dracut.conf.d/90-backshot1.conf` adds the USB
  drivers and `filesystems+=" xfs "`. Calamares's install_items line is
  already in `calamares-luks.conf`, so the crypttab goes into the image even
  if dracut were not host-only.
- **Remake:** `lk_remake` runs `dracut --force --kver K`, which writes
  `/boot/initrd.img-K`.

`test_lubuntu_bootstrap.py`'s AdoptFamilyS runs adopt, a second adopt and
`--luks-off` on the installer's exact crypttab in a fake root. It needs bash
4 or later, so it is skipped on the Mac's bash 3.2. Run it on a Linux host.

## Rehearsal (QEMU, on a KVM host): passed 2026-12-11

```
testvm/realworld/lubuntu-bootstrap-qemu.sh TEST_IMG \
    /bkoscratch/rebuild-inputs/lubuntu2604/lubuntu-26.04.1-desktop-amd64.iso WORK_DIR [PORT]
```

The setup is Kubuntu's: an 8 GiB guest, a 40 GiB NVMe disk (serial
BKOLUBTEST, host name lubtest), and OVMF with Secure Boot supported but off.
The drive is a fake mybig512, staged over SSH: the script and the ISO in
`backshot1/lubuntu/`, the keys in `backshot1/keys/`. The default port is
2999. The ISO is on Czerny; copy it to the KVM host that runs the
rehearsal, or run the rehearsal there. There are four boots:

1. **rescue.** The install, then the teardown checks.
2. **lubuntu.** The disk and the drive, from NVRAM, the passphrase typed
   through the QEMU monitor. These checks run:
   - layout: ext4 / on `luks-<UUID>`, /boot, ESP, /tmp, `/swapfile` in use
   - fstab options and crypttab
   - `calamares-luks.conf`, and the running initrd is dracut's
   - GRUB: `rd.luks.uuid=`, `GRUB_DISTRIBUTOR='Ubuntu'`
   - the ESP, and the signed boot packages installed
   - automirror's sources, the X11 keyboard file, `Session=Lubuntu`
   - the user tester, and no passphrase leaks

   Then bs1-adopt runs twice. The first run must give the family S record,
   the crypttab line above, the drop-in with xfs, and a remade initrd whose
   crypttab has the key spec. The second run must change nothing.
3. **lubuntu-drive.** Nothing typed. `bs1-verify --unlock` must say
   `UNLOCK=drive`.
4. **lubuntu-nodrive.** The disk alone. The passphrase is typed after
   keyfile-timeout's 30 s, and `bs1-verify --unlock` must say it was typed.

### Result, 2026-12-11: PASS

The first run passed with no change to any script. It ran on Czerny under
`cmp-run.sh --reserve 9 10`, with WORK_DIR in `/mnt/bko-ram` and
`DISK_DIR` on `/bkoscratch`, from a copy of og1/20261208 at a92764c5. The
rescue image was `backotter-live-linux-dev.20261209.f5c0310-amd64.img`
(make-img.sh --test).

- **rescue:** lubuntu-bootstrap.sh exited 0 after 298 s. All the teardown
  checks passed.
- **lubuntu:** the firmware booted Boot0002 (`\EFI\ubuntu\shimx64.efi`), the
  passphrase was typed, and no unit failed. The layout, fstab, crypttab,
  dracut, GRUB, ESP, package and user checks passed. The first bs1-adopt
  wrote `family=S generator=dracut ... label=mybig512
  path=/backshot1/keys/disk-passphrase fstype=xfs`. crypttab's one line got
  the drive's key and `keyfile-timeout=30s`. The remade initrd has xfs and
  the key spec. The second bs1-adopt changed nothing and remade nothing.
- **lubuntu-drive:** nothing was typed. `UNLOCK=drive`.
- **lubuntu-nodrive:** root's SSH answered 71 s after power-on, with the
  passphrase typed. `UNLOCK=attended`. The passphrase is in no file of
  /etc, /root, /var/log or /boot.

The postinst open point: the install log shows a single `grub-install`
(`Installing for x86_64-efi platform. Installation finished. No error
reported.`), just after shim-signed's setup. The debconf answer
`grub-efi/install_devices` names the NVMe ESP.

## Real run (the A100): not run yet

Put `lubuntu-bootstrap.sh` and the ISO in `backshot1/lubuntu/` on mybig512,
beside the existing `keys/` (with `disk-passphrase`). Boot the A100 from the
rescue system (one BackOtter disk plugged in) and run, as root:

```
mkdir -p /mnt/bs1-backup && mount LABEL=mybig512 /mnt/bs1-backup   # thinkpad.conf's BACKUP_LABEL
bash /mnt/bs1-backup/backshot1/lubuntu/lubuntu-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/lubuntu/lubuntu-26.04.1-desktop-amd64.iso \
    /mnt/bs1-backup/backshot1/keys thinkpad
```

It ends with `BKO-LUBUNTU-INSTALL-OK`. The first boot asks for the
passphrase on the screen. Then:

1. Run `backshot1 stage` and BackShot1's adopt step. It is family S: the
   key comes from the drive through crypttab.
2. Reboot once with the drive plugged in and nothing typed.
3. Run the cycle, as for the other Ubuntu-family runs
   (testvm/realworld/backshot1/README.md).

## Open points

- **Postinsts:** the boot packages' postinsts (grub-efi-amd64-signed,
  shim-signed) may run grub-install or update-grub on their own before the
  bootloader module does. This happens under the installer too, but its
  exact output is unseen until the rehearsal.
- **Two things kubuntu-bootstrap.sh may not model,** noticed here and left
  alone:
  - the keyboard module's vconsole.conf write-through and
    `00-keyboard.conf`;
  - networkcfg's two comment lines.

  The Calamares packages are the same, so the Kubuntu installer probably
  writes both.
