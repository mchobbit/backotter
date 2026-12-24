# TUXEDO OS: bootstrap, then BackShot1 (run on g3)

Status 2026-12-13: BackShot1 PASS on the testbed g3 (section "Real run"; the
user chose g3 instead of the A100, which wasn't touched). Before it: QEMU
rehearsal PASS; bko-holt support written and reviewed; HoltTest1 tux1 PASS on
Cinqcent, restore output approved by the user (2026-12-13).
The installer's layout was read from the ISO (section "Layout");
`testvm/realworld/tuxedo-bootstrap.sh`, `tuxedo-bootstrap-qemu.sh` and
`testvm/test2/tests/test_tuxedo_bootstrap.py` (32 tests, green on Bigfoot;
`bash -n` and shellcheck clean) are written. Rehearsal on Copland
(pick-host), `cmp-run.sh --reserve 7 9`, WORK_DIR
`/mnt/bko-ram/tuxedo-rehearse/r1`, `DISK_DIR=/bkoscratch/tuxedo-rehearse/r1`,
test IMG `backotter-live-linux-dev.20261209.f5c0310-amd64.img`: PASS
2026-12-11 18:52, 53 checks ok: the install, the boot from
`\EFI\tuxedo\shimx64.efi` with no failed unit, bs1-adopt (family D, run
twice, the second a no-op), UNLOCK=drive with mybig512, UNLOCK=attended
without it, the passphrase in no file.

## Goal

Install the current TUXEDO OS on the Thinkpad (A100) by bootstrap, in its
installer's encrypted default (Calamares on an Ubuntu base; verify), Secure Boot
off, then run BackShot1 on it.

## Verified

| | |
|---|---|
| ISO | `TUXEDO-OS-202610191505.iso`, 5006731264 bytes, from https://os.tuxedocomputers.com/ |
| sha256 | `25d5db9daceea96d332fea826f166890615abfd5f93b943019330e911bd19f26` |
| Signature | `checksums/TUXEDO-OS-202610191505.iso.sha256.asc`: good, key `938081773C3F27F3C1E6BDCC4E6C9F510268444C` (https://www.tuxedocomputers.com/keys/0x4E6C9F510268444C.asc, expires 2027-06-16) |
| Copy | Clementi `/bkoscratch/rebuild-inputs/tuxedo/` (ISO, checksum, signature, key) |
| Secure Boot | The vendor's product page says it must be disabled |

From the ISO's package manifest: Calamares `1:3.3.14-3~tux1`, kernel
`7.0.0-113038-tuxedo`, `cryptsetup-initramfs`. The Ubuntu base looks like 24.04
(package versions; inferred). The vendor pages read say nothing about the
encrypted layout, so read it from `/etc/calamares` in the ISO's squashfs.

## Layout

Read from the ISO's squashfs (`tuxedo/tuxedo.amd64`, unsquashed on Clementi
under `/bkoscratch/rebuild-inputs/tuxedo/sq/`). The sources, all in the live
root:

- `/usr/share/applications/calamares.desktop`: the desktop's "Install" runs
  `sudo -H /usr/bin/tux-install.sh` (sha256 `7a2cd1ce…`).
- `/usr/bin/tux-install.sh`: the encrypted install. Calamares's partition
  module plays no part in it.
- `/usr/bin/calamares`, a wrapper around `_tuxedo.calamares -d 8`.
- `/usr/share/tuxedo/calamares-oem/` (`settings.conf`, `modules/*.conf`)
  and `/usr/lib/x86_64-linux-gnu/calamares/modules/*`.
- `/usr/sbin/fllclean` (`fllcleanup`'s script, sha256 `41521eaa…`) and
  `/usr/sbin/fllremovevirt`.
- The live boot's units: `fll-live-initscripts` (`fll_locales`,
  `fll_live_adduser`, `fll_xdm`, `locales.csv`), `tuxedo-common-livesettings`
  and `tuxedo-kde-settings`, and `/etc/default/distro`.

Versions: Calamares `1:3.3.14-3~tux1`, cryptsetup 2.7.0, lvm2 2.03.16,
parted 3.6, e2fsprogs 1.47.0, rsync 3.2.7, grub-efi-amd64-signed
2.12-1ubuntu7.3, shim-signed 1.58 and initramfs-tools 0.142ubuntu25.8.
`/etc/os-release` gives `ID=tuxedo`, `VERSION="24.04.5 LTS"` and
`VERSION_CODENAME=noble`. initramfs-tools compresses with zstd at level 17:
`/etc/initramfs-tools/conf.d/01-tuxedo` is `COMPRESS=zstd` and
`COMPRESSLEVEL=17`, with no trailing newline (read from the squashfs).

### What the installer does, in order

1. **Live boot** (FLL, not casper). The ISO's GRUB line is `boot=fll …
   modprobe.blacklist=nouveau,nvidiafb,nv` with no language entry. Without
   cheat codes, `fll_locales` makes the session German: de keyboard,
   Europe/Berlin. `lang=en-us tz=Europe/Paris` gives en_US.utf8, the US
   keyboard and Paris; `locales.csv`'s own en_US zone, `US/NewYork`, is
   not a valid zone.
   - `fll_locales` also purges every NVIDIA package when `lspci` shows no
     NVIDIA GPU.
   - It replaces the apt sources with TUXEDO's `*.sources` and makes the
     SDDM session Wayland.
   - It puts the Wayland chooser QML into Calamares's branding, so the
     session page's default is `kwin-wayland`.
   - The other units add the live user `tux` (already in the image) and
     write tux's KDE files and SDDM's autologin.
2. **tux-install.sh** runs with `set -euo pipefail` and English
   (`LANG=C`), after these answers:
   - "Yes" to the guided encrypted install;
   - the disk (asked only when there are two or more of 16 GB and up);
   - "Use whole disk";
   - "Accept and continue", which keeps ext4;
   - the passphrase twice.

   `prepare_disk_full` then runs, its output going to
   `/var/log/tux-install-log`:
   - `parted --script /dev/DEV mklabel gpt` with the partitions:
     - `mkpart primary ext3 1MiB 2049MiB`, named BOOT;
     - `mkpart primary fat32 2049MiB 2561MiB`, named EFI, with the ESP flag;
     - `mkpart primary 2561MiB 100%`, named CRYPT.
   - `echo "$lukspw" | cryptsetup -q luksFormat` with no options: LUKS2,
     cryptsetup 2.7.0's defaults.
   - `luksOpen` as `crypt_dev_<DEV>p3`. The `p` is added only when the
     device name contains `nvm`.
   - `pvcreate`, `vgcreate system`, then `lvcreate -n root -l 100%FREE
     system`.
   - `mkfs.ext4 /dev/system/root`, `mkfs.ext3 -L BOOT` (stdin `y`) and
     `mkfs.vfat -n EFI`.
   - It writes `/root/{disk,boot,efi,crypt}`, which are later copied into
     the system and kept there.

   Then `prepare_target` mounts root at `/mnt` and BOOT at `/mnt/boot`,
   and `rsync -aAXv / --exclude={/dev/*,/proc/*,/sys/*,/tmp/*,/run/*,/mnt/*,
   /media/*,/lost+found,/boot/efi,/fll} /mnt` copies the running live
   system. There is no `-H` and no `-x`. A non-zero exit stops the
   installer.
3. **calamares_task**:
   - mounts the ESP at `/mnt/boot/efi`;
   - binds `/dev /dev/pts /proc /sys /sys/firmware/efi/efivars /run`, not
     recursively;
   - points `/etc/calamares` in the copy at
     `/usr/share/tuxedo/calamares-oem`;
   - runs `chroot /mnt calamares`.

   The OEM settings are `dont-chroot: true`, so rootMountPoint is `/`. The
   pages are welcome, users and the session chooser. The exec modules run
   in this order:
   - `fllexclusions` and `fllfixetc` (a new snakeoil certificate; they
     remove the live user's sudoers file and SDDM's state.conf).
   - `fllfixhome`: `mv /home/tux /home/<user>`, then removes some of the
     live user's files.
   - `removeuser`: `userdel -f -r tux`.
   - `machineid`.
   - `users`:
     - groupadd for each missing default group (only `vboxusers`);
     - `useradd -m -U -s /bin/bash -c FULL NAME`;
     - `usermod -aG` with the 13 default groups;
     - `chown -R`;
     - `usermod -p <SHA-512 crypt>`;
     - `usermod -p ! root`;
     - sudoers `10-installer` (`%sudo ALL=(ALL) ALL`);
     - `/etc/hostname` and `/etc/hosts`.
   - `displaymanager`: sddm, `[Autologin] Session=plasma`.
   - `networkcfg`: writes `01-network-manager-all.yaml`.
   - `hwclock`.
   - `services-systemd`: empty.
   - `fllremovevirt`:
     - purges attr, cpufrequtils, dialog, fbset, squashfs-tools and others;
     - purges the guest tools for the hypervisor `virt-what` doesn't see;
     - copies `copy-guide.desktop` to autostart.
   - `packages`: the image's stock apt backend, because the wrapper's
     `pkgs-main.py.orig` is not on the ISO. It try-removes `^fll-*`,
     `*-livesettings`, setpassword, tuxedo-repair and virt-what, then
     autoremoves.
   - `session`: for Wayland it removes state.conf and keeps
     `Session=plasma`; it also runs `setcap cap_net_raw=ep ping`.
   - `fllcleanup`, which runs `bash -c fllclean`:
     - writes `/etc/fstab` and `/etc/crypttab` (below);
     - `update-initramfs -c -k all`;
     - `grub-install --boot-directory=/boot --efi-directory=/boot/efi`.
       Ubuntu's 2.12 writes the removable path by default, so this one
       also writes the fallback: shim as `EFI/BOOT/BOOTX64.EFI`, with
       `fbx64.efi` and `mmx64.efi`;
     - a second `grub-install --removable … --no-uefi-secure-boot --b`. The
       line is cut short in the file and fails: the rehearsal's log has
       `grub-install: option '--b' is ambiguous`. The first one's fallback
       stays;
     - `dpkg -i` of `tuxedo-webfai-grub` (it adds `EFI/BOOT/iPXE.efi` and
       the NVRAM entry "iPXE WebFAI (wired LAN required)", last in
       BootOrder) and `tuxedo-grub-theme` (the theme in the ESP's
       `tuxedo/`);
     - removes `/usr/share/tuxedo/packages`;
     - `update-grub`;
     - `apt-get -y purge *calamares*`.
4. After Calamares, the wrapper runs `dpkg -i lvm2*.deb`, which fails
   because fllclean removed the directory; lvm2 is installed anyway. Then
   `pvscan --cache -aay`.

### The result

- **fstab** (fllclean's `printf` lines, no header):
  `UUID=<root> / ext4 defaults,noatime 0 1`,
  `UUID=<BOOT> /boot ext3 defaults,noatime 0 2` and
  `UUID=<EFI> /boot/efi vfat umask=007 0 0`, with fllclean's runs of
  spaces. There is no swap and no `/tmp` line.
- **crypttab**: `crypt_dev_nvme0n1p3<TAB><TAB>UUID=<LUKS><TAB><TAB>none    luks,discard`.
- **GRUB**: the image's `GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"`, with
  no `cryptdevice=`. initramfs-tools' cryptroot opens the volume from
  crypttab, and lvm2's hook finds root.
  - `grub.d/90-tuxedo.cfg` sets `GRUB_DISTRIBUTOR="TUXEDO OS"` and turns
    os-prober on.
  - grub-install's directory is `EFI/tuxedo` (GRUB_DISTRIBUTOR,
    lower-cased up to the first space). The script reads it from the ESP
    and does not assume it.
- **ESP** (the rehearsal's install, `find /boot/efi` in
  `/mnt/bko-ram/tuxedo-rehearse/r1/bootstrap.log` on Copland):
  `EFI/BOOT/{BOOTX64.EFI,fbx64.efi,iPXE.efi,mmx64.efi}`,
  `EFI/tuxedo/{BOOTX64.CSV,grub.cfg,grubx64.efi,mmx64.efi,shimx64.efi}`
  and the GRUB theme under `tuxedo/`. So the install has the removable
  fallback, shim at `EFI/BOOT/BOOTX64.EFI`, as Ubuntu's own installs do.
  NVRAM: "TUXEDO OS" (`\EFI\tuxedo\shimx64.efi`) first, "iPXE WebFAI
  (wired LAN required)" (`\EFI\BOOT\iPXE.efi`) last.
  - fllclean's `sed` on `grub.d/tuxedo.cfg` runs only for removable disks,
    and that file doesn't exist anyway.
- **Unlocking** is typed, in Plymouth's graphical box "Please unlock disk
  crypt_dev_<part>", on the US layout (tuxedo-plymouth is in the image and
  in the initrd).
- **BackShot1**: bs1-luks reads this line as key `none` with options
  `luks,discard`. Family D appends its keyscript:
  `crypt_dev_nvme0n1p3<TAB>UUID=<LUKS><TAB>none<TAB>luks,discard,keyscript=/usr/local/lib/backshot1/unlock-key`.
  The unit tests run this on the exact line, together with `--luks-off`.
  LVM on LUKS with family D has run before (bs1-all.md rows 2, 15, 16 and
  24). Nothing in holt/src, the forks or restore output had to change.

### Where tuxedo-bootstrap.sh is not the installer

- The disk is wiped first, as for Kubuntu.
- The live boot is replayed in a chroot, not booted:
  - `/proc/cmdline` is a file holding the ISO's line plus
    `lang=en-us tz=Europe/Paris`.
  - `fll_locales`' two `hwclock` calls and its `udevadm trigger` are
    skipped, and `setupcon --save` becomes `--save-only`. These would act
    on the rescue system.
  - `set_hidpi` reads the rescue's framebuffer.
  - The KDE session's own writes are not there.
- Commands run under the live system's host name, `TUXEDO-LIVE`, set in a
  UTS namespace.
- policy-rc.d is in place while building, so maintainer scripts start and
  stop no services. In the real install they would reach the live
  session's systemd.
- Calamares's Python modules run through a stand-in for its API
  (`cala_runner`, unit-tested). Its three C++ modules run as the commands
  they issue, which were read from the plugins' strings.
- `DEBIAN_FRONTEND=noninteractive`.
- os-prober is off while building.
- Calamares's `session.log` is a stub.
- `udevadm settle` runs between the disk commands.
- A machine with an NVIDIA GPU is refused, because that path depends on
  `uname -r` of the live kernel.

### Open risks for the rehearsal

- lvm2 run inside the chroot depends on the rescue's udev to make
  `/dev/system/root`. The rescue has lvm2.
- Ubuntu's `grub-install` may force `EFI/ubuntu`. Settled by the
  rehearsal: `EFI/tuxedo`, with shim's fallback in `EFI/BOOT`.
- apt-get's patterns (`^fll-*`, `*calamares*`): the rehearsal checks that
  no installer package is left.
- The online install of `openssh-server` needs TUXEDO's mirrors.
- Units that fail on non-TUXEDO hardware, such as `tccd`, would turn the
  "no failed unit" check red.

### Rehearsal

```
testvm/realworld/tuxedo-bootstrap-qemu.sh TEST_IMG \
    /bkoscratch/rebuild-inputs/tuxedo/TUXEDO-OS-202610191505.iso WORK_DIR [PORT]
```

The rehearsal works like Kubuntu's (docs/design/kubuntu.md):

- An NVMe disk with serial `BKOTUXTEST` (40 GiB) and host name `tuxtest`.
  The default port is 3015.
- Four boots: rescue, tuxedo (typed, then bs1-adopt twice), tuxedo-drive
  and tuxedo-nodrive.
- WORK_DIR is `/mnt/bko-ram/tuxedo-rehearse` and
  `DISK_DIR=/bkoscratch/tuxedo-rehearse`, as rows in
  `testvm/janitor-rules.tsv`.

### Real run

On g3 (the user, 2026-12-13: "Use g3"), internal disk SATA
`TTSMA259LX00914`, driven from Bigfoot (`linux-og`), backup on Bigfoot's
REST server, keys on the rescue stick's own partition (label `bs1-g3`).
Secure Boot off.

| | |
|---|---|
| Install | 11 min, `BKO-TUXEDO-INSTALL-OK`; / 9.9 GiB used |
| First boot | passphrase typed once; `TUXEDO OS` entry; no failed unit |
| Adopt | family D, the second run a no-op; one reboot, nothing typed: `UNLOCK=drive`, the first time from a rescue stick's partition |
| Backup | `tuxedo-24.04-20261213-191827`: 265,580 files, 9.4 GiB, 4.2 GiB added; check with all data read: no error |
| Restore | 7 min (20:26 to 20:33 local), `RESULT: PASS`; the plan writes to sda alone; rustic's diff against the target: 0 differences |
| Verify | `RESULT: PASS`: 285,628 files compared, 0 unexpected (18 missing, 25 added, 325 changed, 1 xattr, all expected); the firmware booted the restored ESP's entry; LUKS opened by the drive's key; package list unchanged |

Binaries: bko-holt 0.2.6 built from 24882bdd (sha256 3427f42e...), rustic-bko
0.12.0+backotter.8 (7098bc27...). Records on Bigfoot:
`~/backotter-work/backshot1-runs/TTSMA259LX00914/tuxedo-24.04-20261213-191827`
(phase 1), `~/backotter-work/tuxedo-g3/` (bootstrap, plan, restore and verify
logs).

The steps that were particular to this run:

- **Start the bootstrap apart from the ssh session** (`setsid`, output to
  `/run/tuxedo-bootstrap.log`, exit status to `/run/tuxedo-bootstrap.exit`):
  about 8 of its 11 minutes are a quiet apt step, and a dropped link would
  otherwise stop it after the disk is wiped. Accept it only on exit 0 and
  the last line `BKO-TUXEDO-INSTALL-OK`; copy the log off `/run` before the
  reboot.
  `tuxedo-bootstrap.sh SERIAL .../tuxedo/TUXEDO-OS-202610191505.iso
  .../keys HOSTNAME`, with the ISO and the script in `backshot1/tuxedo/`.
- **The first boot needs a person** at a screen and keyboard.
- **Run TUXEDO's updater once before adopt** (`systemctl start
  tuxedo-tomte.service`). Its timer fires 5 to 10 min after boot and writes
  `__pycache__` files under /usr, which would otherwise land between the
  baseline and verify. Stop `tuxedo-tomte.timer` before phase 1. On g3 it
  found no package to install, and tuxedo-drivers stayed at 4.25.0.
- Don't stop `tccd` or reboot the restored system before verify: tccd
  rewrites `/etc/tcc/settings` when it stops (read from its code, not seen).
- Before a second bootstrap on the same machine, delete the old "iPXE
  WebFAI" NVRAM entry: tuxedo-webfai-grub makes none while one is listed.

## bko-holt

Written 2026-12-12 on `os/tuxedo`; reviewed, HoltTest and the fsmeta/judge
comparison passed and approved (gate items 4 and 5).

### Before

`dump` refused it: os-release says `ID=tuxedo`, and bko-holt counts no
system by its `ID_LIKE` ("this is TUXEDO OS (ID=tuxedo, VERSION_ID=24.04),
and bko-holt dump supports only ..."); `load` refused a TUXEDO dump the same
way ("the source system is tuxedo 24.04"). Had the ID been let through,
`load` would have run `grub-mkconfig` instead of `update-grub` (the Debian
family is chosen by `os.id`, `DEBIAN_GRUB_IDS`).

### What changed

- `holt/src/osrel.rs`: `SUPPORTED` row `("tuxedo", "24", "TUXEDO OS
  24.04")`, by the major of `VERSION_ID="24.04"`, after elementary OS.
  Not 22.04's TUXEDO OS, nor a 26.04 until one is checked; never by
  `ID_LIKE`.
- `holt/src/load/commands.rs`:
  - `tuxedo` joins `DEBIAN_GRUB_IDS`: `update-grub` (reading
    `grub.d/90-tuxedo.cfg`, so `GRUB_DISTRIBUTOR="TUXEDO OS"` and os-prober
    on, which load's bind of `true` keeps off while it runs), and Debian's
    `grub-install` family for `--removable`. Nothing else in
    `commands.rs` changes: no other source's plan does.
- Nothing else needed a change; the existing Ubuntu path does the rest:
  - the bootloader ID `tuxedo` comes from NVRAM's `\EFI\tuxedo\shimx64.efi`
    on the layout's disk (`bootloader_id`), not from GRUB_DISTRIBUTOR;
    `grub-install --target=x86_64-efi --efi-directory=/boot/efi
    --bootloader-id=tuxedo --no-nvram`, which (Ubuntu's 2.12, as on the
    source) renews the fallback in `EFI/BOOT` itself; the fallback is
    shim, not a copy of GRUB, so nothing is copied over it (a fallback
    that is a copy of another system's loader, on a shared ESP, is kept
    instead, with `--no-extra-removable`: user, 2026-12-14,
    docs/design/sparky.md); both NVRAM
    entries made again by efibootmgr on the ESP's partition 2, iPXE first
    and "TUXEDO OS" last, so it is first in BootOrder;
  - LUKS2 is made again with its UUID and header geometry, opened under
    the source's name `crypt_dev_nvme0n1p3` whatever the new disk is
    called; key `none` asks for no key file's keyslot; `luks,discard` and
    BackShot1's `keyscript=` are crypttab options, restored with `/etc`
    and not acted on; the plan with the keyscript is the stock one's;
  - the VG `system` (PV UUID, `vgcfgrestore`), ext3 /boot with label BOOT
    and its UUID, the ESP with its volume ID and label EFI;
  - `update-initramfs -u -k all` (no swap, so no resume step), whose
    cryptroot hook takes the keyscript from the restored tree.
- `holt/src/scenarios/tuxedo.rs` (and its `DUMPS` entry, so fit.rs's
  all-dumps tests cover it): the install in small on `nvme0n1` (p1 BOOT
  ext3, p2 EFI, p3 CRYPT, VG `system`/`root`, fllclean's fstab and
  crypttab, the ISO's os-release, grub defaults and initramfs config, the
  rehearsal's ESP with its fallback and iPXE.efi, and both NVRAM
  entries). Tests: the read-back (the ESP's files, BOOTX64.EFI a copy of
  shim, both entries); the plan onto `nvme1n1` (order of luksFormat, open,
  pvcreate, vgcfgrestore; mkfs; update-initramfs, the one plain
  grub-install, update-grub, the two entries; no `--removable` option, no
  copy into EFI/BOOT, no grub-mkconfig); the same dump read as Ubuntu
  plans the same boot stage, with and without `--removable` (Debian-family
  probe); BackShot1's family D (the keyscript in the options, the same
  plan; with `--key-file` LUKS made and opened with it, no keyslot added
  or removed); refusals of 22.04, 26.04 and a `tuxedo-remix` at dump and
  load. Plus `osrel::tests::tuxedo`.

Restore output changes only for TUXEDO OS, which is now restored at all;
no other source's plan changes. It waits for the user's approval with
HoltTest and an fsmeta/judge comparison.

### What HoltTest and the judge comparison must show

- The dump of the rehearsal's install (tuxedo-bootstrap.sh's result):
  supported, `os.id` tuxedo, the crypttab entry `crypt_dev_<dev>p3` with
  `luks,discard` (and, after bs1-adopt, the keyscript), VG `system`, ext3
  /boot, and the ESP inventory as the rehearsal's (section "The
  result"): `EFI/BOOT/` with shim as BOOTX64.EFI, fbx64, mmx64 and
  iPXE.efi.
- The restore's ESP file for file as the source's: `EFI/tuxedo/`
  (shimx64, grubx64, mmx64, BOOTX64.CSV, grub.cfg), `EFI/BOOT/` (BOOTX64,
  fbx64, mmx64, iPXE) and `tuxedo/`; the NVRAM entries "TUXEDO OS"
  (`\EFI\tuxedo\shimx64.efi`) first in BootOrder and "iPXE WebFAI"
  (`\EFI\BOOT\iPXE.efi`).
- fsmeta/judge on /, /boot and the ESP: mode, owner, xattrs, ACLs, links
  and times as the source's, except the files the boot stage rewrites
  (`/boot/initrd.img-*`, `/boot/grub/grub.cfg`, `/boot/grub/x86_64-efi`,
  `EFI/tuxedo/*`), which are expected to differ only in content/time.
- The restored machine boots from `\EFI\tuxedo\shimx64.efi`, asks for
  the passphrase on the console (stock) or unlocks by the keyscript
  (family D, UNLOCK=drive), and reaches the desktop with no failed unit.

### Unsettled

- The unit tests ran on cinqcent (amd64; see the commits). The HoltTest
  guest is `make-tuxedo.sh`'s ("The farm guest (tuxedo)"), built and run by
  hand from the -wt copy, not registered; its golden plan comes with gate
  item 5.
- `/etc/initramfs-tools/conf.d/01-tuxedo` ends without a newline after
  `COMPRESSLEVEL=17` (section "Layout"); restored as it is, and
  update-initramfs reads it as the source did.

## The farm guest (tuxedo)

`testvm/make-tuxedo.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm
guest `tuxedo` from the bootstrap's own install, as `make-kubuntu.sh` builds
kubuntu2604 and `make-peppermint.sh` builds peppermint (os/peppermint). It
runs the rehearsal ("Rehearsal") in its guest mode: `TUXEDO_GUEST=NAME` and
`TUXEDO_GUEST_SETUP=FILE` (the farm's setup script). A rehearsal never sets
them, and its QEMU line, checks and boots are unchanged. The name has no
version: osrel.rs takes TUXEDO OS 24.04 only.

- **The install** goes onto a 32 GiB virtio disk (vda, serial BKOTUXTEST)
  with OVMF without Secure Boot (vm-run `--no-secure-boot`'s firmware,
  `OVMF_CODE_4M.fd` on a plain q35), and the host name NAME. tux-install.sh
  then names the partitions vda1 (BOOT), vda2 (EFI), vda3 (CRYPT) and the
  mapping `crypt_dev_vda3`: the "p" goes only into a name with "nvm" in it.
  fllclean's fstab and crypttab do not depend on the disk's kind, so the
  rehearsal's byte-exact checks apply unchanged.
- **The rescue boot** is the rehearsal's, with two more checks of the
  variable store: BootOrder starts with grub-install's
  `\EFI\tuxedo\shimx64.efi` entry, and tuxedo-webfai-grub's
  `\EFI\BOOT\iPXE.efi` entry is there.
- **Its first boot** is the disk alone, from NVRAM, on the rescue boot's
  store, with the passphrase typed blind on the keyboard (cryptroot asks on
  tty0). Unlike peppermint, the store is kept: the installer made NVRAM
  entries, and the Thinkpad boots through "TUXEDO OS", not through the
  fallback. Peppermint's first build fell into OVMF's shell (ac8b9f7a on
  os/peppermint) because its disk had no entry, so OVMF's own entry for it
  came after the shell. Nobara's had the same failure (a64c7972 on
  os/nobara). Here grub-install's entry is first in BootOrder, which the
  rescue boot checks. No boot of the guest has a bootindex (vm-run gives
  none to a disk with a serial), so OVMF keeps BootOrder as it is. The
  first boot runs the rehearsal's checks (`booted`, the layout, fllclean's
  tabs to the byte, the ESP, no installer package, SDDM, tester) on vda.
- **The setup script** then runs in bs1-adopt's place:
  - root and `tester` get one password (SHA-512), and
    `/root/tester-password` goes;
  - `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` goes after the
    installer's `GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"` in
    `/etc/default/grub`, once. The setup stops if that file has other than
    one such line, or if `grub.d` (90-tuxedo.cfg) then overrides it. Then
    update-grub. The last `console=` is where cryptroot asks, so later boots
    ask on ttyS0. `plymouth.enable=0` does nothing today (the image has no
    Plymouth) and keeps a Plymouth from an update off the prompt;
  - `systemctl set-default multi-user.target`, as for kubuntu2604. SDDM and
    Plasma stay installed.

  Nothing else changes: crypttab, fstab, the initramfs, the ESP and both
  NVRAM entries stay the installer's. There is no BackShot1 adopt and no
  drive or nodrive boot. The run prints `INSTALLED`.
- **The check boot** boots the guest as `vm-run-options` says, with
  `--snapshot`. `console-boot.py` types `console-passphrase` at
  `Please unlock disk crypt_dev_vda3:` on the serial port. The checks then
  run over SSH (`check-boot.txt`):
  - the boot finished with no failed unit;
  - the host name and os-release (`ID=tuxedo`, `VERSION_ID="24.04"`);
  - multi-user.target, and the command line with no `cryptdevice=`;
  - `/` ext4 on `system-root` over `crypt_dev_vda3` (LUKS2 on vda3),
    `/boot` vda1 ext3 and `/boot/efi` vda2;
  - crypttab is fllclean's line and nothing else;
  - BootCurrent is `\EFI\tuxedo\shimx64.efi`, and the iPXE entry is there;
  - the ESP: `EFI/BOOT/BOOTX64.EFI` is shim (`cmp` with
    `EFI/tuxedo/shimx64.efi`), with fbx64, mmx64 and iPXE.efi beside it;
  - ssh is enabled, root and tester have one password, and there is no
    `/root/tester-password`.

  It also prints `df -B1 / /boot /boot/efi`, which gives the HoltTest
  reservation ("HoltTest", below). If virt-fw-vars is there, it checks
  that `uefi-vars.fd` has an entry on a partition, which is ht1.sh's
  `GV_ENTRY`. Then the qcow2 snapshot `fresh-install` is taken.

The guest dir holds `tuxedo.qcow2`, `uefi-vars.fd`, `console-passphrase`,
`root-password`, `id_ed25519` (root's key) and `vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOTUXTEST --memory 4096`.

- `uefi-vars.fd` is the install's store: "TUXEDO OS" first, "iPXE WebFAI"
  last. In ht1.sh it is `GVARS` (`--no-secure-boot` and a store with an
  entry on a partition). The source and the restored disk each boot on a
  fresh copy of it, through "TUXEDO OS", as the Thinkpad boots. ht1.sh
  checks that both came through the same entry.
- The disk keeps its install serial, as kubuntu2604's and peppermint's do.
- 4 GiB of guest memory, as kubuntu2604. The install VM has 8 GiB.
- On a failure, `WORK_DIR/failed-<time>/` keeps the logs, screenshots,
  facts, `vars.fd`, the check boot's vm-run.log and the keys (mode 600), as
  make-nobara.sh does. The disk stays in WORK_DIR. The script stops with
  `make-tuxedo: ...`.

Like kubuntu2604, the guest needs a typed passphrase at every boot. ht1.sh,
vm-mount and load take `console-passphrase` as they do for that guest, with
nothing of their own. GRUB asks nothing. initramfs-tools' cryptroot asks
once, on the serial console.

**The build** runs under `--reserve 8 10`. The rehearsal passed under
`--reserve 7 9` on Copland ("Status"), with WORK_DIR in the RAM disk and the
disk on `/bkoscratch`, which is this layout. The RAM disk (`TMPDIR`) holds
the stick's copy of the test image, and the fake mybig512, which holds the
5.0 GB ISO, so about 5 GiB plus the image. Memory is the install VM's
8 GiB plus QEMU's overhead. Each figure gets 1 GiB of headroom, for a newer
rescue image. The 32 GiB disk (about 15 GiB written) goes to
`/bkoscratch/tuxedo-wt/vms/tuxedo`.

The ISO is on Clementi, whose RAM disk (9 GiB) can't hold the HoltTest
run. So the HoltTest host is picked first, and the guest is built there.

From Bigfoot (or any controller), in this worktree. The test image is
the rehearsal's `backotter-live-linux-dev.20261209.f5c0310-amd64.img`, from
the host's `~/backotter-work/images/linux/test/`. If the `ls` below
doesn't find it there, `scp -3` it from a host that has it into
`/bkoscratch/tuxedo-wt/inputs/` and give that path instead:

```
cd ~/git/backotter-os-tuxedo
H=$(testvm/pick-host --reserve 22 4 --needs rescuer-uefi --needs debs) && echo "$H"
C=$(. testvm/hosts.sh; hosts_get clementi ssh)
IMG=backotter-live-linux-dev.20261209.f5c0310-amd64.img
ssh "$H" "df -h /bkoscratch /mnt/bko-ram; ls -l ~/backotter-work/images/linux/test/$IMG"
rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/tuxedo-wt/
ssh "$H" 'mkdir -p /bkoscratch/tuxedo-wt/inputs /bkoscratch/tuxedo-wt/vms'
scp -3 "$C":/bkoscratch/rebuild-inputs/tuxedo/TUXEDO-OS-202610191505.iso "$H":/bkoscratch/tuxedo-wt/inputs/
ssh "$H" 'cd /bkoscratch/tuxedo-wt/inputs && echo "25d5db9daceea96d332fea826f166890615abfd5f93b943019330e911bd19f26  TUXEDO-OS-202610191505.iso" | sha256sum -c'
ssh "$H" "cd ~/backotter-work &&
  WEAR_TAG=tuxedo:guest setsid -f ./cmp-run.sh --reserve 8 10 env TMPDIR=/mnt/bko-ram \
    ~/backotter-work/tuxedo-wt/testvm/make-tuxedo.sh tuxedo \
    /bkoscratch/tuxedo-wt/inputs/TUXEDO-OS-202610191505.iso \
    ~/backotter-work/images/linux/test/$IMG \
    /bkoscratch/tuxedo-wt/vms/tuxedo \
    >/bkoscratch/tuxedo-wt/make-tuxedo.log 2>&1 </dev/null"
ssh "$H" 'tail -n 3 /bkoscratch/tuxedo-wt/make-tuxedo.log'    # once it has finished
```

- `TMPDIR` goes inside the reservation, because cmp-run.sh's `sudo -E`
  drops it.
- The install reaches TUXEDO's archive (openssh-server) through QEMU's user
  network.
- It ends with `Done: /bkoscratch/tuxedo-wt/vms/tuxedo/tuxedo.qcow2`, or
  with `make-tuxedo:` and the log to read. On a failure, read `install.log`
  and `failed-*/` in the guest dir with grep and tail, never whole. Move
  the dir away before a rebuild: the script refuses an existing
  `tuxedo.qcow2`.
- The guest is not published and not registered. It lives only in
  `/bkoscratch/tuxedo-wt/vms/tuxedo` on that host. `/bkoscratch/*-wt` is
  under janitor-rules.tsv (21 days).

## HoltTest (HoltTest1 from the -wt copy)

ht1.sh finds the guest as it found peppermint (os/peppermint,
docs/design/peppermint.md "HoltTest"). It reads everything from
`$W/vms/GUEST/`, with `W=/home/m/backotter-work`: `GUEST.qcow2`,
`vm-run-options` (`--guest-vars` becomes GVFROM and GVARS), `id_ed25519`, and
`console-passphrase`. It reads no vm-store, classes.json or README. A link
`~/backotter-work/vms/tuxedo` to the built dir is enough. vm-store's `link`
leaves a link to somewhere else alone, and `publish --changed` takes no dir
without an `image-state`. ht1.sh runs from the copy, so its `T` is the
copy's testvm/ (vm-run, vm-mount, fsmeta.py, judge.py). A UEFI source is
rebuilt from `rescuer-uefi.qcow2` and `bin/`'s debs, which the pick-host
above checked (`--needs`).

**The reservation: `--reserve 22 4`, an estimate.** ram-size.sh has no row
for `tuxedo` and would say D 6, far too small. The figures:

- pikaos4-luks (LUKS, 11G in `/`) peaked at 14.1 GiB, 1.28 times its use.
  kubuntu2604's row (an Ubuntu Calamares install, about 11 GiB) is D 18.
- TUXEDO's single 5.0 GB squashfs is the live system that rsync copies.
  fllremovevirt, the NVIDIA purge and the calamares purge take some of it
  off, which leaves an estimated 13 to 15 GiB in `/` and `/boot`.
- So with U the GiB used in `/` and `/boot` (the build's `check-boot.txt`,
  its `df`): D = ceil(1.10 x 1.3 x U + 0.25). 22 covers U up to 15. If the
  df says more, raise D by that rule before the run.
- M 4, as for every 4 GiB guest.
- D 22 is over the small hosts' RAM disks, which is why pick-host asked for
  it above and the guest is built on a big host.
- The run's peak (`report.txt`) replaces the estimate.

**This branch's bko-holt** is needed, because the promoted one refuses
`ID=tuxedo` (section "bko-holt"). It is built on the host from the copy's
`holt/` by `build-holt.sh linux` (Rust 1.94.1 via rustup):

```
ssh "$H" 'mkdir -p /mnt/bko-ram/tuxedo-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:tux1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/tuxedo-holt \
    HOLT_SRC=$HOME/backotter-work/tuxedo-wt/holt HOLT_OUT=/bkoscratch/tuxedo-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/tuxedo-wt/holt-logs ~/backotter-work/tuxedo-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/tuxedo-holt'
ssh "$H" 'ls -l /bkoscratch/tuxedo-wt/holt-bin/bko-holt'
```

**The run.** This links the guest and starts ht1.sh with all four phases.
`HT_PORT` is a free by-hand port from 2690 to 2699 (2695 here), and `tux1`
is the run's name:

```
ssh "$H" 'test -e ~/backotter-work/vms/tuxedo || ln -sn /bkoscratch/tuxedo-wt/vms/tuxedo ~/backotter-work/vms/tuxedo
  cd ~/backotter-work && WEAR_TAG=ht1:tux1:tuxedo HT_PORT=2695 HT_HOLT=/bkoscratch/tuxedo-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 22 4 sudo -E ~/backotter-work/tuxedo-wt/testvm/holttest1d/ht1.sh tuxedo tux1 \
    >/bkoscratch/tuxedo-wt/ht1-tux1.log 2>&1 </dev/null'
ssh "$H" 'tail -n 1 /bkoscratch/holttest1d/tux1/tuxedo/report.txt'    # once it has finished
```

Its records end up in `/bkoscratch/holttest1d/tux1/tuxedo/`: `report.txt`,
whose last line is `RESULT:`, plus `logs/`, `dumps/` and the fsmeta records.

- Like any by-hand ht1.sh run, it writes a HoltTest1 row (rule test1) to
  that host's Test2 ledger. No Test2 cell plans or reads it.
- Remove the `vms/tuxedo` link when done, unless the main machine
  publishes the guest.

**What the comparison must show for TUXEDO.** ht1.sh's verify phase makes
it. `logs/fsmeta-compare.txt` is the raw comparison of the source's and
the restored disk's files. `logs/fsjudge.txt` is `judge.py fs`, whose
`boot stage (WHY): N: PATHS` lines say what each BOOT_STAGE rule excused.
`logs/judge.txt` compares the two boots' dumps. The user approves
`report.txt`, `logs/fsjudge.txt` and `logs/judge.txt`. To rerun them on the
records:

```
K=/bkoscratch/holttest1d/tux1/tuxedo
python3 testvm/holttest1d/judge.py fs testvm/compare/fsmeta.py $K/src-meta.json.zst $K/dst-meta.json.zst
python3 testvm/holttest1d/judge.py $K/dumps/src.json $K/dumps/dst.json
```

- **fsmeta: 0 differences.** The boot stage may excuse only these, under
  the existing rules (no judge rule for TUXEDO, and judge.py stays as it
  is):
  - `/boot/initrd.img-*`: rebuilt by update-initramfs, content and times;
  - `/boot/grub/**` (grub.cfg, grubenv, x86_64-efi): rewritten by
    grub-install and update-grub, on the ext3 `/boot`;
  - `EFI/tuxedo/*` and the fallback `EFI/BOOT/{BOOTX64.EFI,fbx64.efi,mmx64.efi}`:
    rewritten by load's one `grub-install --bootloader-id=tuxedo --no-nvram`,
    which on Ubuntu's 2.12 is expected to renew the fallback too (if it
    doesn't, those three stay identical, which passes as well). The rule
    `esp_stage` excuses times, and the restored packages' bytes, only.
    Contents should be byte-identical (no shim or GRUB upgrade since the
    install), so only mtimes move;
  - `var/lib/initramfs-tools`, `var/log/bko-holt`, `/boot` and `var/log`'s
    directory times.
- **What no rule excuses, and must not change:**
  - a mode, owner or missing file anywhere. The initrds keep the source's
    mode: update-initramfs runs in the restored system with its own umask;
  - `EFI/BOOT/iPXE.efi`, which grub-install never writes. It must not
    appear in a `boot stage` line, and is identical, times included;
  - the GRUB theme in the ESP's `tuxedo/` (outside `EFI/`): identical;
  - `EFI/BOOT` holds the source's four names and `EFI/tuxedo` its five,
    and there is no `EFI/ubuntu` or other new loader directory (a DIFF since
    2026-12-23). A new loader in those two is excused as "extra", so check
    the `boot stage` lines and `load.log`;
  - `/etc` (crypttab, fstab, `grub.d/90-tuxedo.cfg`,
    `initramfs-tools/conf.d/01-tuxedo` without its final newline): as the
    source's.
- **judge (dumps): 0 differences.** Ignored are the fields every run
  ignores: usage counters, the ESP files' sizes and the rebuilt initrd's
  size, and the times. The dump must keep `os.id` tuxedo, crypttab's
  `crypt_dev_vda3` line with `luks,discard`, the VG `system`/`root`, the
  ext3 `/boot` labelled BOOT with its UUID, the ESP labelled EFI with its
  volume ID, and the LUKS2 UUID.
- **The boots.** The restored disk boots alone on a fresh copy of
  `uefi-vars.fd`, the passphrase typed at cryptroot's prompt. The
  report's line `the restored disk booted through the source's NVRAM
  entry` must name `\EFI\tuxedo\shimx64.efi`, as the source's
  `source booted through its own NVRAM entry` line does. Then health and
  boot state (systemd's units) as the source's.
- **What ht1 does not test.** Load runs with `--no-nvram` in ht1, so the
  two NVRAM entries (TUXEDO OS first in BootOrder, iPXE WebFAI) that load
  makes on a real machine are not made here. The restored boot uses the
  source's store. The entries' order is the scenario's test
  (`scenarios/tuxedo.rs`). The g3 run made them for real: TUXEDO OS
  first, then iPXE WebFAI.

**What only the main machine can do** (an OS branch publishes and
registers nothing):

- Build the guest on Chopin's build dir, or take this one, and
  `vm-store publish tuxedo` through Chopin. Then, on Cinqcent, remove the
  by-hand link `~/backotter-work/vms/tuxedo` (the link only) and run
  `vm-store link tuxedo`: link refuses to replace a link to somewhere else,
  and the janitor's 21 days on `/bkoscratch/*-wt` would leave it dangling.
- Register it:
  - `testvm/rebuild-one.sh`: the recipe `tuxedo) cmd=(asm
    $T/make-tuxedo.sh tuxedo "$SRC/TUXEDO-OS-202610191505.iso"
    $IN/tuxedo-rescue/rescue-test.img "$W") ;;`, reserve 8 10, and its
    place in the desktop case list.
  - `testvm/test2/classes.json`: the holt families and the UEFI list.
  - `testvm/test2/holt/spec.json`: an entry like kubuntu2604's (kind
    linux, firmware uefi, `console-boot.py`), and
    `testvm/test2/guest/spec.json`.
  - `testvm/test2/estimates.tsv`: holt and guest rows.
  - `testvm/holttest1d/ram-sizes.tsv`: a row of D 22 and M 4 until
    measured, or tux1's peak by the rule. This is plumbing: it makes the
    canaries due.
  - The holttest1d README's row, and
    `testvm/test2/batches/holttest1all.batch`.
  - `testvm/test2/holds.json` until its corpus dump is added
    (`holt/tests/corpus/README.md`).

## To do

Branch: `os/tuxedo` (worktree `~/git/backotter-os-tuxedo`), cut 2026-12-12
from `origin/main`, by the OS-branch flow (docs/os-branches.md). Gate, in
order:

1. Design doc with sources, layout and unverified assumptions. Done.
2. QEMU rehearsal of the bootstrap and BackShot1. Done: PASS 2026-12-11
   (Copland, 53 checks).
3. bko-holt support: done (8f89415b, 6ac8f0f3; section
   "bko-holt": the `SUPPORTED` row, `update-grub` by its ID, the fallback
   renewed as on Ubuntu, `scenarios/tuxedo.rs`).
4. Adversarial review of every `holt/src` change (High effort). Done:
   its findings (the generic no-fallback probe) fixed in 6ac8f0f3.
5. HoltTest of the restore and an fsmeta/judge comparison; the user
   approves. Guest built on Cinqcent 2026-12-12 (12G, 9.9 GiB used in / and
   /boot). HoltTest1 tux1 PASS on Cinqcent 2026-12-12 under
   `--reserve 16 4` (the D rule gives 15; RAM-disk peak 15.3 GiB, so use
   17 next time), run dir `cinqcent:/bkoscratch/holttest1d/tux1/tuxedo`,
   Test2 ledger row cinqcent-20261212T161912Z-9562b5f1:
   - load's six stages PASS; the restored disk boots by itself through the
     source's NVRAM entry `\EFI\tuxedo\shimx64.efi`, boot state running,
     crypt_dev_vda3 open, fstab's three mounts (no swap, as the source);
   - fsmeta: 0 differences, 306 from the boot stage (291 /boot/grub, 8 ESP
     loaders incl. EFI/BOOT's renewed shim/fbx64/mmx64 and EFI/tuxedo,
     the initrd rebuilt, var/log/bko-holt, var/tmp);
   - judge (dumps): 0 differences, 12 ignored of 782 fields (initrd size,
     mkfs/VG creation times, usage, the VG's seqno and host, dump time).
   Approved by the user 2026-12-13 (`report.txt`, `logs/fsjudge.txt`,
   `logs/judge.txt`). Done.
6. The real-hardware run (BackShot1). Done on g3, not the A100, as the user
   chose: PASS 2026-12-13 (section "Real run"). The user, 2026-12-13: it
   counts as the gate's A100 run.
7. The row in `docs/design/bs1-all.md` (53) and a memory note: done.
   `origin/main` merged in 2026-12-13 (six conflicts, both sides kept; holt
   suite 1765 passed, 0 failed, 9 ignored). Ready to merge.
