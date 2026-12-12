# TUXEDO OS on the Thinkpad (A100): bootstrap, then BackShot1

Status 2026-12-11: scripts written; QEMU rehearsal PASS, the A100 not touched.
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
- **Unlocking** is typed on the console; the image has no Plymouth.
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

- Stage `tuxedo-bootstrap.sh` and the ISO in `backshot1/tuxedo/` on
  mybig512, next to `keys/`.
- Boot the rescue stick, mount mybig512 at `/mnt/bs1-backup`, then run
  `bash /mnt/bs1-backup/backshot1/tuxedo/tuxedo-bootstrap.sh
  S7XMNF0Y787118 /mnt/bs1-backup/backshot1/tuxedo/TUXEDO-OS-202610191505.iso
  /mnt/bs1-backup/backshot1/keys thinkpad`. It ends with
  `BKO-TUXEDO-INSTALL-OK`.
- Then follow the same BackShot1 steps as for Kubuntu.

## bko-holt

Written 2026-12-12 on `os/tuxedo`; awaiting adversarial review, HoltTest
and the fsmeta/judge comparison (gate items 4 and 5).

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
    shim, not a copy of GRUB, so nothing is copied over it; both NVRAM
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

- The unit tests ran on cinqcent (amd64; see the commits). No HoltTest
  guest for TUXEDO is registered yet (the bootstrap's image would be its
  source); that, and its golden plan, come with gate item 5.
- `/etc/initramfs-tools/conf.d/01-tuxedo` ends without a newline after
  `COMPRESSLEVEL=17` (section "Layout"); restored as it is, and
  update-initramfs reads it as the source did.

## To do

Branch: `os/tuxedo` (worktree `~/git/backotter-os-tuxedo`), cut 2026-12-12
from `origin/main`, by the OS-branch flow (docs/os-branches.md). Gate, in
order:

1. Design doc with sources, layout and unverified assumptions. Done.
2. QEMU rehearsal of the bootstrap and BackShot1. Done: PASS 2026-12-11
   (Copland, 53 checks).
3. bko-holt support: written, awaiting review/HoltTest (section
   "bko-holt": the `SUPPORTED` row, `update-grub` by its ID, the fallback
   renewed as on Ubuntu, `scenarios/tuxedo.rs`).
4. Adversarial review of every `holt/src` change (High effort).
5. HoltTest of the restore and an fsmeta/judge comparison; the user
   approves.
6. The A100 run (BackShot1), only after the user says so, on the disk
   serial the user confirms.
7. The row in `docs/design/bs1-all.md`, a memory note, "ready to merge".
