# Linux Mint 27 "Adrien" (Xfce) in bko-holt

2026-12-20. Linux Mint 27 joins bko-holt's supported Linux list on branch
`os/mint` (docs/os-branches.md), beside Linux Mint 22. Mint 27 sits on
Ubuntu 26.04 ("resolute"), but it keeps initramfs-tools where Ubuntu 26.04
moved to dracut. Its installer is no longer Ubiquity: it is Mint's own
**live-installer**, the Python installer LMDE has used.

**Status (2026-12-20):**

- Done: the design doc (this file), the `SUPPORTED` row, unit tests, and a
  scenario.
- Not written: a bootstrap. See "A bootstrap", below.
- Not run: a QEMU rehearsal, a HoltTest, a BackShot1 run, and an adversarial
  review of the `holt/src` change.

Every fact below comes from reading the ISO's files without root. Nothing
was installed or booted.

## The ISO

- `linuxmint-27-xfce-64bit.iso`: 3271557120 bytes, sha256
  `fe25a1fd43be35ca11634d9c4f351900d5dabc31599d89924eada674b9b8ff25`. That
  matches the release's `sha256sum.txt`. The detached signature
  `sha256sum.txt.gpg` was **not** checked: no Mint signing key was at hand.
- Download: from the kernel.org mirror (linuxmint/stable/27/), and the same
  file from ftp.fau.de (8 ranged requests, concatenated, then checked against
  the sum). Copy: `~/backotter-work/mint27-inputs/fau/linuxmint-27-xfce-64bit.iso`
  on the machine that did this work.
- The live root is `casper/filesystem.squashfs`, at ISO byte offset 15538176
  (LBA 7587). It was read with `unsquashfs -o 15538176` into
  `~/backotter-work/mint27-inputs/x/sq/root`.
- Pool debs (ubiquity, oem-config, grub-efi-*, shim-signed, base-files) are
  unpacked under `x/debs`.

## Verified facts about the image

- **os-release.** `/etc/os-release` is a link to `../usr/lib/os-release`,
  which has:

  ```
  NAME="Linux Mint"
  VERSION="27 (Adrien)"
  ID=linuxmint
  ID_LIKE="ubuntu debian"
  PRETTY_NAME="Linux Mint 27"
  VERSION_ID="27"
  VERSION_CODENAME=adrien
  UBUNTU_CODENAME=resolute
  ```

  It also sets `LOGO=ubuntu-logo`. `lsb-release` has `DISTRIB_ID=LinuxMint`
  and `DISTRIB_RELEASE=27`. `debian_version` is `forky/sid`.
- **Initramfs.** initramfs-tools 0.151ubuntu1 and cryptsetup-initramfs
  2:2.8.4-1ubuntu4. There is no `dracut` package, only `dracut-install`
  (which initramfs-tools does not use). `initramfs.conf` has `MODULES=most`
  and `COMPRESS=zstd`; `conf.d/cryptsetup` has `CRYPTSETUP=yes`. There is no
  dpkg diversion of `update-initramfs` in the image.
- **Kernel.** `linux-image-7.0.0-48-generic` (7.0.0-48.48). The squashfs's
  `/boot` already holds `vmlinuz-7.0.0-48-generic` and an `initrd.img`. That
  initrd is the same size as `casper/initrd.lz`, so it is the casper one.
- **GRUB in the squashfs.** `grub-pc`, `grub-pc-bin` and `grub2-common`,
  version 2.14-2ubuntu2.1. There is no `grub-common` package: bko-holt's
  `grub_install_version` reads `grub2-common` first.
- **GRUB in the pool.** The pool holds the EFI packages, which the installer
  `dpkg -i`s on a UEFI machine:
  - grub-efi-amd64-bin and grub-efi-amd64-unsigned 2.14-2ubuntu1;
  - grub-efi-amd64-signed 1.215+2.14-2ubuntu1;
  - shim-signed 1.59+15.8-0ubuntu2.
- **`/etc/default/grub`.** `GRUB_DISTRIBUTOR` is
  `` `( . /etc/os-release && echo ${NAME} )` ``, the default command line is
  `quiet splash`, and the menu is hidden with a timeout of 0.
  `/etc/default/grub.d/50_linuxmint.cfg` overrides that with
  `GRUB_DISTRIBUTOR="Ubuntu"` and `GRUB_DISABLE_OS_PROBER=false`. So
  grub-install's bootloader id is `ubuntu`: the ESP gets `EFI/ubuntu`, and
  the NVRAM entry is labelled `ubuntu`, as on Ubuntu and Mint 22.
- **Menu titles.** `/etc/linuxmint/info` has
  `GRUB_TITLE=Linux Mint 27 Xfce`.
  `ubuntu-system-adjustments/systemd/adjust-grub-title` rewrites grub.cfg's
  titles to it at boot, and live-installer runs it once too.
- **Storage tools.** lvm2 2.03.31, btrfs-progs 6.17.1, xfsprogs 6.18.0,
  dosfstools 4.2, e2fsprogs 1.47.2, efibootmgr 18, os-prober 1.84, mokutil
  0.7.2, sbsigntool.
- **Other packages.** systemd 259.9, casper 26.04.2, avahi-daemon,
  openssh-client, plymouth.
- **No SSH server.** `openssh-server` is **not** in the image, and not in
  the pool either. BackShot1 needs it: bs1-adopt installs it with apt,
  which needs the network.
- **The image's crypttab** is only a header line.
- **Ubiquity is still in the pool.** The pool holds
  `ubiquity_26.04.0+mint20` and `oem-config`. The desktop's "Install Linux
  Mint" launcher runs `sudo /usr/bin/live-installer`. Nothing found here
  says what the Ubiquity debs are for: perhaps OEM installs.

## The installer: live-installer 2026.12.14.1

The code is in `/usr/lib/live-installer` (`installer.py`, `partitioning.py`,
`main.py`). Its "automated" path is what a person gets from "Erase disk and
install Linux Mint", with "Encrypt" ticked. In installer order, on a UEFI
machine:

1. **Partition table.** `parted -s DISK mklabel gpt`, then
   `parted --script --align optimal` for each partition:

   | Partition | Start–end | GPT name | Contents |
   |---|---|---|---|
   | p1 | 1 MiB – 514 MiB | `EFI System Partition` | `mkfs.vfat -F 32`, `boot` flag on |
   | p2 | 514 MiB – 2562 MiB | none | `mkfs.ext4 -F`, mounted at `/boot` |
   | p3 | 2562 MiB – 100% | none | LUKS2, then ext4 for `/` |

   With BIOS firmware, a 1 MiB `bios_grub` partition comes first.
2. **LUKS on p3.** It runs `mkfs.ext4 -F` on the partition first. Then:
   - `cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512 --key-file -`
     with the passphrase on stdin. That gives cryptsetup 2.8's LUKS2
     default, with argon2id as the key's PBKDF.
   - `cryptsetup luksOpen --key-file - DEV cryptroot`.
   - `mkfs.ext4 -F /dev/mapper/cryptroot`.

   There is **no LVM**, and no swap partition.
3. **Mounts.** `/dev/mapper/cryptroot` on `/target`, then p2 on `/boot`, then
   p1 (vfat) on `/boot/efi`.
4. **The swapfile.** `fallocate -l SIZE /target/swapfile`, `chmod 600`,
   `mkswap`. The size is the UI's recommendation. Let RAM be the memory size
   and SPACE be a tenth of the root file system:
   - A laptop (a system battery, or a portable DMI chassis type) with
     RAM × 1.1 ≤ SPACE gets RAM × 1.1.
   - Anything else gets min(√(RAM in GiB) GiB, SPACE).

   The result is rounded down to 100 MB, with a floor of 256 MB.

   When the swapfile is at least the RAM, live-installer writes
   `/etc/default/grub.d/62_live-installer-resume.cfg`. It adds to
   `GRUB_CMDLINE_LINUX_DEFAULT`:
   - `resume=UUID=<root fs UUID>`;
   - `resume_offset=<the file's first physical block, from filefrag>`.

   **On x13 (a laptop, 16 GB RAM, a large disk) this is the expected
   case.**
5. **Copy.** `rsync --archive --no-D --acls --hard-links --xattrs` of the
   live root, excluding `home/* dev/* proc/* sys/* tmp/* run/* mnt/*
   media/* lost+found source target`. Then the bind mounts, and casper's
   `vmlinuz`/`initrd.lz` are copied to `/boot/vmlinuz-$(uname -r)` and
   `/boot/initrd.img-$(uname -r)`.
6. **Live packages removed.** `apt-get remove --purge` of the live
   manifest's remove list. That list includes casper, live-installer,
   mint-live-session, **fdisk**, **gparted** and boot-repair, plus unused
   language packs. Then the live leftovers are deleted.
7. **The user.** `adduser --disabled-password --gecos`, its groups (adm,
   sudo, lpadmin, sambashare and the rest), then `chpasswd`. `passwd -dl
   root`. LightDM's `greeter-hide-users=false`.
8. **fstab**, written exactly so, with UUIDs:

   ```
   #### Static Filesystem Table File
   # /dev/mapper/cryptroot
   UUID=R /  ext4 errors=remount-ro 0 1
   # /dev/nvme0n1p2
   UUID=B /boot  ext4 errors=remount-ro 0 1
   # /dev/nvme0n1p1
   UUID=E /boot/efi  vfat umask=0077 0 1
   # /swapfile
   /swapfile none   swap sw 0 0
   ```

   **crypttab:** `cryptroot   UUID=<LUKS UUID>   none   luks,discard,tries=3`.
9. **System settings.** Host name, hosts, the locale (`locale.gen`,
   `update-locale`), the time zone link.
   - The language's l10n debs are installed from the pool; for en_US there
     are none.
   - Language support comes from the network; it is skipped for en_US.
   - mint-drivers runs: Broadcom, and NVIDIA from the network.
   - The keyboard: console-setup and `/etc/default/keyboard`, then
     `setupcon --save-only`.
   - NetworkManager and Bluetooth settings are copied in, then
     `mint-adjust.py` runs.
10. **Unlocking.**
    - `/etc/initramfs-tools/modules` gets `aes-i586 aes_x86_64 dm-crypt
      dm-mod xts` and the GPU modules.
    - `/etc/default/grub.d/61_live-installer.cfg` sets
      `GRUB_CMDLINE_LINUX="cryptdevice=UUID=<LUKS UUID>:cryptroot
      root=/dev/mapper/cryptroot"`. initramfs-tools ignores `cryptdevice=`
      (only mkinitcpio's encrypt hook reads it), and the
      `root=/dev/mapper/cryptroot` after GRUB's own `root=UUID=` wins.
    - `/etc/tmpfiles.d/encrypted-swap.conf` writes `shutdown` to
      `/sys/power/disk`.
11. **GRUB, on a UEFI machine.**
    - `dpkg -i` of the four pool debs, then `/var/lib/shim-signed/mok/*` is
      removed.
    - `grub-install --force --target=x86_64-efi /dev/DISK`. This runs with
      efivarfs present, so it **does** make the NVRAM entry `ubuntu` for
      `\EFI\ubuntu\shimx64.efi`. Ubuntu's grub-install also fills
      `EFI/BOOT` (shim as `BOOTX64.EFI`, `fbx64.efi`, `mmx64.efi`).
    - `apt-get remove --purge memtest86+`.
    - `update-grub`. If no "Linux Mint" entry shows up, `grub-mkconfig` runs
      again until one does.
    - `adjust-grub-title`.

    grub-pc stays installed beside the signed EFI packages. Nothing installs
    the `grub-efi-amd64` package.
12. **The initramfs.** `update-initramfs -t -u -k all`. With LUKS it then
    deletes `/usr/share/initramfs-tools/hooks/live` and runs
    `update-initramfs -u -k all` again.
13. **Cleanup.** A sha1sum file, `dpkg --configure -a`, the cdrom line
    removed from the apt sources, `apt-get autoremove`, and the logs moved to
    `/var/log/installer`. Then it unmounts. The LUKS mapping is left open.

On a machine with an en_US locale and no Broadcom or NVIDIA hardware, no step
needs the network.

The result, on BackShot1's terms, is **family D**:
- initramfs-tools' cryptroot asks for the passphrase once, behind Plymouth;
- `/boot` is not encrypted, so GRUB asks nothing;
- bs1-luks can make it hands-free with its keyscript, as for Mint 22.3
  (`lib-mint` in `bs1-all/rows.json`).

The difference from Mint 22.3 (Ubiquity) is the layout:
- Mint 22.3: LUKS1 holding an LVM VG `vgmint` with root and swap LVs, and an
  ext4 /boot;
- Mint 27: LUKS2 holding ext4 /, a swapfile, and an ext4 /boot.

## bko-holt

- **The `SUPPORTED` row** `("linuxmint", "27", "Linux Mint 27")` in
  `holt/src/osrel.rs`. It matches by the major version, so 27.1 and later
  27.x point releases match too.
  - VERSION_IDs 23, 26 and 28 are refused, with the "this is Linux Mint 27"
    hint.
  - LMDE also has `ID=linuxmint`, but its VERSION_IDs (6, 7) never reach 22
    or 27, so it stays refused.

  Tests: `osrel::tests::mint27`.
- **Nothing else changed.** Everything a Mint 27 restore needs is already
  generic, and each piece already works for another system:

  | Mint 27 needs | Already used by |
  |---|---|
  | initramfs-tools on an Ubuntu 26.04 base | Linux Lite 8.2 |
  | Ubuntu's GRUB 2.14 and shim in `EFI/ubuntu` (`EFI_UBUNTU_IDS` has `linuxmint`) | Mint 22 |
  | `grub_install_version` from `grub2-common` | (generic) |
  | a LUKS2 root without LVM, opened under its own name `cryptroot` | (generic) |
  | an ext4 /boot | (generic) |
  | a swapfile | (generic) |
  | the hibernation note and refusal (`resume_offset_note`, `swap_refused`) | (generic) |

  The scenario's plan test shows the plan is the same as for the same dump
  relabelled Ubuntu 26.04.

  **No existing OS's restore output changes:** the diff adds one row, tests
  and a scenario.
- **Scenario `holt/src/scenarios/mint27.rs`.** It builds live-installer's
  tree on nvme0n1:
  - the ESP, ext4 /boot, and LUKS2 holding ext4 /;
  - the swapfile;
  - the `ubuntu` NVRAM entry;
  - the exact fstab and crypttab;
  - grub.d `50`, `61` and, for the laptop variant, `62`;
  - the dpkg package set;
  - `/proc/cmdline`.

  Tests:
  - `mint27_read_back`: the dump reads all of that back.
  - `mint27_plan`: LUKS2 is made again with its UUID; then plain
    `update-initramfs -u -k all`, `grub-install --target=x86_64-efi
    --bootloader-id=ubuntu --no-nvram`, `update-grub`, and the `ubuntu`
    entry. Nothing for BIOS, and no dracut.
  - `mint27_laptop_hibernation`: holt warns that hibernation breaks, and
    `--reformat /=btrfs` is refused.
  - `mint27_backshot1_keyscript`: bs1-luks's keyscript in crypttab is kept.
  - `mint27_refusals`: 26, 28 and 7 are refused at dump and at load.

  The scenario is also in `DUMPS`, for the fit tests.
- **Tests.** `testvm/holt-warm test mint1`: green. 2205 passed, 0 failed, in
  the lib run, and every other test binary passed too.

## BackShot1 for Mint 27: what to expect

- **Unlocking: family D.** bs1-adopt's bs1-luks puts the keyscript into
  crypttab's `cryptroot` line and makes the initramfs again. It is the same
  path as Mint 22.3. Not yet run on Mint 27.
- **Hibernation on a laptop (x13).**
  - If live-installer finds a laptop and room, the swapfile is RAM × 1.1 and
    `resume_offset=` is on the kernel's command line.
  - A plain restore remakes the file system, so the restored system's
    swapfile has a new offset. holt notes that **hibernation is broken until
    the offset is fixed by hand**. The system still boots. This is existing
    behaviour, the same for every swapfile system.
  - holt **refuses** `--reformat /=btrfs` on such a source (`swap_refused`).
    That is BackShot1's R3 round. A run on x13 will have R3 refused unless
    the swapfile is made smaller than the RAM at install time (the UI's
    "Swapfile size"), or R3 is skipped.
  - **The user decides** which.
- **SSH.** The image has no openssh-server. bs1-adopt installs it with
  `apt-get install -y openssh-server` (it needs the network), together with
  the other tools it adds. An offline bootstrap would have to bring the debs
  itself, as deepin-bootstrap.sh does.
- **Removed tools.** The installed system has no fdisk or gparted
  (live-installer purges them). BackShot1 does not use them; bko-holt's load
  runs from the stick.
- **bs1-all.** A Mint 27 row belongs beside `lib-mint`, once a run passes.

## A bootstrap

No `testvm/realworld/mint27-bootstrap.sh` was written. The pattern for one is
clear:
- `linuxlite-bootstrap.sh` replays Calamares on an Ubuntu 26.04 casper
  squashfs, chrooted into from the rescue stick;
- `linuxlite-bootstrap-qemu.sh` rehearses it;
- `testvm/test2/tests/` holds the unit tests.

live-installer's automated path is shorter than Calamares', and every
command it runs is listed above. It is not written because the gate
requires a QEMU rehearsal of the bootstrap on a KVM host, and none could
run here. An untested script of about 600 lines that erases a disk, plus a
rehearsal script of about 550 lines, should not go onto a testbed unseen.

**What the script must replay** (steps 1–13 above), with the usual
BackShot1 contract. Its usage line would be `SERIAL ISO KEYS_DIR HOSTNAME`,
the same as linuxlite-bootstrap.sh:
- **Disk choice and the live root.** The disk is chosen by serial only, with
  the same guards. The live root is the ISO's squashfs under a tmpfs
  overlay; the target is mounted at the live root's `/target`.
- **Partitions** with the live root's `parted`, `mkfs.vfat`, `mkfs.ext4`
  and `cryptsetup`, exactly as step 1. The LUKS passphrase is read from
  `KEYS_DIR/disk-passphrase` on stdin.
- **The swapfile size** from the stick's RAM and its laptop test. On x13 it
  is RAM × 1.1, and the resume drop-in is written. Alternatively, a flag
  for a smaller swapfile, if the user wants R3 to run.
- **The rsync** with live-installer's options and excludes, then the
  kernel and initrd copy, then the purge of the remove manifest. The list
  is in the ISO's `casper/filesystem.manifest-remove`.
- **The user** `tester`, with a random password in `/root/tester-password`.
  Root locked.
- **The written files:** fstab, crypttab, host name and hosts, the locale
  and time zone, the keyboard, the initramfs `modules`, grub.d `61` (and
  `62`), and `tmpfiles.d/encrypted-swap.conf`.
- **GRUB:** the four pool debs `dpkg -i`'d, the mok files removed,
  `grub-install --force --target=x86_64-efi DISK` with efivarfs (so the
  NVRAM entry `ubuntu` is made, as by the installer), memtest86+ purged,
  `update-grub` with os-prober off while building (a deviation, as in the
  other bootstraps), then `adjust-grub-title`.
- **The initramfs:** `update-initramfs -t -u -k all`, then remove the
  `live` hook and run `update-initramfs -u -k all`.
- **BackShot1's SSH.** openssh-server's debs, which the ISO lacks: fetched
  once with the network and kept beside the ISO with a SHA256SUMS
  (deepin-bootstrap.sh's way). Then root by key, the fixed host key, and
  avahi enabled.
- **Checks:** the passphrase in no file of the target; the initramfs's
  `cryptroot/crypttab` names `cryptroot`. Then close the mapping. Prints
  `BKO-MINT27-INSTALL-OK`.

**The `-qemu` rehearsal** would follow linuxlite-bootstrap-qemu.sh:
- a blank NVMe disk with serial BKOMINTTEST and a fake mybig512;
- OVMF with Secure Boot supported but off;
- one passphrase typed blind behind Plymouth (initramfs-tools, family D;
  GRUB asks nothing);
- then bs1-adopt, and boots with the drive unlocking.

QEMU shows no battery, so the laptop path (the resume drop-in) is only
reached with a fake chassis type (`-smbios type=3,...`).

**Without a bootstrap: the user's own install** (README "Asking for a run",
option 3):
1. Boot the ISO on the testbed.
2. Pick "Erase disk", tick "Encrypt", and type the testbed's
   `keys/disk-passphrase`.
3. Leave the swapfile at its default, or set it below the RAM so that R3
   can run.
4. Make any user.
5. Boot the installed system, run `sudo sh .../backshot1/bs1-adopt` from
   the stick's partition 4, with the network up (for openssh-server), and
   say so.

That covers the BackShot1 run. It does not cover the gate's QEMU rehearsal.

## Unverified assumptions

1. **live-installer's code is what runs.** Nothing was installed or booted.
   The layout, the commands and the file texts above are read from the
   code, not seen on a disk.
2. **The NVRAM label is `ubuntu`.** grub-install lower-cases
   GRUB_DISTRIBUTOR for its bootloader id and uses that as the label.
3. **The swap size on x13.** The laptop test (`/sys/class/power_supply`, DMI
   chassis) should say "laptop" there, so `resume_offset` should be on the
   command line. Not seen.
4. **Hands-free unlock.** bs1-luks's family D keyscript works on
   live-installer's `cryptroot` crypttab line (`luks,discard,tries=3`) as
   it did on Mint 22.3's. Not run.
5. **The `cryptdevice=` and second `root=` arguments are harmless.**
   initramfs-tools ignores `cryptdevice=`, and holt keeps both arguments
   unchanged through the restore. Shown in the scenario only.
6. **Ubiquity and oem-config in the pool.** Assumed to be for OEM installs
   only, and not a second desktop install path.
7. **The ISO's signature.** Only the sha256 against `sha256sum.txt` was
   checked. `sha256sum.txt.gpg` was not verified.

## Open points

- **A newline in the dump's command-line words.** `boot.rs`'s
  `cmdline_json` trims the raw command line, but `shell_words` keeps
  `/proc/cmdline`'s final newline in its last word. On a live-installer
  laptop that last word is `resume_offset=N`, so the dump's
  `boot.cmdline.storage.resume_offset` reads `"N\n"`.
  - `swap_refused` looks only at whether the field is present, so the
    refusal is right. `resume_offset_note` prints the value, so its note
    has a line break inside it. That is cosmetic: nothing is decided from
    the value.
  - Fixing it would change dump output for every OS, so it is only flagged
    here.
  - The scenario's test compares the value trimmed.
- **The bootstrap and its QEMU rehearsal** (above). The gate needs them.
- **An adversarial review** of the `holt/src` change, a HoltTest guest or
  run of a Mint 27 restore with an fsmeta/judge comparison, the user's
  approval, a BackShot1 run, and the bs1-all row.
