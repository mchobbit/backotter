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

**Status: the QEMU rehearsal passed on 2026-12-11 (all four boots, below),
and again on 2026-12-21 on Chopin after the merge of origin/main (rehearsal
2: 54 ok, 0 FAIL; logs in `chopin:/bkoscratch/lubuntu-wt/reh2-logs`). The
farm guest lubuntu2604 was built on 2026-12-13 (`testvm/make-lubuntu.sh`,
below), and HoltTest1 lub1 passed on Chopin, with fsmeta differences from
the boot stage only; the user approved that result on 2026-12-13.
BackShot1 on the a100 passed on 2026-12-21, all three halves (install, R
and B; "Real run on the a100", below).**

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
- **crypttab after adopt:** on the a100 the line becomes
  `luks-<UUID>	UUID=<UUID>	/backshot1/keys/disk-passphrase:LABEL=bs1-a100	keyfile-timeout=30s`
  (tab-separated; the label is the testbed's drive, a100.conf's
  BACKUP_LABEL). The installer's file is kept for `--luks-off`.
- **dracut drop-in:** `/etc/dracut.conf.d/90-backshot1.conf` adds the USB
  drivers and `filesystems+=" FS "`, FS being the drive's own file system:
  ext4 on the a100's bs1-a100, xfs only in the rehearsal, whose fake
  mybig512 is XFS. Calamares's install_items line is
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
   the crypttab line above (with the fake drive's `LABEL=mybig512`), the
   drop-in with xfs (that drive's file system), and a remade initrd whose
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

### Rehearsal 2, 2026-12-21: PASS

Run again on Chopin before the a100 run, from the `-wt` copy of os/lubuntu
after its merge of origin/main: all four boots passed, 54 checks ok and 0
FAIL. The logs are in `chopin:/bkoscratch/lubuntu-wt/reh2-logs`. The drive
was still the fake XFS mybig512.

## The farm guest (lubuntu2604)

`testvm/make-lubuntu.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm
guest lubuntu2604 for HoltTest1, as `make-kubuntu.sh` builds kubuntu2604
(docs/design/kubuntu.md). It runs the rehearsal above in its guest mode:
`LUBUNTU_GUEST=NAME` and `LUBUNTU_GUEST_SETUP=FILE` (the farm's setup
script). A rehearsal never sets them, and its QEMU line, checks and boots
are unchanged. rebuild-one.sh has its recipe (`--reserve 10 10`; the ISO in
`/bkoscratch/rebuild-inputs/lubuntu2604`, the rescue image in
`/bkoscratch/rebuild-inputs/lubuntu2604-rescue/rescue-test.img`), as for
kubuntu2604 and pearos2611.

- **The install** goes onto a 32 GiB virtio disk (vda, serial BKOLUBTEST)
  with OVMF without Secure Boot (vm-run `--no-secure-boot`'s firmware), and
  the host name NAME. The rescue boot and its checks are the rehearsal's.
- **Its first boot** is the disk alone, from NVRAM, the passphrase typed
  behind Plymouth as in the rehearsal. It keeps the rescue boot's variable
  store, as kubuntu2604's build did: grub-install's efibootmgr puts the
  ubuntu entry first in BootOrder, so OVMF's shell (this firmware has one)
  comes after it. Peppermint's guest needed a fresh store (ac8b9f7a on
  os/peppermint) because it boots the removable path with no NVRAM entry
  of its own; here a fresh store would lose the entry that `uefi-vars.fd`
  keeps for the farm. The boot's "the firmware booted ...shimx64.efi" check
  catches the other case. The rehearsal's checks run, with one change:
  - Both of the installer's SSD tests read vda's rotational flag (no NVMe
    slip: vda3's disk is vda for the mount module too). The farm's virtio
    disks say 1, so `/` and `/boot` get `defaults` and fstab has no `/tmp`
    line; Ubuntu 26.04's systemd mounts a tmpfs on `/tmp` anyway (as on
    kubuntu2604). With 0, `/` and `/boot` get `discard` and fstab gets the
    tmpfs line. The check follows the flag.
- **The setup script** then runs in bs1-adopt's place:
  - root and `tester` get one password (SHA-512), and
    `/root/tester-password` goes;
  - it stops unless the running initrd (dracut's, host-only) holds
    `systemd-ask-password-console.path`, its `.service` and
    `systemd-tty-ask-password-agent`, and logs the initrd's dracut modules;
  - `console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0`
    goes after the installer's `GRUB_CMDLINE_LINUX_DEFAULT='quiet
    rd.luks.uuid=<UUID> splash'`, then update-grub;
  - multi-user.target becomes the default (no SDDM).

  There is no drive or nodrive boot. The run prints `INSTALLED`.
- **The check boot** boots the guest as `vm-run-options` says, with
  `--snapshot`. console-boot.py types `console-passphrase` at systemd's
  prompt on the serial console, which must show there ("Please enter
  passphrase for disk"). The checks run over SSH (`check-boot.txt`): no
  failed unit, the host name, multi-user.target, the command line, ext4 `/`
  on `luks-<UUID>` with ext4 `/boot` and the vfat ESP, `/swapfile`,
  crypttab's installer line, dracut's initrd with systemd, BootCurrent
  `\EFI\ubuntu\shimx64.efi`, sshd enabled, both passwords, no
  `/root/tester-password`. Then the qcow2 snapshot `fresh-install` is
  taken.

**How the passphrase reaches ttyS0 (dracut, not initramfs-tools).**
Kubuntu's initrd is initramfs-tools', whose cryptroot asks on
`/dev/console`. Lubuntu's is dracut's: systemd-cryptsetup asks through
systemd's password agents. With Plymouth running, Plymouth's agent asks on
the screen, which is where the rehearsal types. With Plymouth off,
systemd-ask-password-console asks on `/dev/console`, the last `console=`,
ttyS0. Plymouth is turned off twice: `plymouth.enable=0` stops plymouth's
own `plymouth-start.service`, and `rd.plymouth=0` stops dracut's plymouth
module. These are the words mageia10-luks's guest builder uses for the
same kind of dracut initrd (`mageia-bootstrap-qemu.sh`). KDE Linux's guest
showed systemd asking on ttyS0 with `plymouth.enable=0` (kde-linux.md, "Who
asks for the passphrase"). console-boot.py's `enter passphrase` pattern
takes systemd's prompt, and the unit tests check this. Nothing here has
booted Lubuntu yet, so the first build is the proof. If the prompt never
reaches ttyS0, the check boot fails with "systemd-cryptsetup's passphrase
prompt never showed on the serial console". If the initrd lacks the
console agent, the setup fails first.

The guest dir holds `lubuntu2604.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519` (root's key), `uefi-vars.fd` and
`vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLUBTEST --memory 4096`.

- The disk keeps its install serial, as kubuntu2604's does. The bootstrap
  records the ESP in debconf's `grub-efi/install_devices` as
  `/dev/disk/by-id/virtio-BKOLUBTEST-part1`, and every
  grub-efi-amd64-signed or shim-signed upgrade mounts that path.
- The guest has 4 GiB of RAM, as kubuntu2604. The install VM has 8 GiB.

**bko-holt needs no change.** Lubuntu's os-release says `ID=ubuntu`,
`VERSION_ID="26.04"`, which `holt/src/osrel.rs` already supports (Ubuntu
26.04). load's boot stage remakes a dracut initrd with `dracut --force
--kver K` (`DRACUT_EACH_KERNEL`), which writes `/boot/initrd.img-K` through
`01-debian.conf`, as for AnduinOS 2 (Ubuntu 26.04 with dracut). So
HoltTest1 runs the farm's promoted bko-holt (holt-bin's), with no
`HT_HOLT`.

### Building it

The build host is the HoltTest1 host, so the guest needn't be copied. It
needs `rescuer-uefi` and `debs` for HoltTest1, and room for both jobs: the
build (`--reserve 10 10`, the rebuild recipe's: QEMU's 8 GiB, ~7 GiB of
scratch in `/mnt/bko-ram`) and HoltTest1 (`--reserve 12 4`, below). The ISO
is on Czerny (`/bkoscratch/rebuild-inputs/lubuntu2604/`). The rescue test
image is the one kubuntu2604 and pearos2611 were built with, on Chopin. Both
are copied to the host's `/bkoscratch/lubuntu-wt/inputs/`. The guest's dir
(make-lubuntu.sh's WORK_DIR, where the disk is made) is
`/bkoscratch/lubuntu-wt/vms/lubuntu2604`. From Bigfoot, in this worktree
(`~/git/backotter-os-lubuntu`):

```
H=$(testvm/pick-host --reserve 12 10 --needs rescuer-uefi --needs debs) && echo "$H" &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/lubuntu-wt/ &&
  ssh "$H" 'mkdir -p /bkoscratch/lubuntu-wt/inputs /bkoscratch/lubuntu-wt/vms' &&
  scp -3 czerny:/bkoscratch/rebuild-inputs/lubuntu2604/lubuntu-26.04.1-desktop-amd64.iso "$H":/bkoscratch/lubuntu-wt/inputs/ &&
  scp -3 chopin:/bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img "$H":/bkoscratch/lubuntu-wt/inputs/rescue-test.img
ssh "$H" 'test ! -e /bkoscratch/lubuntu-wt/vms/lubuntu2604/lubuntu2604.qcow2 && mkdir -p /mnt/bko-ram/lubuntu-guest &&
  cd ~/backotter-work && WEAR_TAG=lubuntu:guest setsid -f ./cmp-run.sh --reserve 10 10 env TMPDIR=/mnt/bko-ram/lubuntu-guest \
    /home/m/backotter-work/lubuntu-wt/testvm/make-lubuntu.sh lubuntu2604 \
    /bkoscratch/lubuntu-wt/inputs/lubuntu-26.04.1-desktop-amd64.iso \
    /bkoscratch/lubuntu-wt/inputs/rescue-test.img \
    /bkoscratch/lubuntu-wt/vms/lubuntu2604 \
    >/bkoscratch/lubuntu-wt/make-lubuntu.log 2>&1 </dev/null'
```

- If `H` is Czerny, the ISO copy can be skipped, and the ISO's own path
  given instead.
- `TMPDIR` goes inside the reservation, because cmp-run.sh's `sudo -E`
  drops it. cmp-run.sh runs from `~/backotter-work`, so every path is
  absolute. The builder's scratch dir in it is removed when it ends; then
  `rmdir /mnt/bko-ram/lubuntu-guest`.
- The install reaches Ubuntu's archive (apt-get update, openssh-server)
  through QEMU's user network.
- It ends with `Done: .../lubuntu2604.qcow2 ...`, or with `make-lubuntu:`
  and the log to read (`install.log`, `bootstrap.log`, `guest-setup.log`,
  `check-boot.txt`, `check-boot-serial.log` in the guest's dir).
- The guest is not published and not registered. It lives only in
  `/bkoscratch/lubuntu-wt/vms/lubuntu2604` on that host
  (janitor-rules.tsv: `/bkoscratch/lubuntu-wt`, parked, 30 days).

### HoltTest (HoltTest1 from the -wt copy)

ht1.sh reads a guest only from `~/backotter-work/vms/GUEST/` (the qcow2,
`vm-run-options`, `id_ed25519`, `console-passphrase`, and the
`--guest-vars` store), and reads neither the vm-store nor classes.json. A
link from `~/backotter-work/vms/lubuntu2604` to the built dir is therefore
enough. vm-store's `link` leaves a link to somewhere else alone. ht1.sh
runs from the copy (its `T` is the copy's testvm/), under cmp-run.sh
`--reserve`, with the promoted bko-holt. `HT_PORT` is a free by-hand port
from 2690 to 2699, and `lub1` is the run's name:

```
ssh "$H" 'test -e ~/backotter-work/vms/lubuntu2604 || ln -sn /bkoscratch/lubuntu-wt/vms/lubuntu2604 ~/backotter-work/vms/lubuntu2604
  cd ~/backotter-work && WEAR_TAG=ht1:lub1:lubuntu2604 HT_PORT=2695 \
    setsid -f ./cmp-run.sh --reserve 15 4 sudo -E /home/m/backotter-work/lubuntu-wt/testvm/holttest1d/ht1.sh lubuntu2604 lub1 \
    >/bkoscratch/lubuntu-wt/ht1-lub1.log 2>&1 </dev/null'
```

- The reservation is an estimate, because ram-sizes.tsv has no row for
  the guest. D 12, M 4 sits between ubuntu26-luks's measured 8.0 GiB peak
  (D 10) and kubuntu2604's estimated D 18 (Plasma on btrfs). Lubuntu's
  LXQt install on ext4 in LUKS2 is a little larger than Ubuntu's, and its
  restored disk doesn't compress. The run's peak replaces this figure.
- ht1.sh types `console-passphrase` (through console-boot.py) at the
  source's and the restored disk's systemd prompt on ttyS0.
- Its records end up in `/bkoscratch/holttest1d/lub1/lubuntu2604/`
  (`report.txt`, whose last line is `RESULT:`; `logs/`, with
  `fsjudge.txt` and `judge.txt`; `dumps/`; the fsmeta records). Like any
  by-hand ht1.sh run, it writes a HoltTest1 row (rule test1) to that host's
  Test2 ledger. No Test2 cell plans it.
- Remove the `vms/lubuntu2604` link when done, unless the main machine
  publishes the guest.

What to watch in the first run: the initrd dracut remakes (mode, and
`systemd-ask-password-console` and the crypttab still in it), the restored
boot asking on ttyS0 again, `EFI/ubuntu` and `EFI/BOOT` with the same file
names as the source's, and the `boot stage` lines of `logs/fsjudge.txt`.

### Result, 2026-12-13: HoltTest1 lub1 PASS (approved by the user, 2026-12-13)

The guest was built on Czerny (make-lubuntu.sh at 980cedbd, the test image
`dev.20261212.cf9c247`). The install took 402 s, and the check boot saw
systemd's `Please enter passphrase for disk` on ttyS0. The guest was copied
to Chopin, because pick-host fits D 12 or more only on Chopin and Cinqcent.
lub1 ran there under `--reserve 14 4`, with the promoted bko-holt
`0b642f729731` and rustic-bko from bko-bin round rel18. Its records are in
`chopin:/bkoscratch/holttest1d/lub1/lubuntu2604/`.

- **Peak:** the RAM disk peaked at 13.2 GiB and memory at 2.5 GiB (anon).
  So the reservation is D 15, M 4 (`ceil(1.10 x 13.2 + 0.25)`). The
  estimated D 12 would have been too small.
- **Source:** it booted through its own NVRAM entry (Boot0003,
  `\EFI\ubuntu\shimx64.efi`), the passphrase typed on ttyS0. The rustic-bko
  backup was 4.0 GB.
- **Rebuild:** the three refusals exited 4, and the dry run wrote nothing.
  partition, assemble, format, mount, restore, boot and close all exited 0.
- **fsmeta:** 0 differences, and 333 entries from the boot stage only:
  - 309 for grub-install and update-grub rewriting `/boot/grub`;
  - 8 for the ESP loaders under `EFI/ubuntu` and `EFI/BOOT`;
  - 2 for the initrd remade by dracut;
  - 8 for dracut's console-setup module in `var/lib/dracut`;
  - 6 for `tmp`, `var/tmp`, `var/log` and load's log.
- **Dumps:** 0 differences of 851 fields. The 40 ignored fields are the
  standard ones: free blocks, mkfs times, snap loop devices, the dump's own
  time, and the initrd's size.
- **Restored disk:** it booted by itself through the source's NVRAM entry,
  with the passphrase typed on ttyS0, and its boot state was `running`. 3
  fstab mounts, swap on, the LUKS volume open.
- **findmnt:** `findmnt --verify` reports 1 error and 1 warning, the same
  on the source as on the restore. It is the stock layout's, not
  bko-holt's.

No judge rule was needed, and no bko-holt change was made.

**Left for the main machine** (an OS branch publishes and registers
nothing):

- `vm-store publish lubuntu2604` through Chopin, from a build on Chopin
  (rebuild-one.sh's recipe) or from this one.
- `testvm/test2/guest/spec.json`: an entry like kubuntu2604's, with
  `"memory": 4096` and its harness list with lubuntu's names:
  `make-lubuntu.sh`, `realworld/lubuntu-bootstrap.sh` and
  `-qemu.sh`, `omarchy/type-luks-passphrase.py`, `stick/add-ssh-key.sh`,
  `backshot1/bs1-common`, `bs1-verify` and `ostree_paths.py` (check-manifests
  `--spec` follows the rehearsal's references, though the guest mode stops
  before the paths that use the last three), and the update and
  boot-state entries.
- `testvm/test2/holt/spec.json`: linux, uefi, `nvboot-efivars.sh` and
  `console-boot.py`, as ubuntu26-luks's entry.
- `testvm/test2/classes.json`, `testvm/test2/estimates.tsv`,
  `testvm/holttest1d/ram-sizes.tsv` (a row from this run's peak), the
  holttest1d README's family row, `testvm/test2/batches/holttest1all.batch`,
  and `testvm/test2/holds.json` until its corpus dump is added
  (`holt/tests/corpus/README.md`).

**Registered, 2026-12-21** (on main, after the merge 9bd47280): every file
above, and `testvm/rescuegrind/img-wide.tsv`'s wide row, the p2 test world
and its goldens. ram-sizes.tsv has D 15, M 4 from lub1's peak;
estimates.tsv has kubuntu2604's figures until lubuntu2604's own runs.
holds.json holds it until its first HoltTest2 PASS gives the corpus its
dump. The vm-store publish through Chopin (version ib07a58df3f1233b1, 2026-12-21) ran apart from this commit; the five cache hosts are linked.

## Real run on the a100: PASS (2026-12-21)

BackShot1 on the a100 (internal disk serial S7XMNF0Y787118, the user's OK
to erase it for this run; its drive is `bs1-a100`, ext4), Secure Boot off,
driven from Bigfoot. Every step was `backshot1/backshot1 --on a100 WORD`,
run from `~/git/backotter-os-lubuntu/testvm/realworld` with
`TMPDIR=~/backotter-work/lubuntu-a100/tmp`. Run records:
`~/backotter-work/backshot1-runs/S7XMNF0Y787118/` on Bigfoot.

- **Tools** (`~/backotter-work/lubuntu-a100/tools`): bko-holt 0.2.6,
  built on Chopin from os/lubuntu 0d99c405 (`build-holt.sh linux` with
  `HOLT_SRC`, `HOLT_OUT=/bkoscratch/lubuntu-wt/holt-bin` and `HOLT_LOGS`,
  TMPDIR in `/mnt/bko-ram` under `cmp-run.sh --reserve 3 4`, `~/.cargo/bin`
  on PATH), sha256 `92dd76e9f2ffe31ea626e6aa2a023000fc4dd7cf3abbdcd1c28294f7d42dda6a`;
  rustic-bko 0.12.0+backotter.8, the promoted bko-bin (sha256 7098bc27ea65…).

### Half I: install, first boot, adopt

1. `where`: the a100 was on the restored openKylin LUKS install.
   `to-stick`: BootNext to the BKO rescue entry; the rescue system came up
   at 192.168.68.65. The drive's `keys/disk-passphrase` was checked by hash
   against the fixed BackShot passphrase: it matched.
2. `stage --rescue TOOLS`, then:

   ```
   backshot1 --on a100 bootstrap bs-lubuntu lubuntu-bootstrap.sh \
       --erase-serial S7XMNF0Y787118 \
       --input czerny:/bkoscratch/rebuild-inputs/lubuntu2604/lubuntu-26.04.1-desktop-amd64.iso \
       --ok BKO-LUBUNTU-INSTALL-OK --limit 90 -- \
       '{SERIAL}' '{INPUT:lubuntu-26.04.1-desktop-amd64.iso}' '{KEYS}' '{HOST}'
   ```

   It ended with `BKO-LUBUNTU-INSTALL-OK`. The script itself ran from
   09:59:40 to 10:17:31 UTC, about 18 min on the stick with the ISO's
   check. The result: the LUKS2 root `luks-e3a52dd8-506b-4bb6-a5cf-2a25cbd0a631`
   (465G), /boot 3.9G ext4, the ESP 300M.
3. `reboot` (it deleted the one-shot BKO rescue entry), then
   `BS1_ATTENDED=yes wait-host`: up in under 2 min, the user typing the
   passphrase at the a100's screen. BootCurrent was 0033, the installer's
   `ubuntu` entry (shim).
4. `stage TOOLS`, `adopt`: family S, as above. It wrote
   `/etc/dracut.conf.d/90-backshot1.conf` (ext4, the drive's file system)
   and dracut remade `/boot/initrd.img-7.0.0-30-generic`.
5. `restart` with nothing typed, `unlock`: `UNLOCK=drive`. `preflight`:
   PREFLIGHT OK.

### Half R: backup, erase, restore

`hold on`, `preflight`, `phase1 --detach`: RUN=ubuntu-26.04-20261221-143613,
PHASE 1 OK in about 3 min, the repository on Bigfoot's REST store. Then
`cycle ubuntu-26.04-20261221-143613 1 --erase-serial S7XMNF0Y787118 --hold`:
round 1 PASS in 6 min. Verify compared 288,575 files: missing 18, added
23, changed 348, xattrs 1, unexpected 0 in each; RESULT: PASS. `entries`:
50, unchanged by the round. `xcheck ubuntu-26.04-20261221-143613 --half R
luks-uuid`: PASS (one LUKS2 device, e3a52dd8…, its UUID kept).

### Half B: backup, restore with load's wipes

`drive-info`, `preflight`, `phase1 --detach`: RUN=ubuntu-26.04-20261221-144627.
`cycle ubuntu-26.04-20261221-144627 1 --erase-serial S7XMNF0Y787118 --hold
--load-wipes` (the script's release and wipe skipped; `bko-holt load
--erase` does them): the round passed in 6 min. Verify compared 288,580
files: missing 18, added 20, changed 351, xattrs 1, unexpected 0; RESULT:
PASS. `entries`: 50. `xcheck ubuntu-26.04-20261221-144627 --half B
luks-uuid`: PASS.

### After the run

The a100 is left on the B-restored Lubuntu install: adopted,
`UNLOCK=drive`, hold on. The firmware has 50 boot entries, most of them
from earlier testbed installs; this run left the count unchanged.

The by-hand form of the install, from a rescue system with the a100's
drive (`bs1-a100`) plugged in, is the same script with the drive's paths:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup   # a100.conf's BACKUP_LABEL
bash /mnt/bs1-backup/backshot1/lubuntu/lubuntu-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/lubuntu/lubuntu-26.04.1-desktop-amd64.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

with the script and the ISO put in `backshot1/lubuntu/` on that drive,
beside its `keys/`. `backshot1 bootstrap` above does the same from the
controller.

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
