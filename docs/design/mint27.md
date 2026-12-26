# Linux Mint 27 "Adrien" (Xfce) in bko-holt

2026-12-20. Linux Mint 27 joins bko-holt's supported Linux list on branch
`os/mint` (docs/os-branches.md), beside Linux Mint 22. Mint 27 sits on
Ubuntu 26.04 ("resolute"), but it keeps initramfs-tools where Ubuntu 26.04
moved to dracut. Its installer is no longer Ubiquity: it is Mint's own
**live-installer**, the Python installer LMDE has used.

**Status (2026-12-20):**

- Done: the design doc (this file), the `SUPPORTED` row, unit tests, a
  scenario, and an adversarial review of the `holt/src` change.
- Rehearsed in QEMU (PASS on clementi, run 2, 2026-12-20): the bootstrap
  `testvm/realworld/mint27-bootstrap.sh`, its QEMU rehearsal
  `mint27-bootstrap-qemu.sh`, their unit tests
  (`testvm/test2/tests/test_mint27_bootstrap.py`). See "The rehearsal",
  below.
- BackShot1 on x13 (bs1-all row `bs-mint27`, run 20261220-150227): I, R
  and B PASS. See "The BackShot1 run", below. Then by hand, the same day:
  R3 (`--reformat /=btrfs`, run `linuxmint-27-20261220-184151`) PASS,
  holt not refusing ("Round R3", below).
- The restore comparison, from that run's records (no farm guest): for
  rounds R and B alike, judge.py 0 differences of 965 fields and
  bs1-manifest 0 unexpected, every path read by hand; and, from the two
  backups' snapshots and a read-only walk of x13, hard-link groups, atimes,
  directory mtimes, inode flags, project IDs and sparse files compared too
  (no difference the restore made beyond load's boot stage). No fsmeta.py
  record exists. See "The restore comparison", below, for what that covers
  and what it doesn't. The user approved it as it stands on 2026-12-20, with its gaps (no fsmeta.py record, no HoltTest guest, plain and --load-wipes restores only).
- Not run: a HoltTest (Mint 27 has no farm guest, and an OS branch adds
  none; "The restore comparison", below, says what one would take).

Every fact in the sections up to "A bootstrap" comes from reading the ISO's
files without root. The rehearsal (below) is the first install and boot.

## The ISO

- `linuxmint-27-xfce-64bit.iso`: 3271557120 bytes, sha256
  `fe25a1fd43be35ca11634d9c4f351900d5dabc31599d89924eada674b9b8ff25`. That
  matches the release's `sha256sum.txt`. The detached signature
  `sha256sum.txt.gpg` was checked on 2026-12-20: a good signature by key
  `300F846BA25BAE09`, fingerprint
  `27DE B156 44C6 B3CF 3BD7 D291 300F 846B A25B AE09`. That fingerprint
  matches the one linuxmint.com/verify.php publishes (compared 2026-12-20).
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
  grub-install's bootloader id is `ubuntu`: the ESP gets `EFI/ubuntu`, as
  on Ubuntu and Mint 22. The NVRAM entry was labelled `ubuntu` in QEMU
  (an empty store). On x13 it is `Ubuntu`, capital U: grub-install reused
  the entry the earlier Xubuntu install had made for
  `\EFI\ubuntu\shimx64.efi` (Boot0005, now pointing at Mint's ESP).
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
- **Ubiquity is still in the pool, unused.** The pool holds six related debs:
  `ubiquity-casper`, `ubiquity`, `ubiquity-frontend-gtk`,
  `ubiquity-ubuntu-artwork`, `oem-config` and `oem-config-gtk`. None is
  installed in the live image, none is in the casper manifests, no package
  outside this set depends on them (the main component's `Packages`), and
  live-installer's code never names Ubiquity. The desktop's "Install Linux
  Mint" launcher runs `sudo /usr/bin/live-installer`. They are not for OEM
  installs: the boot menu's "OEM install" passes `oem-mode`, which
  live-installer reads from `/proc/cmdline` and handles itself
  (`perform_oem_config`). Why Mint still ships them isn't recorded.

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

   **On x13 (a laptop, about 7.6 GB of RAM: 7597 MB, a 238.5 GB disk)
   this is the case:** the UI would recommend 8300 MB. The bootstrap uses
   2662 MB instead ("A bootstrap", below).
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
      efivarfs present, so it **does** make the NVRAM entry for
      `\EFI\ubuntu\shimx64.efi`: `ubuntu` on an empty store (QEMU), or
      an existing entry reused (`Ubuntu` on x13, see "Verified facts").
      Ubuntu's grub-install also fills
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
    On Mint 27 the sha1sum write (`sha1sum /boot/initrd.img-KVER >
    /var/lib/initramfs-tools/KVER`) fails: initramfs-tools 0.151ubuntu1 has
    no `/var/lib/initramfs-tools`. The installer runs it through
    `os.system()` and ignores the failure; the bootstrap notes it and goes on.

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
  path as Mint 22.3. Shown in QEMU and on x13: both restored systems
  unlocked from the backup drive's key, nothing typed.
- **Hibernation on a laptop (x13).**
  - If live-installer finds a laptop and room, the swapfile is RAM × 1.1 and
    `resume_offset=` is on the kernel's command line.
  - A plain restore remakes the file system, so the restored system's
    swapfile has a new offset. holt notes that **hibernation is broken until
    the offset is fixed by hand**. The system still boots. This is existing
    behaviour, the same for every swapfile system.
  - holt **refuses** `--reformat /=btrfs` on such a source (`swap_refused`).
    That is BackShot1's R3 round. A run on x13 would have R3 refused unless
    the swapfile is made smaller than the RAM at install time (the UI's
    "Swapfile size"), or R3 is skipped.
  - **The bootstrap makes the swapfile smaller than the RAM**, as a person
    would in the UI: where the recommendation is at least the RAM, it uses
    the size the UI recommends for a non-laptop (the square root of the RAM
    in GB, shown to one decimal). It writes no `62` drop-in and no
    `resume_offset=`, so R3 runs. A person who installs by hand and keeps
    the laptop default gets the hibernating layout, and R3 is refused.
    Seen on x13: laptop yes, RAM 7597 MB, the UI's 8300 MB replaced by
    2662 MB, no `62` drop-in, no `resume=` (row `bs-mint27` runs R and B;
    R3 was run by hand afterwards and was not refused: "Round R3", below).
- **SSH.** The image has no openssh-server. bs1-adopt installs it with
  `apt-get install -y openssh-server` (it needs the network), together with
  the other tools it adds. The bootstrap brings the debs itself, as
  deepin-bootstrap.sh does (below), so bs1-adopt then needs no network.
- **Removed tools.** The installed system has no fdisk or gparted
  (live-installer purges them). BackShot1 does not use them; bko-holt's load
  runs from the stick.
- **bs1-all.** The row `bs-mint27` (lane x13, attended, unlock drive,
  first boot typed) runs mint27-bootstrap.sh. The ISO must first be put in
  `/bkoscratch/rebuild-inputs/mint27` on a farm host. Run on x13
  2026-12-20, PASS ("The BackShot1 run", below).

## A bootstrap

**Status: rehearsed in QEMU, PASS (2026-12-20, run 2 on clementi; see "The
rehearsal", below).** It was written from the installer's code; its pure
functions have unit tests:
- `testvm/realworld/mint27-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`
  replays live-installer 2026.12.14.1's "Erase disk" with "Encrypt", steps
  1–13 above, in the installer's order. The live root is the ISO's squashfs
  under a tmpfs overlay; the target is the live root's `/target`. Before it
  erases, it checks that the installer's code holds the commands it replays
  (word for word), and stops if it doesn't. The header lists every place
  where it is not the installer.
- `testvm/realworld/mint27-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`
  rehearses it. Port 3051, NVMe serial BKOMINTTEST, host mint27test, 8 GiB
  RAM, OVMF Secure Boot build with an empty store. Four boots: rescue, then
  mint27 (typed, then bs1-adopt twice), then mint27-drive, then
  mint27-nodrive.
- `testvm/test2/tests/test_mint27_bootstrap.py` tests the arguments, the
  swapfile rule against the installer's own function, the file texts to
  the byte, the order of the replay, and the rehearsal's family D record
  and crypttab line.

Its choices:
- **The swapfile is smaller than the RAM** (see "BackShot1 for Mint 27"
  above). The bootstrap computes the installer's recommendation with the
  installer's own `is_laptop` and `get_swapfile_recommended_mb`, run from
  the image. If that is at least the RAM, it uses the non-laptop size. It
  prints `swapfile: N MB`, and checks that no `62` drop-in and no
  `resume_offset` were written.
- **openssh-server's debs:** kept beside the ISO in
  `linuxmint-27-xfce-64bit.debs/` with a SHA256SUMS. If they are missing or
  their sums are wrong, they are downloaded once with the live root's apt,
  before the disk is erased (this needs the network). They are `dpkg -i`'d
  into the target after the installer's steps, followed by root by key, the
  fixed host key, and avahi. The bs1-all driver stages only the ISO, so a
  BackShot1 run downloads the debs (the stick's wired network) when the
  drive has none beside the ISO, and keeps them there for the next run.
  On x13 (2026-12-20) the drive already had them, with good sums, so that
  run downloaded nothing.
- **Language packs:** the purge list is the ISO's
  `casper/filesystem.manifest-remove` less what the installer's own
  `keep_language_packages` keeps for en_US. That function is run from the
  image.
- **Stops where the installer only warns:** a failed `dpkg -i` of the boot
  loader, a failed grub-install, no "Linux Mint" GRUB entry, or a Broadcom
  card that would need broadcom-sta-dkms.

**What the rehearsal must show** (the gate's QEMU run, on a KVM host):
- The replay runs to `BKO-MINT27-INSTALL-OK` and the teardown leaves
  nothing mounted or open.
- grub-install makes the NVRAM entry `ubuntu` for `\EFI\ubuntu\shimx64.efi`
  (assumption 2, below), and the firmware boots it.
- The layout to the sector: p1 2048+1050624, p2 1052672+4194304, p3 from
  5246976, LUKS2 aes-xts-plain64 512-bit argon2id.
- fstab, crypttab and `61_live-installer.cfg` to the byte. No `62` and no
  `resume=` on the command line.
- The purge leaves no live package and doesn't break dpkg. `passwd -dl root`
  locks root.
- The downloaded openssh-server debs install cleanly after the purge and
  autoremove (`dpkg --audit` is empty).
- The first boot asks once behind Plymouth. bs1-adopt records family D and
  adds the keyscript to `luks,discard,tries=3`. The drive boot then unlocks
  with nothing typed, and the boot without the drive still takes a typed
  passphrase.
- `cryptdevice=` on the command line is harmless (assumption 5).

QEMU shows no battery and no portable chassis, so the laptop branch (the
smaller-than-recommended size) is reached only on x13. The unit tests cover
it, and the x13 run showed it ("The BackShot1 run", below).

### The rehearsal (2026-12-20, clementi)

- **Run 1: FAIL.** The replay stopped at step 13's initrd sha1sum write:
  Mint 27's initramfs-tools 0.151ubuntu1 has no `/var/lib/initramfs-tools`,
  so `sha1sum ... > /var/lib/initramfs-tools/KVER` fails. installer.py runs
  it through `os.system()` and ignores the failure, so the bootstrap now
  notes it and goes on (no mkdir), as the installer does. The run also
  showed one failure to put the rescue stick's own swap back ("A dependency
  job for dev-zram0.swap failed"). It is not explained and did not happen
  again in run 2. `host_swaps_back` now logs the unit's status and the
  journal's zram lines, and retries up to 3 times (still warn-only). Both
  fixed in a3464062.
- **Run 2: PASS.** Four boots, 62 checks ok: rescue 11, mint27 38,
  mint27-drive 6, mint27-nodrive 7.
  - swapfile 2800 MB (smaller than the 8 GiB RAM; no `62` drop-in, no
    `resume_offset`).
  - NVRAM entry `ubuntu` (assumption 2).
  - bs1-adopt recorded family D. The drive boot unlocked with nothing typed
    (UNLOCK=drive), and the first boot and the boot without the drive took
    a typed passphrase (attended), as designed.
- Shown in QEMU: assumptions 1, 2, 4 and 5. Left open then: 3 (the x13
  laptop branch), 6, and 7 (the GPG signature). The openssh debs' download
  path ("openssh-server's debs", above) was shown in the rehearsal's run 2
  (13:42, the live root's apt fetched openssh-server and openssh-sftp-server,
  installed after the purge, `dpkg --audit` clean). Since then, the x13 run
  showed 3, and 7 was checked; see "Unverified assumptions".

**Without a bootstrap: the user's own install** (README "Asking for a run",
option 3):
1. Boot the ISO on the testbed.
2. Pick "Erase disk", tick "Encrypt", and type the testbed's
   `keys/disk-passphrase`.
3. Set the swapfile below the RAM so that R3 can run, as the bootstrap
   does, or leave the default and skip R3.
4. Make any user.
5. Boot the installed system, run `sudo sh .../backshot1/bs1-adopt` from
   the stick's partition 4, with the network up (for openssh-server), and
   say so.

That covers the BackShot1 run. It does not cover the gate's QEMU rehearsal.

## The BackShot1 run (x13, 2026-12-20)

bs1-all run `20261220-150227`, lane x13, row `bs-mint27`, internal disk
serial `214532A60C34` (238.5 GB Micron MTFDHBA256TDV). Records: on Bigfoot,
`~/backotter-work/bs1all/20261220-150227/x13/` (the driver's logs) and
`~/backotter-work/backshot1-runs/214532A60C34/linuxmint-27-*` (each run's
baseline and bko-holt dump). Result: **I, R and B PASS.**

- **I (install).** mint27-bootstrap.sh to `BKO-MINT27-INSTALL-OK` in 5 min
  (15:04–15:09). Then the typed first boot, stage, bs1-adopt (family D).
  - The laptop branch (assumption 3): `laptop: yes; RAM 7597 MB`, the UI's
    8300 MB replaced by a 2662 MB swapfile, smaller than the RAM. No `62`
    drop-in, no `resume=` or `resume_offset=` on the command line.
  - NVRAM: `Boot0005* Ubuntu` for `\EFI\ubuntu\shimx64.efi` on Mint's ESP.
    The label has a capital U: grub-install reused the entry the earlier
    Xubuntu install had made, rather than making `ubuntu` as in QEMU.
  - openssh-server's debs were taken from beside the ISO on the backup
    drive (their sums checked), so this run downloaded nothing: the
    download path is still not seen end to end.
- **R (plain restore).** Backup `linuxmint-27-20261220-152300`, restore
  `20261220-152859`. Verify PASS:
  - all 10 checks, including "LUKS cryptroot was opened by the backup
    drive's key, not typed", "the same swap is in use", "firmware booted
    the restored ESP's entry" and "the package list is unchanged";
  - the manifest: missing 23, added 28, changed 371, xattrs 1, of which
    unexpected 0 (333240 files);
  - xcheck `luks-uuid` PASS (LUKS2 `b2221cf2-…`, the source's).
- **B (`--load-wipes`).** Backup `linuxmint-27-20261220-153618`, taken on
  the system R had restored.
  - The first B restore stalled: x13's USB Ethernet (an ASIX AX88179B behind
    a hub) stopped answering during it ("the stick stopped answering (30
    tries, 10 min)"), and the driver parked the row. That first restore
    had already written the disk.
  - The cycle was finished by hand: restore `20261220-162305`, verify PASS,
    the same 10 checks; the manifest: missing 23, added 25, changed 375,
    xattrs 1, of which unexpected 0 (333245 files); xcheck `luks-uuid`
    PASS.
  - bs1-all's own state still shows B parked, since B was finished outside
    the driver.
- Both restores made the NVRAM entry again with the source's own label
  (`efibootmgr --create … --label Ubuntu`, after `bko-holt efi-dedupe`), and
  the firmware had 29 boot entries before and after each round.
- **A bs1-restore gap, found here, not Mint's.** A `--load-wipes` restore
  can't be redone in the same stick boot: bko-holt refuses
  (`remake_after_restore`). After the stall, redoing B therefore needed a
  fresh boot of the stick. Not fixed.

### Round R3: `--reformat /=btrfs` (x13, 2026-12-20)

The user asked for it in chat on 2026-12-20 ("R3 --format /=btrfs round on
x13", i.e. `--reformat /=btrfs`). It was run by hand from Bigfoot, outside bs1-all, from the copy
`~/backotter-work/mint-wt` of os/mint at 5f131fd7, with the tools of
`~/backotter-work/bs1all/tools-mint27-20261220` (the same bko-holt and
rustic-bko as R and B). The driver's logs are in
`~/backotter-work/mint27-r3/` on Bigfoot. Times are UTC. Result: **PASS.**

- **Before:** x13 was up on B's restored system, unlocked from the drive,
  and nothing else was using it (the testbed lock was free, no other
  driver ran for x13). Its disk was serial `214532A60C34`. `preflight`
  said `UNLOCK=drive`. `stage` put the tree of 5f131fd7 on the drive:
  only `bs1-manifest` had changed since B, from the merge of main.
- **Backup:** `phase1 --detach`, run `linuxmint-27-20261220-184151`
  (18:41:51–18:45:02), of B's restored system. Snapshot `7428ff22`; the data
  check passed.
- **Restore:** `cycle linuxmint-27-20261220-184151 1 --erase-serial
  214532A60C34 --hold --reformat /=btrfs`. This was a plain restore, without
  `--load-wipes`. The restore was `20261220-184954`, and the round took
  9 min.
  - **The plan was not refused:** holt raised no `swap_refused`, since the
    source has no `resume_offset`.
  - The plan's notes:
    - dm-0 goes from ext4 to btrfs with the same UUID `55848e92-…`, with
      mkfs.btrfs's defaults for a 7.0 kernel;
    - fstab's `/` becomes `btrfs defaults 0 0`, and `errors=remount-ro`
      is dropped;
    - the swapfile is made again.
  - In load's format stage, `mkfs.btrfs -U 55848e92-…` was run on
    `/dev/mapper/cryptroot` (btrfs-progs v7.1). `/boot` was made again as
    ext4 with the source's features, and the ESP was restored too.
  - The boot stage's `bko-holt rewrite`:
    - rewrote fstab;
    - made `/swapfile` again: `chattr -c +C`, `fallocate -l 2791309312`,
      and `mkswap` with the source's UUID `554ef6fb-…` and 4096-byte
      pages;
    - checked with `--check` that `/boot/initrd.img-7.0.0-48-generic` has
      `kernel/fs/btrfs/btrfs.ko`.
  - Mint 27 already has btrfs-progs (6.17.1-1build1), so nothing had to be
    installed first, unlike Xubuntu's R3.
  - rustic-bko's own compare of the restored tree: 217831 `=`, no `+`,
    `-`, `M` or `U`.
- **Boot:** the restored system unlocked from the drive, with nothing
  typed, and the firmware booted the restored ESP's entry. There were 29
  firmware boot entries after the round, as after R and B.
- **Verify** (18:55:40–18:56:45): **PASS**, all 11 checks, including
  "/ is btrfs now", "the same swap is in use" and "LUKS cryptroot was
  opened by the backup drive's key, not typed".
  - The manifest: missing 24, added 24, changed 373, xattrs 1, of which
    unexpected 0 (333311 files).
  - Read on x13 afterwards:
    - `/` is `/dev/mapper/cryptroot btrfs
      rw,relatime,ssd,discard=async,space_cache=v2,subvolid=5,subvol=/`;
    - `/swapfile` is in use (2.6G). It is `C` (no copy-on-write), mode
      0600, root:root, and its mtime is the source's;
    - the kernel command line is the source's, word for word (no
      `rootflags=` is needed for subvolid 5);
    - crypttab is unchanged, with bs1-luks's keyscript;
    - no unit failed, and the system was `running`.
  - The source's ext4 `/lost+found` came back as a plain directory on the
    btrfs, as the source had it.
- **`--hold`** masked the apt, packagekit, mintupdate and fwupd-refresh
  timers for that boot only (`--runtime`). They come back at the next
  boot. So fwupd didn't change `etc/fwupd/fwupd.conf`'s mode this time
  (compare B's metadata walk, below).

**R3, by bko-holt's dumps (judge.py).** The source is R3's `layout.json`
(phase 1, from B's restored system). The restored side is R3's verify
dump `restores/20261220-184954/after.json`. All of the restore's records
were copied read-only from x13's drive to
`~/backotter-work/mint27-judge/drive/R3-restore/`, and their sha256s match
the drive's (`drive/R3-drive-sums.txt`).
- `judge.py --reformat /=btrfs`: **0 differences, 13 ignored, of 919
  fields** (`r3-judge.txt`). The ignored fields:
  - the dump's time (2);
  - usage (7);
  - `/boot`'s `mkfs_time` (1);
  - the initramfs's size (1);
  - `/`'s mount device number and size (2).
- judge.py compares the reformatted file system by type, UUID and label
  only.
- Without `--reformat` (`r3-judge-plain.txt`) judge.py lists 78
  differences, all of them the change of type:
  - the file system's own fields, under `storage.btrfs` and dm-0's
    `content`;
  - `backup_sources.0` (fstype, subvol);
  - fstab's `/` (type, options, passno);
  - the mount's fstype and super options.

  Nothing else differs.
- R's original source dump (the first install) against R3's restored
  dump, `--reformat /=btrfs`, three rounds compounded: also **0
  differences** (13 ignored, `rsrc-vs-r3-judge.txt`).

**R3, file by file (bs1-manifest).** R3's baseline manifest was compared
with its manifest-after, path by path (`r3-paths.tsv`, mdiff.py as for R
and B). No path has a changed mode or owner. By class:
- **missing 24:** the `var/tmp/systemd-private-*` entries of the source's
  boot: 12 services, each a directory and its `tmp`. fwupd's was among
  them, because fwupd had run on the source.
- **added 24:**
  - the 22 entries of the restored boot (11 services: fwupd didn't run,
    because of the hold);
  - `var/log/dmesg.3.gz` (the rotation);
  - journald's `system@0006631548e1f7b6-….journal~`, the source's
    journal, which was renamed as dirty at the restored boot.
- **changed 373:**
  - 312 under `boot/grub/` and 8 on the ESP: the same paths as in R and B,
    written by load's grub-install and update-grub;
  - `boot/initrd.img-7.0.0-48-generic`;
  - `swapfile`: its sum only. The size, mode, owner and mtime are the
    source's. Its inode flags went from ext4's extents flag (`0x80000`)
    to btrfs's NOCOW (`0x800000`), as the rewrite does by design;
  - `etc/fstab`: only the `/` line, `ext4 errors=remount-ro 0 1` →
    `btrfs defaults 0 0`. This is the rewrite's edit, which bs1-manifest's
    `--reformatted` expects, so it is not unexpected;
  - 23 under `var/log/`, 20 under `var/lib/`, 2 under `etc/cups/` (the
    printer's `.ppd` and `.ppd.O`, mtime only), 4 under `var/cache/` and
    1 under `var/spool/`. These are the same runtime classes as in B, and
    gvfs's `root-1be0d2a1.log` is among them this time;
  - `printers.conf` and `subscriptions.conf` did not change this time.
- **xattrs 1:** `system.journal`, journald's new file, with a new
  `user.crtime_usec` only.

Nothing in R3 was unexpected. The snapshot metadata walk that was done
for R and B (snapcmp.py) was not repeated for R3, and no fsmeta.py record
was made.

## The restore comparison (the gate's fsmeta/judge step)

Mint 27 has no farm guest, and an OS branch adds none, so there is no
HoltTest and no fsmeta.py record of a restored disk. What was compared
instead (2026-12-20, on Bigfoot, from the records above; the outputs and
the script that lists the paths are in `~/backotter-work/mint27-judge/`;
round B's records and R's verify records were copied there read-only from
x13's drive later that day, under `drive/`, their sha256s matching the
drive's, `drive-sums.txt`):

**Round R, by bko-holt's dumps (judge.py).** B's phase 1 ran on the system
R had restored, after its first boot and R's verify. So B's `layout.json`
is a bko-holt dump of R's restored system, booted, and R's `layout.json`
is the source's. `testvm/holttest1d/judge.py` (plain form, no flags) on the
two: **0 differences, 15 ignored, of 965 fields.** The ignored fields are
judge.py's own list: the dump's time (2), free blocks, inodes and bytes
(10), `mkfs_time` of the remade /boot and root file systems (2), and the
initramfs's size (1, load's boot stage remakes it). So these came back as
the source had them:
- the partition table, partition GUIDs and types, the file systems'
  UUIDs and labels;
- the LUKS2 container: UUID, cipher, argon2id parameters, key slots and
  tokens;
- fstab, crypttab (with bs1-luks's keyscript), swaps (the swapfile);
- the kernel's command line, word for word, `cryptdevice=` and the second
  `root=` included (assumption 5's restore half, now on hardware);
- os-release and the installed kernel.

The dump holds no NVRAM entry list, so judge.py doesn't see the NVRAM; that
is BackShot1's "firmware booted the restored ESP's entry" check and its
entry count.

R's own verify also made a dump of the restored system (`after.json`, its
"bko-holt dump works" check, in the first minutes of the restored boot).
judge.py on R's `layout.json` and that `after.json`: **0 differences, 14
ignored, of 965 fields** (the same classes; one free-blocks field fewer).

**Round R, file by file (bs1-manifest).** `bs1-manifest --compare` of R's
baseline manifest against B's baseline manifest (the same restored system,
a minute or two after the on-drive verify's manifest): missing 23, added 28, changed
372, xattrs 1, of which unexpected 0. That matches the on-drive verify's
counts (371 changed there; one more runtime file moved in between). The
on-drive verify's own manifest-after, listed path by path the same way
(`r-verify-paths.tsv`), is this list less `swapfile`, whose pages hadn't
changed yet when verify ran. Every path, by class:
- **missing 23:** 22 are `var/tmp/systemd-private-*` directories of the
  source's running services (they are made per boot); 1 is
  `var/lib/lightdm/.local/share/gvfs-metadata/root-*.log`, a journal with a
  random name that gvfs replaces.
- **added 28:** the 22 `var/tmp/systemd-private-*` directories of the
  restored boot; gvfs's new `root-*.log`; `var/log/bko-holt/` and its
  `load.log` (the restore's log, put there on purpose); `var/log/dmesg.1.gz`
  (dmesg rotated at boot); journald's
  `system@….journal~` (the source's open journal, which journald renamed as
  dirty at the restored boot; its ACL is the source's, unchanged); CUPS's
  backup copy `etc/cups/ppd/*.ppd.O`.
- **changed 372** (the file's mode and owner unchanged in every case):
  - 312 under `boot/grub/` (305 in `x86_64-efi/`, `grub.cfg`, `grubenv`,
    fonts, locale): **mtime only**, the same bytes. load's boot stage ran
    grub-install and update-grub, which wrote them again with the same
    content (`grub.cfg` too: the restored UUIDs are the source's).
    Corrected below ("Metadata bs1-manifest doesn't compare"): 310 are
    load's; `grub.cfg` and `grubenv` were last written at the first boot,
    and `grub.cfg` has the source's bytes only after Mint's title fix-up
    at that boot;
  - 8 on the ESP (`EFI/ubuntu/{shimx64,grubx64,mmx64}.efi`, `BOOTX64.CSV`,
    `grub.cfg`, `EFI/BOOT/{BOOTX64,fbx64,mmx64}.efi`): mtime only, the
    same bytes, from the same grub-install;
  - `boot/initrd.img-7.0.0-48-generic`: new bytes; load's
    `update-initramfs -u -k all` remade it, as designed;
  - `swapfile`: its content only (same size, mode, owner); swap pages are
    not data;
  - 50 runtime files a boot writes: `var/log/*` (syslog, journal, Xorg,
    lightdm, cups, wtmp, sysstat), `var/lib/*` (NetworkManager lease and
    timestamps, systemd random-seed and timesync clock, plymouth's
    boot-duration, upower history, boltd, bluetooth, alsa, lightdm's
    greeter state), `var/cache/cups*`, `var/spool/cups/tmp`, and
    `etc/cups/{printers,subscriptions}.conf{,.O}` and a `.ppd`
    (cups-browsed re-adds the network printer at boot).
- **xattrs 1:** `var/log/journal/<machine-id>/system.journal`. It is a new
  file: journald made it at the restored boot, after renaming the source's
  (above). It got a new `user.crtime_usec`, and its ACL's group entry is
  `r-x` instead of `r--`, inherited from the directory's default ACL (the
  mask stays `r--`, the mode 0640). The directory's access and default
  ACLs are the source's.

**Round B, by bko-holt's dumps (judge.py).** B's source dump is B's
`layout.json` (phase 1, on the system R restored); the restored side is
the dump B's verify made (`restores/20261220-162305/after.json`, copied
from the drive). judge.py, plain form: **0 differences, 12 ignored, of 965
fields** (the dump's time 2, usage 7, `mkfs_time` of /boot and root 2 —
`--load-wipes` made them anew — and the initramfs's size 1). R's source
dump (the original install) against B's restored dump, two rounds
compounded: also 0 differences (14 ignored).

**Round B, file by file (bs1-manifest).** B's baseline manifest against
B's manifest-after (verify's, the restored system's first boot), listed
path by path (`b-paths.tsv`, the same mdiff.py): missing 23, added 25,
changed 375, xattrs 1, of which unexpected 0, 333245 files; the counts are
the on-drive verify's (`b-cmp.txt` matches `compare.txt`). No path has a
changed mode or owner. Every path, by class:
- **missing 23:** the 22 `var/tmp/systemd-private-*` entries of the
  source's boot (11 services, each a directory and its `tmp`), and gvfs's
  `root-d887a318.log` (random name).
- **added 25:** the same 11 services' 22 entries of the restored boot,
  gvfs's new `root-1be0d2a1.log`, `var/log/dmesg.2.gz` (the boot's dmesg
  rotation pushed the source's `dmesg.1.gz` down), and journald's
  `system@000663133bd2d641-….journal~`. That one is the source's
  `system.journal` renamed as dirty at the restored boot: its
  `user.crtime_usec` and ACL are the source's file's, and its mtime
  (15:38:32 UTC) falls inside B's backup (15:37:30–15:38:38), so it holds
  the snapshot's bytes; journald renamed it and wrote nothing to it.
- **changed 375:**
  - 312 under `boot/grub/` and 8 on the ESP: **mtime only** (same size and
    sum), the same 320 paths as in R; load's grub-install and update-grub,
    but for `grub.cfg` and `grubenv`, last written at the first boot
    (below);
  - `boot/initrd.img-7.0.0-48-generic`: size, mtime and sum; load's
    `update-initramfs -u -k all`;
  - `swapfile`: sum only;
  - 22 under `var/log/`: Xorg.0.log{,.old}, auth.log, boot.log, cups's
    access_log and error_log, dmesg, dmesg.0, dmesg.1.gz (the rotation),
    gpu-manager.log, kern.log, lightdm's three logs, mintsystem.log,
    syslog, sysstat/sa20, the two ubuntu-system-adjustments logs, wtmp,
    the journal's `system.journal`, and `bko-holt/load.log` (B's restore
    log, written over R's: load writes it by design);
  - 20 under `var/lib/`: NetworkManager's lease and timestamps, alsa's
    `dmics-nhlt.json`, bluetooth's attributes, boltd's three, lightdm's
    `.Xauthority`, greeter state, gvfs `root` and wireplumber state,
    plymouth's boot-duration, systemd's random-seed and timesync clock,
    ubuntu-drivers-common's `last_gfx_boot`, upower's five history files;
  - 6 under `etc/cups/`: the printer's `.ppd` and `.ppd.O` (mtime only),
    `printers.conf{,.O}` and `subscriptions.conf{,.O}` (cups-browsed
    re-adds the network printer at boot); 4 under `var/cache/` (cups and
    cups-browsed); `var/spool/cups/tmp/cups-dbus-notifier-lockfile`.
- **xattrs 1:** `var/log/journal/<machine-id>/system.journal`, journald's
  new file: a new `user.crtime_usec`; its ACL is the same as the source's
  file's this time, since the source's (made at R's restored boot) had
  already inherited the directory's default ACL (`r-x` group entry).

Against R's list: B lacks R's four first-restore additions
(`var/log/bko-holt/`, its `load.log`, `dmesg.1.gz`, the `.ppd.O`), which
the source now had; `load.log`, `dmesg.1.gz` and `.ppd.O` move to
"changed", and `dmesg.2.gz` is new. Nothing else differs between the two
lists (the `systemd-private` names and gvfs's random names aside).
Nothing in B was unexpected.

**Metadata bs1-manifest doesn't compare: from the snapshots.** The source
disks are gone, but each backup's snapshot keeps its source's metadata as
phase 1 read it from the read-only tree: rustic-bko's node list gives each
path's mode, owner, size, mtime, atime, inode number and link count,
xattrs, and the generic attributes `linux.inode_flags`,
`linux.project_id`, `unix.sparse` and `linux.fat_attrs`. Read with
`rustic-bko ls --json --long latest` on x13 (the drive's bs1-rustic, no
cache, the FIFO in /run; read-only, the REST store untouched), into
`snap/`:
- **R:** R's snapshot `1a3a8801` (the original install) against B's
  snapshot `b350943d` (R's restored system, about 3 minutes into its first
  boot) — R's source against R's restore, both as rustic-bko read them.
- **B:** B's snapshot `b350943d` against a walk of x13 as it ran (B's
  restored system, its first boot, 52 minutes up). The walk
  (`statwalk.py`, piped over SSH, nothing written on x13) reads no file's
  data: lstat, the xattrs, the inode flags, project ID and FAT attributes
  by ioctl on an `O_NOATIME` fd, `SEEK_HOLE`, and directory listings
  through `O_NOATIME` fds; the atimes of /usr, /usr/share and /etc were the
  same before and after it. 60 snapshot paths under /run, /tmp, /proc,
  /sys and /dev (files on the root file system under those mount points)
  can't be seen by a walk and were left out.

`snapcmp.py` compares the two; `timeclass.py` sorts each time difference
by when the restored side's value was set: before the restore, during it
(R 15:28:59–15:33:23 UTC, B 16:23:05–16:27:41 UTC: load's boot stage), or
after it (the running system). Results (`r-meta.*`, `b-meta.*`):

| | R | B |
|---|---|---|
| paths compared | 333217 | 333162 |
| hard-link groups (all regular files with nlink > 1) | 16 = 16, the same members | 16 = 16, the same members |
| inode flags, project IDs | all 0 both sides | all 0 both sides |
| sparse files | 1 = 1 (`usr/lib/locale/locale-archive`) | the same |
| FAT attributes | none recorded (the defaults) | ESP files archive only, directories directory only: the defaults |
| xattrs | 1 (`system.journal`, above) | 1 (the same) |
| mode or owner | 0 | 1: `etc/fwupd/fwupd.conf` 0644 → 0640 |
| atimes (files, symlinks) | 4043: 4041 after the restore, 2 rotation | 4162: 4159 after, 3 rotation |
| directory atimes | 257, all after the restore | 275, all after |
| mtimes (files, symlinks) | 371: 319 during, 48 after, 4 rotation | 387: 320 during, 61 after, 6 rotation |
| directory mtimes | 24: 4 during, 20 after | 41: 5 during, 36 after |

- **Hard links:** 16 groups each side (`usr/bin/coreutils` and its 115
  `usr/lib/cargo/bin/coreutils/*` links, `perl`/`perl5.40.1`,
  `unzip`/`zipinfo`, ...), every group whole (its link count is its size).
  Inode *numbers* are not kept (R: 45 of 333217 the same; B: 40655), as no
  file-level restore onto a new file system keeps them; fsmeta.py doesn't
  compare them either.
- **During the restore:** only what load's boot stage writes: 310 of the
  312 `boot/grub/` files and the 8 ESP files (mtime only), the initramfs,
  `var/log/bko-holt/load.log`, and the directories `/boot`, `/boot/grub`,
  `boot/grub/{locale,x86_64-efi}` and (B) `var/log/bko-holt`. **No atime
  was set during the restore**: every atime that differs was set by the
  running system afterwards, though the boot stage's chroot reads
  thousands of files. The other two `boot/grub/` files were written again
  at the restored boot itself (R 15:34:34, B 16:28:41 UTC), ending with
  the source's bytes, so the bs1-manifest lines above that put all 312 on
  load are right for 310:
  - `grubenv`: grub2-common.service's "Record successful boot", at every
    boot (the original install's first boot did it too, 15:22:38);
  - `grub.cfg`: load's update-grub wrote it with GRUB's own menu title
    "Ubuntu", and Mint's `ubuntu-system-adjustments-adjust-grub-title`
    put "Linux Mint 27 Xfce" back at the first boot (its log, read on
    x13: "Grub title found: Ubuntu ... Replaced title and/or vt_handoff
    in /boot/grub/grub.cfg"). So between the restore and the first boot
    the restored grub.cfg's menu titles were not the source's; that boot
    makes them so, as after any update-grub on Mint. The original
    install's grub.cfg kept its install-time mtime (15:09:13): the
    installer had already set the title.
- **Rotation:** the "before" rows are rotated files that keep the times of
  the file they were (B's `dmesg.0` has the source's `dmesg` mtime and
  atime to the nanosecond; likewise `Xorg.0.log.old`, `dmesg.1.gz`, CUPS's
  `.O` copies).
- **After the restore:** the runtime files of the classes above, plus, in
  B only (the walk ran later): anacron's `cron.daily` (16:33:41 UTC, 5
  minutes after boot) and the fwupd-refresh timer's first fwupd (17:10:06
  UTC). They added 64 paths (`var/backups/aptitude.pkgstates.0`, Python
  `__pycache__` of apt, aptkit and mintsysadm, `var/cache/fwupd`,
  `var/lib/fwupd`, `var/lib/linuxmint/mintsysadm`) and the
  `var/spool/anacron` and `var/lib/systemd/timers` stamps. fwupd 2.1.6 also
  made `etc/fwupd/fwupd.conf` 0640 at its start: its ctime is 17:10:07 UTC,
  fwupd's start; B's verify manifest (16:29 UTC) still had 0644, the
  source's, and mtime and content are the source's. Not restore output.
- B's "added" count is 90: the snapshot root `/` (a comparison artifact),
  the manifest's 25, and those 64.

**What this does not cover:**
- **No fsmeta.py record, and none can be made now.** fsmeta.py hashes
  every file, which on x13's relatime mounts would change the atimes it
  records (its own doc asks for a noatime mount); a read-only run would
  need a remount, and the source disks are gone. The snapshot comparison
  above stands in for it, with these limits:
  - the source side is what rustic-bko recorded, not an independent walk:
    a field the archiver failed to record would be missed on both sides
    (in R) or show only as a difference (in B);
  - holes are compared as "sparse or not", not by fsmeta's hole blocks;
    content by bs1-manifest's sums, not fsmeta's; ctimes not at all
    (unrestorable);
  - R's restored side is B's snapshot, read 3 minutes into the restored
    boot; B's is 52 minutes in, after anacron and fwupd: runtime noise
    is sorted by time, not avoided;
  - device nodes: none on the walked file systems.
  A restored-side fsmeta.py record was not captured: the walk's record
  (`snap/B-restored-walk.jsonl.gz`) already serves as this system's
  metadata baseline, and fsmeta.py's own would have to change atimes.
- bs1-manifest's expected classes are broad (`var/log/*`, `var/lib/*`,
  `var/tmp/*`, `boot/grub/*`, `boot/efi/*`, `etc/cups/*`): a loss there
  would also count as expected. For R and B every such path was read by
  hand (above).
- Plain (R) and `--load-wipes` (B) restores, and since then one
  `--reformat /=btrfs` (R3, "Round R3" above: judge.py and bs1-manifest
  only, no snapshot metadata walk); no restore to another disk, no grow or
  fit.
- One machine (x13) and one install; no HoltTest repetition. A HoltTest
  needs a farm guest `mint27`, which an OS branch doesn't add (CLAUDE.md,
  "OS branches"; pearOS's branch did, on the user's decision of
  2026-12-12). What it would take, on the main machine or by the user's
  leave here:
  1. a guest builder: a guest mode for `mint27-bootstrap-qemu.sh`
     (`MINT27_GUEST=NAME`, `MINT27_GUEST_SETUP=FILE`), as make-pearos.sh
     and make-ultramarine.sh have: the live-installer layout (ESP, ext4
     /boot, LUKS2 `cryptroot`, swapfile) on a 32 GiB virtio disk, OVMF
     without Secure Boot, a serial console (`console=ttyS0`), the
     passphrase typed by console-boot.py at cryptsetup's prompt, root's
     password and key, multi-user.target, a check boot, and the qcow2
     snapshot `fresh-install`; `vm-run-options`
     `--uefi --no-secure-boot --guest-vars uefi-vars.fd`; a
     `rebuild-one.sh` recipe;
  2. the ISO: `linuxmint-27-xfce-64bit.iso`, sha256 `fe25a1fd…8ff25`
     (kernel.org's linuxmint/stable/27/; a copy on Bigfoot,
     `~/backotter-work/mint27-inputs/fau/`), in
     `/bkoscratch/rebuild-inputs/mint27` on the building host;
  3. the build on Chopin (or a pick-host host, `cmp-run.sh --reserve`),
     from a `-wt` copy;
  4. a first HoltTest1 cell by hand (ht1.sh), whose fsmeta and judge the
     user approves;
  5. `vm-store publish mint27` on Chopin, with the user's OK (only Chopin
     talks to Bigfoot's store; later refreshes by `vm-update --ship`, never
     by copying images);
  6. on main: `classes.json` (a holt family: M beside mint22, or U;
     `holt.uefi`), `holt/spec.json` (linux, uefi, nvboot-efivars.sh,
     console-boot.py), `guest/spec.json` (apt, `established` false),
     `holds.json` until its corpus dump is in, `estimates.tsv`,
     `holttest1d/ram-sizes.tsv`, the holttest1all batch line and README
     row, and the corpus dump (`holt/tests/corpus/README.md`, "Adding a
     source").

**Result:** for R and for B, judge.py 0 differences and bs1-manifest 0
unexpected, every path read and accounted for; hard-link groups, inode
flags, project IDs, sparse files and xattrs the same as the source's; no
atime set by the restore; mtimes changed only by load's boot stage and,
later, by the running system. One mode change, made by fwupd after
verify. One transient: until the first boot the restored grub.cfg carries
update-grub's "Ubuntu" menu title, which Mint's own boot service puts back
to the source's. That is evidence, not an fsmeta/judge PASS in the
HoltTest sense, and it needs the user's approval.

## Unverified assumptions

1, 2, 4 and 5 were shown in the QEMU rehearsal (2026-12-20, "The
rehearsal", above), and 3 on x13 ("The BackShot1 run", above). 7 is checked
but for the user's comparison of the fingerprint; 6 is still open.

1. **live-installer's code is what runs.** The layout, the commands and the
   file texts above are read from the code. Shown in QEMU: the bootstrap's
   replay of it installed a system that boots.
2. **The NVRAM label is `ubuntu`.** grub-install lower-cases
   GRUB_DISTRIBUTOR for its bootloader id and uses that as the label.
   Shown in QEMU: the entry is `ubuntu`. On x13, where an entry for
   `\EFI\ubuntu\shimx64.efi` already existed (Xubuntu's, `Ubuntu`),
   grub-install reused it and the label stayed `Ubuntu`.
3. **The swap size on x13.** The laptop test (`/sys/class/power_supply`, DMI
   chassis) should say "laptop" there, so the installer would put
   `resume_offset` on the command line. The bootstrap then picks the smaller
   size. Shown on x13: `laptop: yes; RAM 7597 MB`, the UI's 8300 MB
   replaced by 2662 MB, no `62` drop-in, no `resume=`.
4. **Hands-free unlock.** bs1-luks's family D keyscript works on
   live-installer's `cryptroot` crypttab line (`luks,discard,tries=3`) as
   it did on Mint 22.3's. Shown in QEMU: the drive boot unlocked with
   nothing typed, the boot without the drive asked.
5. **The `cryptdevice=` and second `root=` arguments are harmless.**
   initramfs-tools ignores `cryptdevice=`, and holt keeps both arguments
   unchanged through the restore. Shown in QEMU for the boot (the
   installed system boots with them). holt's restore keeps them: shown in
   the scenario, and on x13 (judge.py: the restored command line is the
   source's, word for word).
6. **Ubiquity and oem-config in the pool.** Checked 2026-12-21: not a second
   install path. Nothing installs or runs them, and OEM installs are
   live-installer's own `oem-mode`. An OEM install has not been tried.
7. **The ISO's signature.** Checked 2026-12-20: `sha256sum.txt.gpg` is a
   good signature by key `300F846BA25BAE09` (fingerprint
   `27DEB15644C6B3CF3BD7D291300F846BA25BAE09`), and the ISO matches
   `sha256sum.txt`. The fingerprint matches the one
   linuxmint.com/verify.php publishes (fetched and compared 2026-12-20).
   Closed.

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
- **Still open:** assumption 6. (The openssh debs' download path was seen in
  the QEMU rehearsal; on x13 the debs were already on the drive from the
  cut-off first attempt, so nothing was downloaded there.)
- **bs1-restore:** a `--load-wipes` restore can't be redone in the same
  stick boot (bko-holt refuses `remake_after_restore`; "The BackShot1 run",
  above). Not Mint-specific; not fixed.
- **For the gate:** the user approved the restore comparison on 2026-12-20 (accepted with these gaps) ("The
  restore comparison", above: judge.py and bs1-manifest path by path on
  rounds R and B, the snapshot metadata comparison for both, no fsmeta.py
  record). No HoltTest: Mint 27 has no farm guest, and an OS branch adds
  none; the six steps a guest `mint27` would take are listed there ("What
  this does not cover"), for the user to decide. BackShot1 on x13: PASS
  (I, R, B), and R3 (`--reformat /=btrfs`, 2026-12-20, PASS, judge.py 0
  differences, bs1-manifest 0 unexpected; not yet seen by the user).
- **load's update-grub on Mint:** the restored grub.cfg's menu titles are
  GRUB's "Ubuntu" until the first boot's
  `ubuntu-system-adjustments-adjust-grub-title` puts Mint's back. The
  bytes end as the source's; a restore whose first boot never ran that
  service would keep the "Ubuntu" title. Not changed (it is what any
  update-grub on Mint does); flagged for the user.
- **Can't be closed without another install or restore:** an fsmeta.py
  record of a source and its restore; a HoltTest (needs the guest);
  another disk, grow or fit; a second machine. (`--reformat /=btrfs`: run
  on x13 2026-12-20, R3, PASS.)
