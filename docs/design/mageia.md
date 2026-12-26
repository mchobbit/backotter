# Mageia support

2026-11-27. Prepared ahead of a request to support Mageia, the independent
RPM distribution that descends from Mandriva, with its own installer (DrakX),
package tool (urpmi) and security tool (msec). It is added the same way as
Solus, Leap 16 and PikaOS. **Status: approved 2026-11-27 by the user with every recommended decision (the last section); being finished by the "Finishing plan (2026-12-01)", approved 2026-12-02.** M1,
M2, M3 and M8 are built, and the plain BackShot1 run on the A100 passed
(M9: "What M9 found"; its plain reboot and the Secure Boot state
afterwards are unconfirmed, and the `--luks` run is skipped). M4, M5, M6 and
M10 are done for `mageia10`, and F20 is closed for it (2026-12-26, "What M6
found"). Open: M7 (`mageia10-luks`: its image is built, its test cells are not),
and `mageia10`'s newest GuestTest2 row, a FAIL on log lines only. "Left for the
Mac" lists what remains; the plan's Status table has the detail.

**Conventions.** est. marks an estimate. *Check* marks a fact the sources
leave open. The first guest (M2) settles each one before any code that
depends on it is written. Mageia's facts come from its own sources, read
2026-11-27:

- blog.mageia.org ("The power of 10", 2026-06-30) and mageia.org/en/support;
- the mirror tree `ftp.fau.de/mirrors/Mageia/` (`iso/10/`,
  `distrib/10/x86_64/` with release-notes.html, `isolinux/` and
  `media/media_info/`);
- the drakx and drakx-net gitweb at master (NEWS 18.85; the ISO ships
  `drakx-installer-stage2-18.79`, so master may be slightly newer);
- the Mageia 10 RPMs themselves (kernel-desktop, dracut, grub2, grub2-efi,
  bootloader-utils, drakxtools-backend, mageia-release-common, msec,
  initscripts), unpacked in the session scratchpad;
- Mageia's docker `mkimage.sh` and osinfo-db draft MR !741;
- the download page mageia.org/en/downloads/get/?q=Mageia-10-x86_64.iso,
  which prints the release key's fingerprint;
- drakx-net's `lib/network/shorewall.pm` at gitweb master.

wiki.mageia.org sits behind a bot wall, so anything only the wiki says is a
*Check*. The raw notes, with a URL and drakx `file:line` for each fact, are in
`/Users/mchobbit/Library/Application Support/Claude/side-session-notes/local_c8b25908-9a52-4201-b71a-aae7acb962c0/mageia-facts.md`.
In that file and below, "fsedit.pm:24" means drakx's
`perl-install/fsedit.pm` at master. A cite with an RPM's name ("dracut
`usr/bin/dracut:1241`", "dxb `bootloader.pm:2161`" for drakxtools-backend's
`/usr/lib/libDrakX/`, "msec `network.py:76`") means that file in the Mageia 10
RPM, unpacked in the session scratchpad (temporary). M1 fetched the ISOs
(2026-11-27; "What M1 found" below); before that no ISO had been
downloaded. Code references are to local `main` at d4aea22 plus the
uncommitted tree of the same day.

**Revised 2026-11-27** after a code review and a facts review: dracut's
default name is settled (it is `initrd-K.img`, so the initramfs arms are
dropped); the guest keeps its own NVRAM; the BIOS `install.sh` gap, the
GuestTest2 collector, the HoltTest1 judge rules, msec's sshd_config write,
drakx's numeric `security` and the profile's USB medium are corrected.

## Summary

- **Mageia 10 becomes a supported system** for bko-holt and both archivers.
  It gets:
  - one QEMU guest, `mageia10`, and, if Decision 4 is approved, a second,
    `mageia10-luks`;
  - a SticTest1 entry for each guest;
  - a place in HoltTest1 **1Obscure**;
  - a golden plan and the Test2 registrations;
  - BackShot1 on the A100.
- **Mageia 10, not 9.** Mageia 10 was released on 2026-06-30 and is supported
  until 2028-03-31. Mageia 9 reached EOL on 2026-09-30, so its repositories
  are frozen and a `mageia9` guest would fail vm-update and GuestTest2's
  source rule. The guests are named `mageia10*` (Decision 1).
- **Today `bko-holt dump` refuses Mageia.** There is no `mageia` row in
  `SUPPORTED` (holt/src/osrel.rs:166), and `ID_LIKE="mandriva fedora"` counts
  for nothing (holt/src/osrel.rs:332). That is by design: Mageia only looks
  like Fedora. Its initrd is `initrd-K.img`, it has no BLS entries, its ESP is
  at `/boot/EFI`, it has no shim and SELinux is off.
- **Most of the pieces already exist:**
  - GRUB 2 under `grub2-` names in `/boot/grub2`, as on Fedora and Rocky;
  - dracut;
  - rpm with its database in `/var/lib/rpm`;
  - ext4 on GPT with an ESP in fstab;
  - efibootmgr entries;
  - LUKS2 with a plain `/boot`.
- **Already works, settled by the RPMs:** load's plain dracut rebuild.
  Mageia's dracut 109 is patched to write `/boot/initrd-K.img` by default
  (dracut `usr/bin/dracut:1241-1244, 1265-1268`), and its lsinitrd falls back
  to that name (`usr/bin/lsinitrd:140-143`). So `DRACUT_EACH_KERNEL`
  (holt/src/load/commands.rs:944-955, chosen at :7301) remakes the right file
  and keeps its `--add-drivers` and resume.
- **Four real gaps in bko-holt:**
  1. the `SUPPORTED` row;
  2. dump doesn't see `initrd-K.img` and lists the flavour symlinks
     (`vmlinuz-desktop`) as kernels (holt/src/boot.rs:793-821). That is
     cosmetic for load now; it matters for the record and for K-mga;
  3. load's UEFI `/boot/grub2` arm assumes a signed Fedora GRUB behind shim
     and keeps it as restored (holt/src/load/commands.rs:6387-6395). Mageia's
     grubx64.efi is built on the machine, embeds /boot's location (by UUID or
     partition, *Check*) and file-system module, and has no shim;
  4. drakx's `/boot/grub2/install.sh` names the BIOS install disk, and
     grub2-common's scriptlet re-runs it on a GRUB update. load restores it
     unchanged, so after a restore to a differently named disk, a later
     update installs GRUB to the wrong device (Decision 11).
- **Three traps in the test harness and BackShot1:**
  - In an automatic install at security level 1 or higher, DrakX turns on
    shorewall with no ports open (install/steps.pm:814-824), which blocks
    sshd.
  - The guest boots only through its NVRAM entry: there is no
    `EFI/BOOT/BOOTX64.EFI`, so vm-run's fresh variable store boots nothing.
    The guest keeps its install's `uefi-vars.fd`, as void-zbm does.
  - msec re-applies its settings every hour, and appends a `PermitRootLogin`
    line to sshd_config when it finds none it knows.
- ~5.2 d (est.), plus BackShot1 on the A100 (~0.5 d and about an hour of the
  user's time).

## What M1 found (2026-11-27, the ISOs read offline)

**The inputs** are in Chopin's `/bkoscratch/rebuild-inputs/mageia10/`:

| File | Bytes | Check |
|---|---|---|
| `Mageia-10-x86_64.iso` (classic DVD) | 5697957888 | sha512 `e02d5930…a26fd270`: `sha512sum -c` OK |
| `Mageia-10-Live-Xfce-x86_64.iso` | 4584060928 | sha512 `11ffc1b2…10ca24d1`: `sha512sum -c` OK |
| `*.iso.sha512`, `*.iso.sha512.gpg` | 151/161, 768/776 | `gpgv --keyring ./mageia-release.gpg --output -`: "Good signature from Mageia Release <release@mageia.org>", made 2026-06-28 12:17:49 CEST, using RSA key B21076A0CBE4D93D66A9D08D835E41F4EDCA7A90; the output is byte-identical to the plain `.sha512`, and the literal packet's file name is `Mageia-10-x86_64.iso.sha512` (`…Live-Xfce…` for the other) |
| `mageia-release-key.asc` | 11799 | from keyserver.ubuntu.com by fingerprint |
| `mageia-release.gpg` | 8622 | that key alone, exported as a binary keyring for gpgv (fpr B21076A0CBE4D93D66A9D08D835E41F4EDCA7A90, rsa4096, created 2012-04-18, expires 2029-12-31; sha256 `149afd66…a341311b`) |

The pinned fingerprint is checked by building the keyring from that one key
(`gpg --export B21076A0…`) and verifying with gpgv against it alone.
Downloads ran at about 1-2 MB/s for the whole house link (a ranged fetch over
five mirrors, ~2 h for both), so a refetch on another host costs as much: copy
from Chopin instead.

**The DVD's boot layout (correction).** The DVD has **no `isolinux/`**:
the kernel and installer initrd are **`/boot/vmlinuz`** (15274496 B) and
**`/boot/all.rdz`** (143533364 B), booted by GRUB 2 for both BIOS (eltorito)
and UEFI. `EFI/BOOT/grub.cfg` searches the label `Mageia-10-x86_64` (the
volume id) and sources `/boot/grub2/grub.cfg`, whose "Install Mageia" entry
is `$linux $boot/vmlinuz lang=$lang kbd=$kbd automatic=method:cdrom audit=0
noiswmd vga=791 splash quiet` plus `$initrd $boot/all.rdz` (linuxefi/linux16).
So `automatic=method:cdrom` is in the stock entry, as the notes said of
isolinux.cfg. The `isolinux/x86_64/` paths in the facts notes are the mirror's
`distrib/10/x86_64/isolinux/`, not the DVD. Stage 2 is
`/x86_64/install/stage2/mdkinst.sqfs` (also `rescue.sqfs`); the media are
`/x86_64/media/{core,nonfree}`, named in media.cfg **`Core Release
(Installer)`** and **`Nonfree Release (Installer)`** (`askmedia=1`,
`suppl=1`; the non-interactive auto install never asks for supplementary
media, install/steps.pm:358). The DVD ships drakxtools-backend **18.80**.

`all.rdz` is an early microcode cpio followed by a zstd cpio: **stage 1 is now
dracut-based** (dracut `init`, `initqueue`, hook
`cmdline/29-parse-mgainstaller.sh` setting `root=mgainstaller`, and the
`/sbin/stage1` newt binary with its AUTOMATIC/KICKSTART code). How it treats
`console=ttyS0` stays M2's *Check*.

**auto_inst keys, from the DVD's stage 2** (`usr/lib/libDrakX/install/`):

- The template's keys (any.pm:957): `locale authentication mouse net timezone
  superuser keyboard users partitioning isUpgrade manualFstab nomouseprobe
  crypto security security_user autoExitInstall X services postInstall
  postInstallNonRooted`, plus `default_packages` (:948), `partitions`
  (:950-955, fields `fs_type hd level mntpoint options parts size VG_name`)
  and `enabled_media` (:967). Any other key of `$o` is read too, since the
  file is `eval`ed into the installer's hash (any.pm:1108-1131) and the
  command line's values only fill keys the profile lacks (`add2hash_`).
- **`firewall_ports`** is not in the template but is read directly:
  `configure_firewall` (steps.pm:814-826) sets it to `''` when
  `security >= 1` and the key doesn't exist, then calls
  `drakfirewall::set_ports(…, 0, $ports, 'log_net_drop')` and turns on
  mandi-ifw `psd`. The format is space-separated `PORT/PROTO`
  (network/shorewall.pm:139-146), so **`firewall_ports => '22/tcp'`** opens
  SSH. `security` is numeric, as the spec says.
- **`enabled_media`**: a list of media **names** (any.pm:536-540), so
  `[ 'Core Release (Installer)' ]` on the DVD.
- **Package selection.** In the non-interactive auto install,
  `install::steps::choosePackages` selects from rpmsrate **only when
  `compssListLevel` exists** (steps.pm:376-377); without it the install gets
  only basesystem, the bootloader, the kernel and `default_packages()`'s
  hardware list (any.pm:579-592, 789-845), which is not a desktop and
  probably has no openssh-server. So the profile sets **`compssListLevel =>
  5`** (the interactive default, `pkgs::rpmsrate_rate_default`, as
  steps_interactive.pm:379) and **`compssUsersChoice => { … }`**: a hash of
  rpmsrate flags, which any.pm:1157-1169 renames to `rpmsrate_flags_chosen`,
  prefixing `CAT_` to each when none has it and adding `CAT_SYSTEM`. Without
  it, the compssUsers groups' `default_selected` decide
  (any.pm:693-704). The flags are compssUsers.pl's, e.g. `PLASMA X
  ACCESSIBILITY THEMES` (Plasma Workstation), `XFCE X THEMES ACCESSIBILITY`,
  `NETWORKING_REMOTE_ACCESS_SERVER` (SSH Server), `CONFIG`, `EDITORS
  TERMINALS TEXT_TOOLS SHELLS FILE_TOOLS` (Console Tools). Also read:
  `default_packages` (a list of names, any.pm:848), `skipped_packages`,
  `keep_unrequested_dependencies`, `kernel_extension`, `meta_class`
  (install2.pm:597, 678), `media` (any.pm:517).
- **No LUKS key** anywhere in the auto path: `dmcrypt_key` is set only by
  diskdrake's interactive dialogs (diskdrake/interactive.pm:519-533,
  979-989, 1309) and read by fs/dmcrypt.pm:106-117. Decision 4's install.sh
  path stands. The DVD's luksFormat is as the notes said
  (`--cipher=aes-xts-benbi --key-size=512 luksFormat --batch-mode`, no
  `--type`), and `defaultFS` is ext4 (fs/type.pm:305).
- **Don't pass `text` with kickstart.** `text`/`newt` sets `interactive =>
  'curses'` at parse time (install2.pm:699); the auto install then runs
  steps_curses with `installPackages` and `configureNetwork` pushed into
  `interactiveSteps` (steps_auto_install.pm:29-37), so it may stop and ask.
  Without `text`, it runs `steps_auto_install_non_interactive`, which
  prints "Entering step …" to stdout and needs no UI. A profile can also
  force it with `interactive => ''`. M2 boots without `text`.

**What `isKeyUsb` tests** (detect_devices.pm:201): `usb_media_type` begins
with `Mass Storage` and `media_type eq 'hd'`. `media_type` is `hd` for an
`sd*` SCSI disk (getSCSI, :243-312); `usb_media_type` is copied from the
`usb_probe()` entry whose vendor and product ids match the disk's USB parent
(complete_usb_storage_info, :161-180), and `usb_probe()` reads
**`/sys/kernel/debug/usb/devices`** (debugfs; :1039-1049), which
modules.pm:276-283 mounts when a `bus/usb` driver is loaded. So the profile
stick must be a real USB mass-storage `sd` disk: QEMU
`-device qemu-xhci -device usb-storage,…` (class 08, so ldetect says "Mass
Storage|…") qualifies; a virtio disk doesn't. `removable_media__early_in_install`
(any.pm:1373-1381) takes the key's partitions (`hds_fstab`) **and** raw disks
that are keys or `media_type 'fd'`, so a whole-disk FAT image works, and an
`fd` (legacy or USB UFI floppy) does too. Whether debugfs is mounted in time
when xhci is built into the installer kernel is M2's *Check*; the fallback is
an `isa-fdc` floppy.

**Decision 11 settled: install.sh re-runs on every GRUB update, BIOS and
UEFI.** From the DVD's RPM headers (same versions as core/release):

- `grub2-2.12-15` **%post**: `if [ $1 -eq 2 ]; then touch
  /boot/grub2/updtrans; fi`; `grub2-efi-2.12-15` %post does the same, after
  `ln -fs EFI /boot/efi` when `/boot/efi` is absent and `/boot/EFI`
  exists. So every upgrade of either package makes `updtrans` (not %pre).
- `grub2-common` **%posttrans**: when `updtrans` exists, `/boot/grub2/install.sh` is a file,
  `/usr/sbin/detectloader` is executable and `DURING_INSTALL != 1`: `LOADER=$(/usr/sbin/detectloader)`; `[ "$LOADER" =
  "GRUB2" ] && /boot/grub2/install.sh ||:`; then `rm -f updtrans`. Its
  trigger on grub2/grub2-efi only reruns `grub2-mkconfig`.
- `detectloader` (bootloader-utils) is `bootloader-config --action
  detectloader`, which prints `uc(main_method)` of `bootloader::read`
  (dxb bootloader-config:348-350). On **UEFI** read says `grub2` when
  `/boot/EFI/EFI/mageia/grubx64.efi` exists (bootloader.pm:301-309), so a
  restored UEFI system re-runs plain `grub2-install` on the next update,
  which rewrites `EFI/mageia/grubx64.efi` and the NVRAM entry: self-healing.
  On **BIOS** it reads the MBR of the `/dev/…` named in install.sh
  (`read_grub2_install_sh`, :414-423; `typeOfMBR`, :316). After a restore to
  a disk with another name, that device is missing or another disk, so
  detectloader prints nothing and **install.sh silently doesn't run**: the
  MBR's boot code stays old while `/boot/grub2/i386-pc` is updated, the
  mismatch the scriptlet's own comment warns of. If the old name is another
  disk with a GRUB MBR, GRUB goes there. **Decision 11's recommended rewrite
  is needed.**
- drakx writes install.sh with `renamef(install.sh, install.sh.old)` first
  (bootloader.pm:2161-2177), so installs carry an `install.sh.old` too.
- **How Mageia's grub2-install finds the ESP:** it has no Mageia patch for
  it (its strings have no `/boot/EFI`); upstream grub-install tries
  `BOOTDIR/efi`, and grub2-efi's %post symlink **`/boot/efi -> EFI`** makes
  that the ESP. So an installed system has a `/boot/efi` symlink beside
  `/boot/EFI`, and dump and load must keep it (load still passes
  `--efi-directory` explicitly, Decision 5).

**remove-old-kernels 1.0.6** (`/usr/sbin/remove-old-kernels`, `rok` a
symlink; bash):

- Flags: `-a` automatic (root, no questions); `-n N` keep N this time only
  (**minimum 2**, default 3; `NBK < 2` becomes 2); `-N N` writes NBK to the
  cfg; `-t` test (urpme simulated); `-p` preview the `urpme` commands; `-c`
  automatic only if `CRON=1`; `-A 0|1` the weekly cron on/off; `-f`/`-F`
  alternative cfg; `-q`/`-Q` advanced mode (keeps VirtualBox and xtables
  kernels and -devel of kept kernels); `-m` no colours; `-l` log; `-v`.
- vm-update's call: **`remove-old-kernels -a -m -n 2`**. It refuses to run
  (FATAL) when `/lib/modules/$(uname -r)` is missing; never removes the
  running kernel (flag U) or the `*-latest` metapackages (excluded from the
  list); counts `/boot` files matching `vmlinuz.*\.mga[0-9]{1,2}` (so not the
  `vmlinuz-desktop` symlinks); keeps the newest N per flavour in
  `rpm -qa --last` order and removes the rest with `echo y | urpme --auto`.
  In `-a` mode it exits at once when fewer kernels than N are in /boot.
- dnf's `installonly_limit` in `/etc/dnf/dnf.conf` raises N when larger;
  Mageia's dnf.conf (lib64dnf5_2-5.4.0.0-3) has only a comment and `[main]`, so it doesn't.
- Side effects: every root run `sed -i`s `/etc/remove-old-kernels.cfg` (a new
  inode and mtime even when unchanged).
  `/etc/cron.weekly/remove-old-kernels.cron` runs `-c -m` (cfg `NBK=3`,
  `CRON=1`), logging to `/var/log/remove-old-kernels.log`.
- **`dnf` exists:** `/usr/bin/dnf -> dnf5` (dnf5-5.4.0.0-3), which settles
  the Packages row's *Check*.

**The Live Xfce ISO** (volume id `Mageia-10-Live-Xfce-x86_64`):

- The root squashfs is **`/loopbacks/distrib.sqfs`** (4351066112 B, a
  multi-extent ISO file: Linux's iso9660 loop mount reads it whole;
  isoinfo shows two extents). Kernel and initrd `/boot/vmlinuz`,
  `/boot/initrd.img`; boot argument `root=mgalive:LABEL=Mageia-10-Live-Xfce-x86_64`
  (the "Install Mageia Live" entry adds `install`).
- In it: Mageia 10, kernel `6.18.35-desktop-1.mga10` (`/boot/initrd-….img`),
  `urpmi`, `urpmi.update`, `draklive-install`, `bootloader-config`, dracut,
  cryptsetup, parted, sgdisk, efibootmgr, mke2fs, mkfs.fat.
- **No GRUB in the live root** (no `grub2-install`). GRUB comes from the
  ISO's own media, `/var/local/mga_rpms/{core,nonfree}` (547 MiB),
  configured in urpmi.cfg as **`Live Core`** and **`Live Nonfree`** (key id
  80420f66): grub2, grub2-common, grub2-efi (x86_64 and i686),
  grub2-mageia-theme, refind, kernel-desktop-devel, dkms, the NVIDIA and
  Broadcom drivers. So mageia-bootstrap.sh (M8) installs GRUB into the
  target from that medium (urpmi's `--media 'Live Core'`) or from the
  online mirror.

## What M2 found (2026-12-01, the mageia10 guest)

**The build.** `rebuild-on build mageia10 --reserve 16 4` (pick-host gave
Chopin; `--dir /bkoscratch/rebuild-mageia10`, since a root-owned
`__pycache__` in Chopin's `/bkoscratch/rebuild/testvm` stops rebuild-on's
`rm -rf`). DrakX's auto install took **141 s** (not 30-45 min: the DVD is in
the page cache, and the install is ~1,320 packages), the whole build 4 min.
The disk is 2.7 GiB, `/` uses 2.6 GB. Two earlier builds (2026-11-28) failed
on the profile and were fixed there: auto_allocate without `partitions`
makes no ESP ("You must have a ESP FAT32 partition mounted in /boot/EFI"),
and without `enabled_media` every medium stays ignored ("no choosen
media"). Published from Chopin as **`mageia10 i602bf118391ffdc9`** (latest),
relinked on cinqcent, cage, czerny and choubox; Chopin's full copy is
`vms/mageia10` (shared with the store's objects). make-mageia.sh's check
boot runs alone on vm-run-options (`--uefi --no-secure-boot --guest-vars
uefi-vars.fd`, `--snapshot`) and came up through `Boot0001* mageia`
(BootCurrent 0001); rebuild-one.sh's own boot check agreed.

**Install facts the earlier sections left as *Check*:**

- **Serial install and the USB key work.** `console=ttyS0,115200n8` without
  `text` runs `steps_auto_install_non_interactive` with "Entering step …"
  on the serial console; `kickstart=floppy` found `auto_inst.cfg.pl` on the
  qemu-xhci usb-storage key (debugfs is mounted in time). No `isa-fdc`
  needed, and no HTTP profile.
- **Package selection** (`compssListLevel => 5` + `compssUsersChoice`):
  Xfce is in (xfce4-session 4.21.1, xfwm4, lightdm enabled,
  x11-server-xorg, plymouth), `task-xfce` isn't (rpmsrate picks packages,
  not the task). `grub2` (the BIOS package) isn't installed, only
  `grub2-efi` and `grub2-common` 2.12-15. The written template
  `/root/drakx/auto_inst.cfg.pl` drops `compssUsersChoice`.
- **os-release:** `ID=mageia`, `VERSION_ID=10`, `ID_LIKE="mandriva fedora"`,
  `NAME="Mageia"`, `PRETTY_NAME="Mageia 10"`. Kernel
  `6.18.35-desktop-1.mga10`.
- **`/boot`'s names:** `vmlinuz-6.18.35-desktop-1.mga10`,
  `initrd-6.18.35-desktop-1.mga10.img` (mode 600), `config-`, `System.map-`,
  `symvers-K.xz`, and the flavour-less symlinks **`vmlinuz ->
  vmlinuz-K`** and **`initrd.img -> initrd-K.img`** (not `vmlinuz-desktop`),
  plus `/boot/dracut/` (empty) and **`/boot/efi -> EFI`**.
- **`lsinitrd -m`: no systemd.** dracut-109, host-only
  (`hostonly="yes"`, `hostonly_cmdline="yes"`), and Mageia's dracut config
  has **`omit_dracutmodules+=" network systemd "`**. Modules: bash fips
  fips-crypto-policies i18n drm plymouth fs-lib kernel-modules
  kernel-modules-extra qemu qemu-net rootfs-block terminfo udev-rules
  virtiofs initqueue usrmount base shell-interpreter shutdown. So
  **BackShot1's LUKS family is not S** (`lk_dracut_systemd` is false):
  M7/M8 must take the non-systemd dracut family (dracut's `crypt` module,
  `cryptroot-ask`), and `console-boot.py`'s PROMPT for mageia10-luks is
  dracut's "Enter passphrase for …", not systemd's. The resume drop-in is
  `/etc/dracut.conf.d/51-mageia-resume.conf` (`add_device+=" UUID=SWAP "`),
  and the command line carries `resume=UUID=SWAP`.
- **Layout:** GPT; `vda1` 299 MiB **ESP, type C12A7328-F81F-11D2-BA4B-00A0C93EC93B**
  (EFI System; `pt_type 0xef` maps to it), vfat at `/boot/EFI`
  (`iocharset=utf8`); `vda2` 27.7 GiB ext4 `/` (`relatime,acl`); `vda3` 4 GiB
  swap; no `/home`. fstab by UUID, with "# Entry for /dev/vdaN :" comments
  and a `none /proc proc` line.
- **The ESP's tree:** `EFI/mageia/grubx64.efi` (163840 B) only, and an
  **empty `EFI/BOOT/`** (dated 2025-06-27, from a package). **No
  `EFI/BOOT/BOOTX64.EFI`** and **no `EFI/mageia/grub.cfg` stub**
  (`gen_grub_cfgstub` isn't run). The NVRAM entry is `Boot0001* mageia
  HD(1,GPT,PARTUUID,…)/File(\EFI\mageia\grubx64.efi)`, first in BootOrder.
- **grubx64.efi's prefix is by partition number: `(,gpt2)/boot/grub2`**, no
  `search.fs_uuid`. So a restore that renumbers `/`'s partition breaks it
  until grub2-install reruns (M3's UEFI arm runs it, `--no-nvram`); a
  `--reformat` (new UUID) doesn't.
- **install.sh** is the 13 bytes `grub2-install` (no newline, no device: the
  UEFI form); no `install.sh.old` on a fresh install.
- **grubenv** is 1024 bytes: the two header lines,
  `saved_entry=gnulinux-simple-ROOTUUID`, `boot_success=0`, then `#` padding
  (`GRUB_SAVEDEFAULT=true` rewrites saved_entry at each boot, with the same
  bytes when the same entry boots; `grubenv.old` beside it).
  `/etc/default/grub`: DrakX writes `GRUB_CMDLINE_LINUX_DEFAULT="nokmsboot
  noiswmd resume=UUID=… console=ttyS0,115200n8 audit=0"` (the installer's
  console carried over), `GRUB_DEFAULT=saved`, `GRUB_SAVEDEFAULT=true`,
  `GRUB_ENABLE_CRYPTODISK=y`, `GRUB_DISABLE_OS_PROBER=false`,
  `GRUB_TIMEOUT=10`, `GRUB_DISTRIBUTOR=Mageia`. grub.cfg's entries `search
  --fs-uuid` root and `linux /boot/vmlinuz-K`, `initrd /boot/initrd-K.img`.
- **shorewall:** enabled and active; `interfaces` `net enp0s2 detect`;
  zones `net ipv4`, `fw firewall`; policy `fw net ACCEPT`, `net all DROP
  info`, `all all REJECT info`; `rules.drakx` `ACCEPT net fw tcp 22 -` (from
  `firewall_ports => '22/tcp'`). Without that key SSH would be dropped.
- **msec:** `BASE_LEVEL=standard` in `/etc/security/msec/security.conf`.
  **msec's append happened during the install**: sshd_config ends with
  `PermitRootLogin without-password` (line 123, after the stock
  commented `#PermitRootLogin prohibit-password`). `sshd -T` prints
  `permitrootlogin without-password`, so **OpenSSH 10.0 still takes the
  alias** (adopt's fix stands). `/etc/ssh/sshd_config.d/` has
  `20-systemd-userdb.conf` and `50-mageia.conf`; `passwordauthentication
  yes`.
- **Network:** initscripts `network` service (enabled), no
  NetworkManager; `ifcfg-enp0s2` (`BOOTPROTO=dhcp ONBOOT=yes METRIC=10`).
  The card is `enp0s2` both in the installer and installed.
- **Hostname:** `/etc/hostname` `mageia10` (no newline), from the profile's
  `network.HOSTNAME`; `hostnamectl` agrees after reboots. DrakX's own
  default is not seen (the profile sets it).
- **urpmi media:** the install leaves `Core Release (Installer)` and
  `Nonfree Release (Installer)` (ignored), both `cdrom://`. make-mageia.sh's
  first boot replaces them by `urpmi.addmedia --distrib --mirrorlist
  '$MIRRORLIST'`: active **`Core Release`** and **`Core Updates`**, 45 media
  in all (the rest `ignore`), key id 80420f66, `mirrorlist: $MIRRORLIST` (the
  literal, expanded by urpmi).
- **`/root/drakx`** (mode 700): `README`, `auto_inst.cfg.pl` (9.2 KB, with
  the password hashes), `ddebug.log` (~1 MB), `install.log`,
  `package_list.pl`, `report.bug` (~1.2 MB), `stage1.log`, and our
  `bko-post-install.log`.
- **Boot noise:** every boot leaves `lm_sensors.service` and
  `mdmonitor.service` failed (state `degraded`); the first boot also fails
  `sshd-keygen@rsa` and `sshd-keygen@ed25519` (the three instances race on
  one script; all six host keys exist after it). `mandriva-everytime` is
  enabled; `/etc/sysconfig/msec` doesn't set `SECURE_LEVEL`; `/etc/issue` and
  `/etc/issue.net` are both rewritten at every boot, with the same bytes
  (settled 2026-12-01: Rehearsed, "bs1-manifest"). `/etc/sysconfig/harddrake2` has
  `kernel kernels previous_hw service.conf xorg`.
- **dnf:** `/usr/bin/dnf -> dnf5` is installed; urpmi 8.136,
  remove-old-kernels 1.0.6, kernel-desktop-latest.

**vm-update --try** (on Chopin, `--hosts chopin`): **ok** in 22 min.
Linux.urpmi took 248 packages from Core Updates (urpmi restarts itself
after its own update, 8.136 to 8.137), among them kernel-desktop
6.18.60-1, openssh 10.0p1-4.1, drakxtools 18.87 and **grub2-efi and
grub2-common 2.12-15.1**, so grub2-common's %posttrans ran install.sh
(Decision 11) on UEFI; the guest rebooted on its NVRAM entry into
`6.18.60-desktop-1.mga10`, and the host mounts its overlay (ext4 `/`, vfat
`/boot/EFI`). remove-old-kernels kept both kernels (two, its minimum).
Test2 ledger row `chopin-20261201T073341Z-1233ef2b`. The overlay (1766 MiB)
was thrown away: the published image is still the fresh install.

**The Live Xfce ISO's root squashfs** (for M8's mageia-bootstrap.sh) is
`/loopbacks/distrib.sqfs` (What M1 found), not `distrib-lzma.sqfs`.

## What M3 did (2026-12-01, bko-holt)

All in `holt/`, tested by `testvm/holt-warm test mageia-m3` (pick-host gave
Chopin): every test passes and no golden plan moved
(tests/golden_plans.rs, the corpus untouched).

- **`SUPPORTED`:** `("mageia", "10", "Mageia 10")` after Rocky, by the
  major; osrel's `mageia` test takes the guest's os-release and refuses 9,
  11, `ID=openmandriva` (ID_LIKE `mandriva fedora`), `ID=mageia-remix` with
  `ID_LIKE=mageia`, and any ID whose ID_LIKE names mageia. README's list
  names it.
- **`kernels_json` (Decision 6):** a `vmlinuz-X` or `kernel-X` that is a
  symlink to another listed kernel's `vmlinuz-W` isn't a kernel (generic:
  Slackware's `vmlinuz-huge` and `vmlinuz-generic` go too, in new dumps;
  its scenarios read `boot.slackware.kernels`, which is unchanged); then
  `/boot/initrd-{v}.img` is looked up last, after Debian's, Fedora's and
  booster's names. `initrd-` is not a source of versions (its
  `initrd-desktop.img` link would name a flavour). M2's guest has no
  `vmlinuz-desktop` link at all (only `vmlinuz` and `initrd.img`, which
  were never versions), so on mageia10 the lookup is what changes:
  `initrd_bytes` is set. Slackware -current's `initrd-K.img` gets its
  size too; nothing in load reads it there (only Gentoo's arm does).
- **UEFI (Decision 5):** keyed on `os.id == mageia` without shim, Mageia
  skips Fedora's keep-the-ESP arm and takes the generic `("grub", true)`
  arm, whose `grub-install` is now `grub_tool("install")` (`grub2-install`
  for `/boot/grub2`; only Mageia reaches that arm with `/boot/grub2`, so
  no other plan changes): `chroot T grub2-install --target=x86_64-efi
  --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram`, the
  fallback `cp` when the dump's ESP inventory says `EFI/BOOT/BOOTX64.EFI`
  is a copy of `EFI/mageia/grubx64.efi` (and the `--reformat` renewal and
  `--removable` copy as for Alpine/Arch), `grub2-mkconfig -o
  /boot/grub2/grub.cfg`, then efi_entries' "mageia" entry. Its note:
  "Mageia: GRUB 2 without shim, so grub2-install writes
  EFI/mageia/grubx64.efi again (…); the boot entry is made by efibootmgr".
  Fedora's shim note no longer shows for Mageia. install.sh isn't touched
  on UEFI.
- **BIOS install.sh (Decision 11):** after `grub2-install --target=i386-pc
  DISK`, `mageia_install_sh` (load/commands.rs) rewrites
  `/boot/grub2/install.sh` to `grub2-install LINK` only when it is the
  one-line `grub2-install /dev/…` form; GNU `sed -i` on line 1, so a
  missing final newline stays missing. DISK is the rescue system's name
  (`/dev/vdb`, `/dev/sdb`), which the restored machine can give another
  disk or none (the stick and the backup drive enumerate beside the
  internal disk in the rescue; both reviews of M3/M8 found M3's bare DISK
  could point a later GRUB update at the stick), so LINK is DISK's
  `/dev/disk/by-id/` link, read in the rescue when the command runs: a
  model-and-serial one (`ata-`, `scsi-`, `virtio-`, `nvme-` other than
  `nvme-eui.`/`nvme-nvme.`) first, then `wwn-`, then `nvme-eui.`. A USB
  disk (any `usb-` link), a disk with no such link, UEFI's plain
  `grub2-install`, a `--removable` form, more than one line, a line naming
  LINK already, or no file are left alone, with a log line saying why
  (`mageia_install_sh_rewrite_runs` runs the command on each, against a
  stand-in by-id directory). Left alone, the line names the source's disk,
  which is right when the restore goes back to the same machine; the plan
  note says so.
- **detectloader takes a by-id path (*Check* settled from the DVD's
  drakxtools-backend-18.80-1.mga10, 2026-12-01):** `read_grub2_install_sh`
  (bootloader.pm:414-423) takes the first `m!(/dev/\S+)!`, so the whole
  link; `bootloader::read` hands it to `partition_table::raw::typeOfMBR`
  (bootloader.pm:316; raw.pm:60), which opens `devices::make($dev)`, and
  `make` (devices.pm:136-144) returns an existing path as it is (it only
  `mknod`s missing names), so the open follows the symlink to the disk's
  MBR. grub2-install itself resolves the link. Still to see on a running
  BIOS Mageia: a GRUB update with `updtrans` re-running the rewritten line
  (no BIOS guest, Decision 10).
- **`grub2-efi`** in `grub_efi_packages` (so `loader.package` is
  `grub2-efi` on UEFI; `grub2` stays out of the BIOS list), and
  `grub2-efi`, `bootloader-utils`, `kernel-desktop-latest` and
  `kernel-server-latest` in `PACKAGES`.
- **`mageia`** in `release_label`'s SYSTEMS (`mageia-10-x86_64`,
  `mageia-10-live-xfce-x86_64` kept; `mageia10` and `mageia-desktop` not).
- **Scenarios** (holt/src/scenarios/mageia.rs): `mageia_uefi` (the guest's
  layout: ESP at /boot/EFI with the `/boot/efi -> EFI` link and an empty
  `EFI/BOOT/`, two kernels with `initrd-K.img`, the flavour-less links and
  a `vmlinuz-desktop` link; the plan's order dracut, grub2-install,
  grub2-mkconfig, efibootmgr; no `grub-install`, `initramfs-`, `i386-pc`,
  `install.sh`; and the fallback copy when BOOTX64.EFI is GRUB's),
  `mageia_bios` (MBR with GRUB's boot.img, install.sh `grub2-install
  /dev/sda` rewritten to `/dev/vdb`, between grub2-install and
  grub2-mkconfig), `mageia_install_sh_rewrite_runs` (Linux only) and
  `mageia_luks_plain_boot` (ESP, ext4 /boot, LUKS2 `crypt_vda3` holding /:
  luksFormat with the UUID, open, then the same boot stage; the crypttab
  name is a stand-in until M7 shows DrakX's).
- Not settled here: whether Mageia's boot.img is classed `grub2` (the
  scenario's MBR is the shared sample; no BIOS guest).

## What M8 built (2026-12-01, code only; rehearsed below)

- **bs1-adopt:** the 12th `pkg_install` column (MAGEIA: openssh-server,
  python3, util-linux, avahi) and its `mageia` arm ahead of apt and dnf;
  `urpmi_add` (`mageia_media` first: an active medium not named
  `… (Installer)`, else it stops and names `urpmi.addmedia --distrib
  --mirrorlist '$MIRRORLIST'`; `urpmi --auto`, again after `urpmi.update
  -a`); efibootmgr's `mageia)` arm; `shorewall_open` for shorewall and
  shorewall6 when running (`rules.backshot1`, 0600, ACCEPT ZONE FW tcp 22 /
  udp 5353 for each zone of `interfaces`, the firewall zone from `zones`;
  `INCLUDE rules.backshot1` appended to `rules`; check and restart only on
  a change); `PermitRootLogin without-password` at the top of the main
  sshd_config on Mageia, above its Include (msec's value).
- **The hostname *Check*:** M2 saw `hostnamectl`'s name hold across
  reboots, so no fix is needed; whether `/etc/sysconfig/network` has a
  `HOSTNAME=` line wasn't recorded. adopt rewrites such a line when there
  is one (`mageia_hostname`), which costs nothing.
- **bs1-luks:** `/boot/initrd-K.img` in `lk_current_image`.
- **The LUKS family, redone after M2:** Mageia's dracut omits systemd, so a
  DrakX LUKS install is family A (bs1-luks: "dracut without its systemd
  module"). `mageia-bootstrap.sh --luks` keeps family S by writing
  `/etc/dracut.conf.d/99-bko-mageia-systemd.conf` (`omit_dracutmodules`
  without systemd, `add_dracutmodules+=" systemd crypt "`), checks that
  each `initrd-K.img` has both modules, and puts `rd.luks.uuid=` in
  `GRUB_CMDLINE_LINUX`. The prompt is then systemd's. `mageia10-luks` (M7,
  DrakX's own initrd) stays family A unless M7 adds the same drop-in;
  console-boot.py's PROMPT there is dracut's.
- **mageia-bootstrap.sh** `[--luks] [--detach] SERIAL INPUTS_DIR KEYS_DIR
  HOSTNAME`, on gentoo-bootstrap.sh's frame (flock, detach, on_exit
  cleanup, `old-partuuids`, NVRAM by the stick's efibootmgr): the Live ISO
  pinned by SHA-512, its root under a tmpfs overlay in a private
  `/run/bko-mageia/mnt`, file systems made by the live root's mkfs, `urpmi
  --urpmi-root /target` from the mirror list (Core Release and Updates;
  `BKO_MAGEIA_MIRROR` takes one mirror instead), the cache bound from
  `INPUTS_DIR/urpmi-cache`, then the target's media swapped for
  `$MIRRORLIST` as make-mageia.sh's first boot does. Choices that differ
  from the bullets above: GRUB by `grub2-install --no-nvram` and the entry
  made with the stick's efibootmgr (same result, no efivarfs needed in the
  chroot); `GRUB_DISABLE_OS_PROBER=true` (os-prober would scan the stick
  and the drive); no `nokmsboot` (DrakX adds it for QEMU's card); the
  swap plain beside a LUKS `/`; cryptsetup's own defaults
  (aes-xts-plain64), not DrakX's `aes-xts-benbi`; network by DrakX's
  `ifcfg-NAME` for each wired interface the stick sees, with initscripts'
  `network` and dhcpcd (the DVD has no dhcp-client); Xfce by `task-xfce`
  (on the mirror, not the DVD). Package names checked against the DVD's
  RPMs and the mirror's `core/release` synthesis (avahi and task-xfce are
  only on the mirror).
- **mageia-bootstrap-qemu.sh** `[--luks] TEST_IMG INPUTS_DIR WORK_DIR
  [PORT]`, on gentoo-bootstrap-qemu.sh's frame; the plain mode also runs
  bs1-adopt twice (shorewall, sshd -T). lm_sensors and mdmonitor failing
  are noted, not counted (DrakX's install fails them too).
- **Tests:** testvm/test2/tests/test_bs1_mageia.py (28: the arms above on
  fakes, the passphrase file's checks, the wired-interface filter, the
  usage, the ISO pin, the key read only by path; the dracut drop-in on bash
  4); test_bs1_slackware's column count is 12 now.

## Rehearsed (2026-12-01, QEMU only)

All three rehearsals PASS, after four fixes found by them. The
rehearsals used neither the A100, mybig512 nor the rescue stick; the A100's
own run came later that day ("What M9 found"). Placed by `testvm/pick-host`
(chopin, cinqcent, cage), each under `cmp-run.sh --reserve`; TEST_IMG
`backotter-live-linux-dev.20261201.bf65165-amd64.img`; bko-holt M3's
static build (`bko-holt 0.2.6`, sha256 `dbed9368…c9c0a5`: bda2080d only
touches BIOS) beside holt-bin's rustic-bko (rel16).

| Rehearsal | Host | Result |
|---|---|---|
| `mageia-bootstrap-qemu.sh` (plain) | chopin | run 1 FAIL (`sshd-keygen@rsa` failed), run 2 **PASS**: install 246 s (urpmi 106 s from the cache; 795 s and 664 s uncached), 1345 packages, NVRAM boot, adopt twice ("allowed already", no file changed) |
| `mageia-bootstrap-qemu.sh --luks` | cinqcent | run 1 FAIL (`/` opened as `luks-UUID`), run 2 FAIL (the passphrase in lightdm.log), run 3 **PASS**: typed boot, adopt family S twice, drive boot UNLOCK=drive 35 s after power-on, no-drive boot typed (attended), the passphrase in no argv/environ, log or file |
| `bs1-qemu.py --nic-slot2` on `mageia10` | cage | run 1 FAIL (source never answered), run 2 FAIL (5 unexpected files), run 3 **PASS** (`mageia-10-20261201-082958`, verify 0 unexpected), then a plain reboot of the restored guest: 0 unexpected |

What the rehearsals settled and fixed:

- **The NIC *Check* (Risks, "harddrake and shorewall on new hardware"):
  settled, SSH is refused.** bs1-qemu.py's q35 puts the card in slot 4
  (`enp0s4`, after its USB controller and NVMe), vm-run's in slot 2
  (`enp0s2`, the name the guest's shorewall `interfaces` has). The card was
  in no zone and shorewall's `all all REJECT` answered every SYN to 22 with
  a RST. bs1-qemu.py has `--nic-slot2` now (the card first, `addr=0x2`), for
  this guest only; the A100 keeps its card, and the bootstrap writes the
  name the stick sees.
- **sshd-keygen raced at the first boot.** `sshd-keygen@rsa` and `@ecdsa`
  start together and Mageia's `sshd-keygen` makes every missing type in
  each, so one failed ("Generating SSH2 RSA host key: [FAILED]"), a failed
  unit. mageia-bootstrap.sh now runs `ssh-keygen -A` in the target after
  the fixed ed25519 key, as DrakX's install has its keys.
- **Mageia's dracut isn't host-only, so crypttab wasn't in the initrd**
  (M8 assumed it was). `rd.luks.uuid` then opened `/` as `luks-UUID`,
  `systemd-cryptsetup@crypt_root` failed after the switch, and adopt
  recorded `luks-UUID`. The drop-in now adds `install_items+="
  /etc/crypttab "`, and the script stops if an initrd has no `crypt_root`
  line. With it the volume is `crypt_root` throughout, as the brief wants.
- **The rehearsal typed into lightdm.** type-luks-passphrase.py's later
  rounds landed in the greeter, which logs what it is given as a user name,
  so the passphrase was in `/var/log/lightdm/lightdm.log`. A rehearsal
  artifact (a person types once, at the prompt), fixed in
  mageia-bootstrap-qemu.sh: the typer stops when the serial console shows
  `Finished Cryptography Setup for crypt_root`.
- **bs1-manifest (the spec's list, by a reboot):** the restore's first boot
  and a plain reboot of the restored guest changed the same five paths.
  `etc/issue`, `etc/issue.net` (mandriva-everytime), `harddrake2/kernel`
  and `harddrake2/xorg` come back with the same bytes and new mtimes
  (`MAGEIA_REMADE`); `harddrake2/previous_hw` has other bytes at each boot
  (`MAGEIA_EXPECTED`). Only on a baseline with `etc/mageia-release`. No
  msec file, no sshd_config append, no resolv.conf.
- **msec on the A100 (M9, `mageia-10-20261201-102000`):** verify failed
  only on `etc/security/msec/perms.conf` and `security.conf`, same bytes
  with new mtimes: msec.service (`msec -q`, `msecperms -q`) rewrites both
  at every boot. The QEMU rehearsal didn't see it; the A100, hand-installed
  from the Live ISO by the user via draklive-install, did. Both are in `MAGEIA_REMADE` now.
- **The M8 risks:** `urpmi --urpmi-root` in the live chroot imported
  mageia-repos-keys and chose defaults without asking; `shorewall check`
  in the chroot passed; initscripts' `network` with dhcpcd brought the NIC
  up at the first boot; lightdm left no failed unit; `mdmonitor` failed at
  every boot (noted, as on DrakX's install), `lm_sensors` didn't. The
  mirror list answered every time.

## What M9 found (2026-12-01, the A100)

From the Testing on Thinkpad session's memory note
(`memory/mageia-backshot1.md`); the run's own RESULT and logs are on
mybig512 and weren't read for this section.

- **The plain run PASSed:** `mageia-10-20261201-102000`, 184,092 files, 0
  unexpected, on the re-verify after 0a4c39b4 (below). The user accepted it
  as M9 (D-A, 2026-12-02).
- **The install was by hand,** by the user, from the Live Xfce ISO
  (draklive-install): an ESP at `/boot/EFI`, ext4 `/` and `/home`, swap, no
  LUKS. So this run didn't use `mageia-bootstrap.sh`: its plain mode is
  rehearsed in QEMU only.
- **mybig512's `bs1-adopt` was stale** (2026-11-27, without Mageia's arms):
  shorewall blocked SSH and mDNS until the user ran the new one (df6aedae)
  at the console. Sync the drive's backshot1 tools from main before a
  Mageia run.
- **The first verify failed only on msec's two files,**
  `etc/security/msec/perms.conf` and `security.conf`: msec.service rewrites
  both at every boot with the same bytes. 0a4c39b4 put them in
  `MAGEIA_REMADE`, and the re-verify passed.
- **bko-holt:** `bin/bko-holt` on mybig512 is now M3's build (sha256
  `dbed9368…`); the one before it is kept as `bko-holt.prev-20261201`.
- **The `--luks` run panicked, and is skipped.** That afternoon
  `mageia-bootstrap.sh --luks` installed cleanly on the A100 (13:43, log
  `install-20261201-134313-exit0.log` on mybig512), but the installed
  system's boot panicked right after systemd's passphrase prompt. No
  journal was written, and the panic's text wasn't captured. The initrd
  looked complete (systemd, systemd-cryptsetup, crypttab, plymouth, drm),
  and the QEMU rehearsal boots the same setup. The cause is unknown. The
  user chose to skip it. **Run again 2026-12-26: it boots, and passed**
  ("What F21 found").
- **The plain reboot of the restored disk: confirmed 2026-12-26 from the
  run's own records.** Its `verify.log` (2026-12-01 10:33 UTC) has `/` on the
  restored `nvme0n1`, "the boot finished", and the firmware having booted the
  restored ESP's entry (`BootCurrent` 0026, `mageia`).
- **Secure Boot: off, and never turned back on.** The A100's kernel logs from
  2026-12-01 to 2026-12-13 say "Secure boot disabled", and so does the live
  system on 2026-12-26.

## What F21 found (2026-12-26)

**BackShot1 on the A100 with `--luks`: PASS**, run
`mageia-10-20261226-202611`. The user approved erasing the disk for this one
run and typed the passphrase at the first boot. bko-holt 0.2.6 and rustic-bko
0.12.0+backotter.11, the stick's.

- **The install:** `mageia-bootstrap.sh --luks --detach` from the stick,
  `BKO-MAGEIA-INSTALL-OK`, kernel 6.18.64 (6.18.60 on 2026-12-01).
- **No panic.** Around the passphrase prompt the screen fills with kernel
  WARNING traces from i915: "Missing case (pin_assignment == 15)",
  `intel_tc.c:335`, for a USB-C display port (the user's photos; 4 in the
  boot's journal). The kernel goes on after them. The passphrase was accepted
  and the system came up. The A100's rescue logs of other systems, from
  2026-11-19 on, have the same line.
- **2026-12-01's "panic" was very likely this**, with the next item's wait
  after it. That isn't proven: nobody kept that screen, and the kernel was
  older.
- **The two-minute wait after the passphrase is our install's doing.**
  dracut's initqueue waits for `/dev/non-hostonly-lvm`, which never exists,
  and only its timeout ends it. `mageia-bootstrap.sh` runs dracut in a chroot
  whose `/run` has no `/run/initramfs`, and Mageia's dracut then makes a
  generic initrd. A dracut run on the installed system makes one without the
  wait: `bs1-adopt`'s did, and the initrd's time went from about 4.5 min (the typing
  included) to 7 s. The bootstrap is unchanged; creating `/run/initramfs` there
  would be the fix, and would need a new install rehearsal, since a host-only
  initrd has only the drivers seen at the install.
- **adopt:** family S (`crypt_root`). The next boot needed no typing
  (`UNLOCK=drive`), 34 s from power-on to the end of the start.
- **The backup:** 91,254 files, 2.7 GiB, all of its data read back.
- **The restore:** no differences in the strict comparison before the first
  boot. On the restored system: 99,748 files compared, 0 unexpected, the
  layout as the source's, `UNLOCK=drive`.
- **The plain reboot after it:** up by itself, `UNLOCK=drive`, `BootCurrent`
  001A (`mageia`).
- `mdmonitor.service` fails at each boot, as on the guests: there is no RAID.

## What F17 found (2026-12-03, the live dump)

mageia10's generation `1f1cec0145d91fe6`, on chopin (pick-host's choice), under
its own vm-run-options and `--snapshot`; qcow2 and uefi-vars.fd kept their
sha256. The dump is holt-bin's 04bedc01 (`3b5c4485...`): main's later holt
commits change nothing Mageia but tests. Corpus and fixture:
holt/tests/corpus/README.md, testvm/test2/tests/fixtures/guest/README.md.

- **The golden plan is right**: dracut for each kernel (`--force --kver K`),
  `grub2-install --target=x86_64-efi --efi-directory=/boot/EFI
  --bootloader-id=mageia --no-nvram`, `grub2-mkconfig`, the efibootmgr entry;
  no `initramfs-` name. src.json has two kernels, each with `initrd_bytes`,
  and no "desktop" kernel. No Problems, no warnings.
- **F16's cell can't run as planned**: `--reformat /=xfs` is refused (exit 4,
  "GRUB reads /boot from it; under GRUB, --reformat makes ext4 only"), since
  /boot is on / and reformat.md allows only ext4 where GRUB reads it.
  F16's own run, mga5r on czerny, was refused the same way.
  `plan+reformat-xfs.txt` is kept as that refusal, as omarchy's are. By
  that rule only `reformat-ext4` is left, and that is refused too: / is ext4
  already ("Left for the Mac", 3).
- **`L-grub` fails the real guest, a judge bug**: "GRUB's default entry isn't
  the first". grub.cfg's `08_fallback_counting` has `set default=1` under "if
  boot_counter is set and boot_success=0", and `l_grub` takes it for the
  default. The default is `${saved_entry}`, the first entry, which boots the
  newest kernel. `GRUB_FALLBACK_SECTIONS` (guest_judge.py) has openSUSE's
  `05_health_check` and lacks `08_fallback_counting`. Not fixed here; the
  judge test of it is an expected failure, to be removed with the fix.
  **Fixed 2026-12-03**: the section is skipped unless grubenv sets it off, and the expected failure is removed.
- `is-system-running` is degraded: `lm_sensors` and `mdmonitor` only (D-B).
- Read on the guest: `/boot/vmlinuz` and `/boot/initrd.img` link to 6.18.60's
  files, the newest; `/etc/yum.repos.d` has nine `mageia-*.repo`, core's
  sections are `[mageia-x86_64]` and `[updates-x86_64]` in
  `mageia-x86_64.repo`, both on, by mirrorlist (`section=core`,
  `repo=release|updates`); `dnf` and `dnf5` are both installed. S-mga passes.

## What F13 found (2026-12-03, the update)

The image was updated on Chopin by a plain `vm-update`, not `--ship`: `--ship`
refuses a guest that has no image-state. The result is generation
`g1f1cec0145d91fe6`; its push to Bigfoot is owed (outside Bigfoot's window).
F13's three *Check*s:

- **The boot links: confirmed.** After the kernel update `/boot/vmlinuz` and
  `/boot/initrd.img` link to the newest kernel's files (6.18.60, "What F17
  found"), as K-mga wants. Two kernels are kept, 6.18.35 and 6.18.60.
- **`/etc/yum.repos.d`: read** ("What F17 found"): nine `mageia-*.repo`,
  sections `[mageia-x86_64]` and `[updates-x86_64]` by mirrorlist. S-mga's
  rule by URL fits both, and passes.
- **The judge entry: in.** `guest/spec.json`'s `mageia10` has
  `entry:testvm/test2/guest/known-lines.json#urpmi` (F19).

## What M4 found (2026-12-03, SticTest1)

On generation `g1f1cec0145d91fe6`, rel16, both archivers:

| Run | Host | Result | Time |
|---|---|---|---|
| `t2s-20261203T1006-33d8` | cage | PASS | 5.4 gm |
| `t2s-20261203T1045-fe65` | cinqcent | PASS | 4.6 gm |

- The check is solus49's shape (ext4 and an ESP), not rocky10's as Tests
  has it: only the rpm/sqlite parts are rocky10's (F5).
- The estimate is cage's 5.4 gm (`estimates.tsv`, SticTest1's README), in place
  of solus49's 410 s. `--reserve 4 4` (check.sh) stays: upeak and rdpeak
  weren't read for this section.

## What M5 found (2026-12-03, HoltTest1)

On generation `g1f1cec0145d91fe6`, with bko-holt 04bedc01:

| Run | Host | Work on | Result | Peak | Anon | Time |
|---|---|---|---|---|---|---|
| `mga5a` | cinqcent | SSD | PASS | 4.7 GiB | 2.7 GiB | 388 s |
| `mga5b` | cage | RAM disk | PASS | 4.4 GiB | 2.6 GiB | 204 s |
| `mga5r` | czerny | | refused, by design | | | |

- **RAM row:** D 6, M 4 (`ram-size.sh`'s peak rule, ceil(1.10 x 4.7 + 0.25);
  M its floor). The est. D 16 was solus49's and far too much: the image is
  2.7 GiB where solus49's peak is 14.1. D 6 is in the small hosts' reach.
- **No reformat variant.** F16's `reformat-xfs` is refused by bko-holt by
  design: GRUB reads /boot from /, and under GRUB `--reformat` makes ext4 only
  (docs/design/reformat.md). So none is registered: no `classes.json` variant,
  no estimate, and `N_HOLT`'s 7 +reformat-TYPE cells stay 7. The corpus keeps
  `plan+reformat-xfs.txt` as the refusal. `reformat-ext4` is refused as well,
  since / is ext4 already ("Left for the Mac", 3).
- The *Check* that ht1's `GV_ENTRY` sees the source's entry and that load
  keeps the ESP's partition GUID is answered by the PASSes: the restored disk
  boots on a copy of the guest's own `uefi-vars.fd`, with no fallback loader,
  and `mageia_initrd_check` fails a boot not through
  `\EFI\mageia\grubx64.efi`.

## What F19 registered (2026-12-03, M6)

`mageia10` alone (D-F: `mageia10-luks` gets its own pass, F18b):

- `classes.json`: holt family Obscure and `uefi`; `make-mageia.sh` is out of
  `unmapped_ignore` (the guest spec names it; `make-mageia-luks.sh` stays in);
- `holt/spec.json` with `nvboot-efivars.sh`; `guest/spec.json` (pm urpmi,
  `S-mga L-grub K-mga B-lin M-lin`, uefi, the `#urpmi` judge entry);
- `guest/limits.json` (D-B): `state degraded`, and the two failed units behind
  it, `lm_sensors` and `mdmonitor`, without which the failed-units need would
  be LIMIT-NEW;
- `estimates.tsv`'s holt and guest rows and the measured stic row,
  `ram-sizes.tsv`, `holttest1all.batch`;
- the counts: 93 sources, 109 holt cells, 101 guests (98 and 106 spec entries
  with the arm64 ones), and `world.py`;
- the p2 goldens: `mageia10`'s cells, the totals, the "not in any spec" note
  gone, and the row numbers after it in the made-up ledger;
- BackShot2 skips it as it does PCLinuxOS (`sources.py` `EXCLUDE`), as "Out
  of scope" has it.

Open then: F20 (since closed: "What M6 found"), F14's second host (since run:
"What M4 found"), the Bigfoot push (not checked again).

## What M6 found (2026-12-26, F20 closed from the records)

Read from Bigfoot's Test2 ledger, the run dirs in
`~/backotter-work/test2/runs` and the hosts' own records. No farm run was made
for this section.

**The two passes.** Both rows are valid and from committed code:

| Cell | Run | Host | Commit | Image generation | Result |
|---|---|---|---|---|---|
| `guest:mageia10` | `t2v-20261209T2129-b77b`, 2026-12-09 23:18 UTC | clementi | b252a0032 | `g1894508959044650` | PASS: 15 PASS, 2 LIMIT, 0 FAIL |
| `holt:mageia10` | `t2h-20261217T0526-4dde`, 2026-12-17 06:25 UTC | clementi | 234413114 | `gcfa46edf7632ca60` | PASS: 25 PASS, 0 FAIL |

- The two LIMITs are D-B's: the degraded boot state, and the failed units
  `lm_sensors` and `mdmonitor`.
- `holt:mageia10` has 22 rows from 2026-12-03 to 2026-12-17, all PASS. The
  last one includes the boot through the source's own NVRAM entry.
- SticTest2 passed again on 2026-12-25 (`t2s-20261225T1426-8e8e`, copland).

**The two log-line failures of 2026-12-09.** In both runs the `--try` passed,
and `logs` was the only need that failed:

| Run | Host | New lines | Accepted (UTC) |
|---|---|---|---|
| `t2v-20261209T1146-ef21` | cinqcent | 1: `dhcpcd-run-hooks: Terminated` | 14:59 |
| `t2v-20261209T1643-555d` | czerny | 2: `iTCO_wdt`, its I/O address in use and its probe failed | 21:11 |

- They were resolved by acceptance, not by a code fix. `t2 guest-lines RUN
  --accept` put the three lines in Bigfoot's `guest-baselines/mageia10.json`;
  `known-lines.json` has no pattern for them.
- Each acceptance also wrote a PASS row (host `mac`, the ledger's name for the
  controller; no checks counted). Those rows are bookkeeping, not runs. The
  proof is the next real run, b77b above, which had no new lines.

**The guest cell has failed since, on log lines only.** Its newest row is a
FAIL, so the 2026-12-09 PASS is not its current state:

| Run | Host | Generation | New lines | A pattern in `known-lines.json` now |
|---|---|---|---|---|
| `t2v-20261214T0530-a4ad` | clementi | `g1894508959044650` | `Connection to ... closed by remote host.` | yes |
| `t2v-20261214T0810-a2f8` (the update to `gcfa46edf7632ca60`) | cage | `gcfa46edf7632ca60` | 6, of vm-update's own output (trim, vm-mount, fingerprint, merge gate) | yes |
| `t2v-20261214T1009-151f` | chopin | `gcfa46edf7632ca60` | `Packages are up to date` | no |
| `t2v-20261225T0654-dcbb` | copland | `gcfa46edf7632ca60` | `...retrieving failed: aria2 failed: exited with N` | no |

- In all four `logs` is the only need that failed. The patterns came with
  f6c6b011f (2026-12-24).
- **Closed 2026-12-26: PASS** at `gcfa46edf7632ca60`,
  `t2v-20261226T1800-c9fc` on chopin, 15 PASS and 2 LIMIT. The run before it
  (`t2v-20261226T1726-7f3d`) had the aria2 line as its only new one; all 34
  packages it fetched were installed, so the line was accepted. `Packages are
  up to date` didn't come and isn't accepted: a later run with nothing to
  update can FAIL on it.
- Before that, Bigfoot had no PASS and no acceptance for `gcfa46edf7632ca60`,
  and it has no run dirs of these four. If the Mac accepted the lines, its ledger has the rows,
  and Bigfoot can't see them.

**GuestTest1's grade** (no grades file exists; it is here):

- `mageia10`: **usable**, at `g1894508959044650`. GuestTest2's report of b77b
  gives it, by its rule: every need met and both backup cells PASS, but not
  "solid", because of D-B's two LIMITs.
- At `gcfa46edf7632ca60`: **usable** too (`t2v-20261226T1800-c9fc`).
- `mageia10-luks`: no grade. No Test2 check has run on it.

## What F18b registered (2026-12-26, M7)

`mageia10-luks` has its test cells and is in Test2. It was held until its
first HoltTest2 PASS, the same day (below).

- **SticTest1** (`testvm/stictest1/mageia10-luks`):
  - `inner.sh` is a changed copy of mageia10's, so that mageia10's own PASS
    stays valid. The scratch disk and each target have LUKS2 made with the
    guest's header parameters, holding the ext4 /, and an ext4 /boot of its
    own with the ESP inside it.
  - `judge.py` runs mageia10's, unchanged, then judges LUKS2, /boot, and
    `/etc/crypttab` with the dracut drop-in.
  - One LIMIT is new: LUKS2's whole-disk needs, which are HoltTest1's.
  - The ESP of this install has no `EFI/BOOT` directory, as far as its
    build's records show. The check makes an empty one in the fixture then,
    and `env.txt` says so.
- **HoltTest:** family Obscure, UEFI, `console-boot.py` for the typed
  passphrase. `ht1.sh` and `judge.py` needed no change: `ht1.sh` matches
  `mageia*`, and `judge.py` goes by files.
- **GuestTest2:** mageia10's rules, and D-B's two accepted failed units.
  `check-manifests.py` made the spec name the BackShot1 scripts that
  `mageia-bootstrap-qemu.sh` refers to, though a guest build stops before
  them. So a change to one makes `guest:mageia10-luks` due.
- **Estimates, not measured:** SticTest 400 s (RAM disk 6 GiB, memory 5),
  GuestTest 1440 s.

**The first HoltTest2 PASS:** `t2h-20261226T1836-23a7` on chopin, 25 PASS, no
FAIL, working on the SSD (`HT_RAM=0`).

- Measured: 356 s, 5.73 GB written, disk peak 5.1 GiB, memory peak 2.6 GiB. So
  D is 6 (the estimate was 8) and M stays 4. It has no RAM-disk run yet.
- The corpus has its dump and golden plan (`holt/tests/corpus/README.md`), and
  its line in `holds.json` is gone.
- **Still owed: `ht_always` in `ht1.sh`.** The run printed "the restored disk
  booted through the source's NVRAM entry", so `mageia10` in that row must
  become `mageia10(-luks)?`. `ht1.sh` wasn't edited, because that makes every
  HoltTest cell due. Until it is, `test_ht1_quiet.py`'s
  `test_each_guest_is_in_the_rows_its_dump_asks_for` fails for this one guest
  and row: a guest with a dump has no exception there that is true of it.
  Make the edit with the next change to `ht1.sh` (the user, 2026-12-26); this
  branch, `feat/mageia10-luks`, stays unmerged until then.

## Left for the Mac (2026-12-26)

1. **`mageia10`'s guest cell:** done, PASS on 2026-12-26 ("What M6 found").
2. **M7, `mageia10-luks`.** Look at the image that exists before building one:
   - It was built on Chopin on 2026-12-03 (`/bkoscratch/vms/mageia10-luks`,
     build exit 0). It booted over SSH, with only `lm_sensors` and
     `mdmonitor` failed.
   - `vm-update --try` passed on czerny the same day, by hand
     (`/bkoscratch/mga-try`).
   - It is published in vm-store as `i254d26360c85e319`, and linked on all six
     hosts.
   - Still open: M7-6 (`bs1-qemu.py --nic-slot2 --luks-typed --luks-off`; no
     record was found), and a PASS of its SticTest2 and GuestTest2 cells
     ("What F18b registered"). Under the farm claim, from a synced head:

     ```
     testvm/test2/t2 SticTest2 mageia10-luks
     testvm/test2/t2 GuestTest2 mageia10-luks
     ```
3. **The missing reformat test.** `mageia10` can't have a `--reformat` cell:
   `bko-holt` refuses every type for its /, checked on its corpus dump on
   2026-12-26.
   - `/=ext4`: "/ is ext4 already". `--reformat` changes a file system's type
     and keeps its UUID, so ext4 to ext4 is no reformat
     (docs/design/reformat.md).
   - `/=xfs` and `/=btrfs`: "GRUB reads /boot from it; under GRUB, --reformat
     makes ext4 only".

   `mageia10-luks` has a /boot of its own, so `/=xfs` and `/=btrfs` are allowed
   there, checked on its corpus dump on 2026-12-26: both plans exit 0 with no
   Problem (`/=ext4` is refused, as "/ is ext4 already"). Whether to add
   `mageia10-luks+reformat-xfs` is open; it would be the only Mageia reformat
   test.
4. **The A100 `--luks` "panic"** (F21): done, it boots and the run passed
   ("What F21 found").
5. **The A100's plain reboot:** done, confirmed ("What M9 found").
6. **The A100's Secure Boot:** settled, it is off ("What M9 found").

## Finishing plan (2026-12-01)

**Approved 2026-12-02 by the user, every recommendation (D-A to D-H).** The Dec 21
resume is cancelled (F0 done). **Paused by the user 2026-12-02, before wave 2.**
Wave 1 (F1-F3) is done. Wave 2's agents were already running when the pause
came and were stopped: F5-F7, F10 and F11 are written and reviewed with no
findings. F8-F9 were reviewed 2026-12-03; every finding is fixed except
the `/boot/vmlinuz` link question, which F13 answers, and re-reviewed clean. All are committed; F5 with its SticTest2 registration on
2026-12-03 (the user), ahead of F14's PASS. Wave 3 on 2026-12-03: F13, F15, F17 and F19 (`mageia10`) are done, F14 PASSed on cage and cinqcent, F16 is refused by design ("What F13 found" to "What F19 registered"). F20 was closed for `mageia10` on 2026-12-26 ("What M6 found").

This plan was written on 2026-12-01 from the git log, this spec, the memory notes and a read of the tree at main 8172f8fe, which is level with origin/main. Nothing ran for it, and it covers every open piece.

**Rules for every step:**
- Each commit goes on main by path, once its tests pass and the user says to commit. Nothing is pushed.
- Every bug found gets its own fixer agent. Agents run at High effort (user, 2026-12-24; Mageia's were at Medium before).
- Source-code changes go through a High-effort subagent. Each wave-2 agent gets its own set of files, and the orchestrator makes the commits one at a time. Agents never commit.
- Every farm job is placed by `testvm/pick-host`. It runs in `/mnt/bko-ram` under a `cmp-run.sh --reserve D M` reservation.
- Only Chopin publishes to vm-store.
- `sync-hosts.sh` runs only from main.

The plan's own decisions are lettered (D-A to D-H). "Spec Decision N" means a decision in this spec.

**Other sessions' uncommitted work.** These files the plan edits already hold another session's uncommitted hunks:
- `testvm/update/in-guest.sh`: Guix's zfs `package_builds` filter, :102-115;
- `testvm/rebuild-one.sh`: guix15-lvm/zfs in `shares()` :51 and in the recipe :212-218;
- `docs/design/layload.md`: the illumos/ZFS section;
- `testvm/test2/guest/known-lines.json`: apk/dinit;
- `testvm/holttest1d/ram-sizes.tsv`: leap16.

A commit "by path" would sweep those hunks into a Mageia commit. For each of these files, either wait until the owning session commits, or commit only the Mageia hunks: write a Mageia-only patch and `git apply --cached` it (`git add -p` isn't available here). Re-read each file right before editing it. Working-copy line numbers can differ from HEAD: `Linux.urpmi` is :1324-1345 in the working copy and :1321-1342 in HEAD.

### Status

| # | Piece | State |
|---|---|---|
| M1 | ISOs fetched and read offline | done (1367140f) |
| M2 | `mageia10` guest, `Linux.urpmi`, `--try` ok, published `i602bf118391ffdc9` | done (d68f7690, 2b0a2f76, a88ade17). Two gaps: the image is still the fresh install, because the `--try` overlay was thrown away; and it boots degraded (`lm_sensors`, `mdmonitor`, :394-395) |
| M3 | bko-holt Mageia | done (d1a51241, bda2080d). b3966796 brought fingerprint.py's PACKAGES level with it; stored digests need `vm-update --reproject` |
| M4 | SticTest1 `mageia10` | PASS on cage and cinqcent 2026-12-03 (`t2s-20261203T1006-33d8`, `t2s-20261203T1045-fe65`) ("What M4 found") |
| M5 | HoltTest1 1Obscure `mageia10` | PASS on two hosts 2026-12-03 (`mga5a`, `mga5b`); no reformat cell ("What M5 found") |
| M6 | Test2 (golden plan, S-mga/K-mga, registrations) | built 2026-12-03 for `mageia10` (F8, F9, F17, F19: "What F17 found", "What F19 registered"). F20 closed 2026-12-26: `guest:mageia10` PASS 2026-12-09 (`t2v-20261209T2129-b77b`), `holt:mageia10` PASS 2026-12-17 (`t2h-20261217T0526-4dde`). The guest cell has failed since, on new log lines only, last on 2026-12-25 ("What M6 found") |
| M7 | `mageia10-luks` | open. The image was built on Chopin and passed `vm-update --try` on czerny, both 2026-12-03 (F11, M7-4, M7-5); published as `i254d26360c85e319`. F18b's test cells are written and registered; `holt:mageia10-luks` PASS 2026-12-26 (`t2h-20261226T1836-23a7`), its dump and golden plan in the corpus ("What F18b registered"); no SticTest2 or GuestTest2 PASS yet; M7-6 is not done ("Left for the Mac") |
| M8 | BackShot1 plumbing and QEMU rehearsals | done (df6aedae, 11465052, b70769a8, 684f03e9). The leftover is `bs1-qemu.py --luks-typed --luks-off` on `mageia10-luks` (:1280-1283), which waits on M7 |
| M9 | BackShot1 on the A100 | owned by the Testing on Thinkpad session (memory `mageia-backshot1.md`). The plain run PASSed: `mageia-10-20261201-102000`, 184,092 files, 0 unexpected, a hand install via draklive-install, ext4, no LUKS, after 0a4c39b4. The `--luks` bootstrap install (log `install-20261201-134313-exit0.log` on mybig512) panicked after systemd's passphrase prompt, and the user chose to skip Mageia. Accepted as M9 (D-A); "What M9 found" records it. The plain reboot and Secure Boot are unconfirmed |
| M10 | Docs | done, checked 2026-12-26: holt/README.md's list and `osrel.rs`'s comment are in, and Test2's README lists no single guests, so it needs no row. The HoltTest1 1Obscure row, the HoltTest1All list and SticTest1's README came with F19 (`layload.md`, the `bs1-all.md` row, the M9 outcome and the memory note came with F1-F3) |

Every Mageia commit is in origin/main already, and no Mageia file is uncommitted.

### First, before wave 1

**F0. The Dec 21 resume.**
- Once the user says proceed (D-G), delete cron 1e2eebf9. It is session-only, lives in this session and is narrowed to M4-M7 and M10. Left in place, it would fire mid-work on 2026-12-21 and run M4-M7 a second time beside this plan.

### What waits on M9 and the Testing on Thinkpad session

- The A100 `--luks` (F21) is that session's work. It is attended and goes first in that session's queue. This plan doesn't start it.
- F1 merges `memory/mageia-backshot1.md` rather than asking again, because the note already records the skip. Before F1 and F3, check whether that session has written its own spec or README text:
  - `git log --oneline -i --grep=mageia -- docs/design/mageia.md docs/design/bs1-all.md testvm/realworld`;
  - the note's `modified:` line.

  If it has, merge instead of rewriting.
- **Unconfirmed: the plain reboot of the restored disk.** The spec's M9 row (:1307) requires "bs1-manifest entries from the restored reboot". The note records only "re-verify PASS" after 0a4c39b4. Ask the user, or that session, whether the restored A100 was rebooted and re-verified. If it wasn't, add it as an attended A100 item, first in that session's queue.
- **Unconfirmed: Secure Boot.** The note says "Secure Boot was off for the run; the user turns it back on". Nothing records that it stays off, so the spec's :1113-1115 stays unchanged unless the user says otherwise (D-A).
- Row 38 of `bs1-all.md` (F3) needs the run's repo size and minutes. They are in RESULT on mybig512, which this side can't read. The file count comes from the note.
- Nothing else depends on M9. M4-M7 use QEMU guests only.

### Steps

Steps in the same wave can run at the same time. Waves 1 and 2 are Mac-side code, docs and local tests. Wave 3 starts once its inputs land.

**Wave 1: docs, now (Mac only, in parallel)**

**F1. Record the real state.**
- What:
  - Replace the "ON HOLD ... Nothing is built" lines (:5-8) and "Nothing ran on the A100" (:563) with the status above.
  - Add a "What M9 found" section, citing `memory/mageia-backshot1.md`:
    - the hand install;
    - the stale `bs1-adopt` on mybig512, run anew at the console;
    - 0a4c39b4's msec rule;
    - the `--luks` panic and the user's skip.
  - Strike the `/etc/issue(.net)` *Check*s (:397-399, :1210). b70769a8 and 0a4c39b4 settled them: mandriva-everytime rewrites both at every boot with the same bytes, and they are in `MAGEIA_REMADE`.
  - Leave Secure Boot (:1113-1115, the M9 row :1307) as written, unless D-A changes it.
  - In `testvm/realworld/backshot1/README.md`, fix :979 ("not yet run on the A100"). Add msec's `perms.conf` and `security.conf` to the bs1-manifest paragraph (:990-992).
  - Refresh the memory notes `mageia-support.md` and `MEMORY.md`'s Mageia line. They are not in the repo, so there is no commit for them.
- Files: `docs/design/mageia.md`, `testvm/realworld/backshot1/README.md`.
- Depends on: the check above. Est. 0.05 d.
- Done when: one commit; the spec no longer says nothing is built.
- User: D-A.

**F2. `layload.md` boot stage.**
- What: add the M3 arms:
  - Mageia in the dracut list (:279), with `initrd-K.img`;
  - a "GRUB 2 without shim" paragraph: `grub2-install --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram`, BOOTX64.EFI refreshed only when it is GRUB's, `grub2-mkconfig`, the efibootmgr entry;
  - spec Decision 11's BIOS `install.sh` rewrite to a by-id link.
- Files: `docs/design/layload.md`. It holds another session's uncommitted hunks, so commit the Mageia hunk alone.
- Depends on: nothing. Est. 0.05 d.
- Done when: one commit.
- User: no.

**F3. `bs1-all.md` row 38.**
- What:
  - Add Mageia 10: draklive-install, ESP at `/boot/EFI`, ext4 / and /home, swap, no LUKS, GRUB 2 without shim, shorewall, msec, 184,092 files.
  - Add its last-restore line, and update the totals and the "rows 8-37" text.
  - Size and minutes stay est. until RESULT is read.
  - The other post-11-24 A100 passes (Omarchy, TrueNAS, Guix, PikaOS LUKS, Gentoo, Vanilla) are also missing. They are that session's to add, and this row must not clash with them.
- Files: `docs/design/bs1-all.md`.
- Depends on: the M9 check above. Est. 0.05 d.
- Done when: one commit with no conflict against that session.
- User: the figures, or an OK to leave them est.

**Wave 2: code (Mac, in parallel; each piece is its own subagent with its own set of files)**

**F4. Degraded boot.** `lm_sensors.service` and `mdmonitor.service` fail at every boot.
- What, only if D-B picks masking:
  - mask both in `testvm/mageia/post-install.sh` for new builds;
  - mask both in `in-guest.sh`'s `Linux.urpmi` arm for the published image, as mcelog and xfs_healer are masked for other guests;
  - add a `test_vm_update.py` case.

  If D-B picks accepting, there is no code here, and F19 adds `"state degraded"` to `guest/limits.json`, as bazzite (:20) and vanilla3 (:84) have.
- `in-guest.sh` holds Guix's uncommitted hunks, so commit the Mageia hunk alone.
- Depends on: D-B. Est. 0.1 d.
- Done when: the local tests pass; commit.
- User: D-B.

**F5. SticTest1 check for `mageia10` (M4).**
- What: `testvm/stictest1/mageia10/` with `check.sh`, `inner.sh`, `judge.py`, `fatattr.py`, and `nracl.py` if needed.
- Where each part comes from:
  - The file layout and the ext4-plus-ESP shape come from **solus49**, which is itself "kali's check ... with aerynos's ESP". It is not rocky10, as :981 says: rocky10 is XFS plus SELinux.
  - The throwaway boot comes from `stictest1/void-zbm/check.sh`: `vm-run --snapshot` with the guest's NVRAM through vm-run-options' `--guest-vars`. `mageia10` has no Secure Boot and no EFI/BOOT fallback, so solus49's `--mok` boot doesn't fit.
  - The rpm/sqlite fixture parts come from rocky10's `inner.sh`/`fixture.sh`, not from solus49's eopkg.
- The scratch disk is made from the guest's `sfdisk -d`, with the ESP at `tree/boot/EFI`.
- The real examples are those at :985-989:
  - `/boot`'s kernels, `initrd-K.img` and the four links;
  - `/boot/grub2` and `EFI/mageia`;
  - the rpm sqlite database and `/var/lib/urpmi`;
  - `/etc/security/msec`, `/etc/shorewall`;
  - `51-mageia-resume.conf` and `install.sh`.
- msec's hourly cron must not touch the tree in the backup window. Either stop msec's cron in the throwaway guest, or add a judge rule.
- `--reserve`: take solus49's measured reservation until a `mageia10` run is measured. `check.sh` carries `${BKO_TESTVM:-`.
- Registration lands in the same commit, as leap16's f45e64bc did:
  - `test2/stic/manifests.json` and `limits.json`;
  - `check-manifests.py`'s docstring count;
  - `estimates.tsv` `stic:mageia10`, as solus49's 410 s (est.);
  - `test_stic.py` :79 and :247: +1 on whatever main says at commit time. Today they say 82 and 84, but the Guix session's guix15-lvm/zfs will move them;
  - the p2 goldens, only if `test_stic`/p2 shows them moving;
  - stictest1/README.md :74-75 and :195ff.
- Depends on: nothing. Est. 0.2 d.
- Done when: `check-manifests.py` and `test_stic.py` pass locally. The commit waits for F14's PASS.
- User: no.

**F6. HoltTest1 judge (M5).**
- What: a Mageia arm in `testvm/holttest1d/judge.py`:
  - `MAGEIA_SOURCE` and `MAGEIA_REQUIRED` (`boot/EFI/EFI/mageia/grubx64.efi`);
  - `MAGEIA_KEPT` on the `OPENSUSE_KEPT` model (:408);
  - a Mageia-only stage rule in `own_stage` (:1097), not in the global `BOOT_STAGE` (:279-280), so that Chimera's and Solus's ESPs at /boot are untouched. It excuses `boot/EFI/EFI`, `EFI/mageia` and `grubx64.efi`. It excuses `EFI/BOOT/BOOTX64.EFI` only when its bytes equal the restored `grubx64.efi`;
  - `grubenv` held byte for byte, overriding :280.

  The arm is wired into detection and `is_kept` (:1140). `judge-test.py` gets a `FsMageia` class, modelled on `FsOpensuseShim` (:1824), with every case listed above.
- Depends on: nothing. Est. 0.25 d.
- Done when: `python3 -I testvm/holttest1d/judge-test.py` passes; commit.
- User: no.

**F7. HoltTest1 initrd check and RAM row (M5).**
- What: `mageia_initrd_check` in `ht1.sh`, modelled on `solus_loader_check` (:861-876) and keyed on `G=mageia*`. On the restored boot it checks:
  - that `/boot/initrd-$(uname -r).img` is newer than the load, or holds other bytes than the source's;
  - that `lsinitrd` lists its modules;
  - that no `initramfs-*.img` exists;
  - that the NVRAM line names `\EFI\mageia\grubx64.efi`.

  It logs to `logs/restored-mageia-initrd.txt`.
- Add a README paragraph beside Solus's (:757).
- Add a `ram-sizes.tsv` row in the file's seven tab-separated columns: `mageia10 - HOST BYTES 16 4 est. ...`. Keep the spec's D 16, MEM 4 (:946) until a run is measured. The peak is source disk plus restored disk plus repo, not the qcow2 size. solus49, the same shape, peaked at 14.1 GiB, and its first D 10 was stopped at 11.3 GiB (:115). pikaos4's D 8 was stopped at 9.8 GiB (:101). F13's update also grows the image: M2's `--try` overlay was 1766 MiB and brought a second kernel.
- `ram-sizes.tsv` holds another session's leap16 hunk, so commit the Mageia row alone.
- Depends on: nothing. Est. 0.15 d.
- Done when: `bash -n` passes; commit with F6.
- User: no.

**F8. S-mga and K-mga (M6).**
- What: `check-image.sh` gets:
  - an S-mga arm (`/etc/urpmi/urpmi.cfg`, `mageia*.repo`);
  - a K-mga arm: each real `/boot/vmlinuz-*`, `no-initrd` when `initrd-K.img` is missing, plus `link vmlinuz T` and `link initrd.img T` lines, which the spec's collector omitted.
- `check-after.sh`:179 adds K-mga.
- `guest_judge.py` gets:
  - `s_mga` in `SOURCE_RULES`: online Core Release and Core Updates, not `cdrom://`;
  - `KERNELS_MAX` K-mga 2;
  - the no-initrd and link checks in `judge_kernels`;
  - K-mga in `newest_kernel_lines` (the K-tuple at :1524-1525).
- `test_guest_judge.py` gets synthetic tests.
- Depends on: nothing. Est. 0.15 d.
- Done when: the Test2 unit tests pass; commit.
- User: no.

**F9. `known-lines.json` `urpmi` key (M6).**
- What: the lines to cover:
  - urpmi's self-restart (8.136 to 8.137);
  - the download and install lines;
  - grub2-common's `%posttrans install.sh`;
  - `remove-old-kernels`.

  They come from M2's `--try` log (ledger row `chopin-20261201T073341Z-1233ef2b`, read only). Tests go beside :805.
- The file holds another session's apk/dinit hunks, so commit the `urpmi` key alone.
- Depends on: nothing. Est. 0.05 d.
- Done when: the tests pass; commit with F8.
- User: no.

**F10. Spec *Check*s that need no guest.** Done 2026-12-03: both answered, no bug.
- What:
  - (a) Read the load code for any path that gives swap a new UUID without rewriting `51-mageia-resume.conf` and `resume=` together (:824). Read the current mkswap sites (`holt/src/load/commands.rs` :4028, :4367), not the spec's stale :3886-3890. If such a path exists, it gets its own fixer.
  - (b) Settle :689 offline. Copy `boot.img` from the DVD's grub2 RPM on Chopin to the Mac (read-only) and use it in a holt MBR-classification test.

  Record both answers in the spec.
- Files: `holt/src/load/*`, `holt/src/scenarios/mageia.rs` or the `boot.rs` tests.
- Host: (b) reads Chopin's `/bkoscratch/rebuild-inputs/mageia10`. `cargo test` runs on a pick-host host.
- Depends on: nothing. Est. 0.15 d.
- Done when: both *Check*s are struck; commit.
- User: no.

**F11. The `mageia10-luks` builder (M7-1 to M7-3).** It builds the family D-C picks.
- **Route 1, recommended: wrap `mageia-bootstrap-qemu.sh --luks`.** It already turns a blank disk into a booting LUKS install with its NVRAM entry, from the rescue TEST_IMG, and passed on Cinqcent (Rehearsed :573). This route needs:
  - the rescue image on the build host;
  - the guest's settings: a 32 GiB virtio target disk with a serial; the NIC in slot 2 (`enp0s2`, or shorewall refuses SSH); `BKO_MAGEIA_KERNEL_ARGUMENTS='console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0'`; `console-passphrase` = `disk-passphrase`; the kept `uefi-vars.fd` and `vm-run-options` as for `mageia10`; root-password and the tester user, to match `mageia10`.
  - For family A (D-C), a switch that skips `99-bko-mageia-systemd.conf`, so the initrd is stock Mageia's dracut with `crypt`.
- **Route 2: a `make-bootstrap.sh` arm `mageia-luks`, on PCLinuxOS's precedent.** That is Arch live in QEMU, with the Live Xfce ISO on a second CD (`second_cd`, make-bootstrap.sh:284). This route needs:
  - a `--guest` switch in `mageia-bootstrap.sh` covering every stick assumption, not just one line: `/cdrom/.disk/backotter.json` (:297), `/sys/firmware/efi` (:298), the tool list (:303-305), overlay and squashfs (:306-307), the `holder` stick check (:160), flock (:207), a wired interface (:317) and a resolvable mirror (:319);
  - a test for each in `test_bs1_mageia.py`, plus a test pinning that the stick path still refuses everything else;
  - re-keying, because `make-bootstrap.sh` is a harness input of 15 `guest/spec.json` cells (a77b113f). If the arm copies `realworld/mageia-bootstrap.sh`, add that path to those 15 harness lists, as a77b113f did for pclinuxos.
- (M7-3) In `rebuild-one.sh`: the recipe, `shares()` `mageia10-luks) echo mageia10`, and the ISO list. That file holds Guix's uncommitted hunks, so commit the Mageia hunks alone.
- Depends on: D-C. Est. 0.35 d (route 1) to 0.45 d (route 2).
- Done when: the local tests pass; commit.
- User: D-C.

**Wave 3: farm runs.**

**F12. Setup checks (read-only first).**
- What:
  - `testvm/pick-host --guest mageia10`: is the qcow2 on every default host (chopin, cinqcent, cage, czerny, choubox, `hosts.json`)? Copland is disabled. Note choubox's `cache_skip` (`hosts.json`:117) for `mageia10-luks`.
  - Has `vm-update --reproject` run since b3966796? If not, run it before F13 and the Test2 work, or the stored digests will look stale.
  - `ht1-farm.sh --dry-run RUN ...` / `ht1-queue.sh --holt`: does the promoted holt-bin carry M3's `SUPPORTED` row?
    - If not, look first for the M3 static build dbed9368: it is the one on mybig512, and the rehearsals used it. If a copy is still on a farm host, use it as `HT_HOLT`.
    - Otherwise build one from main with `testvm/holt-warm` on a pick-host host and pass `HT_HOLT`/`HT_HOLT_BIN` (D-E).
  - `vm-store` status on Chopin: is `i602bf118391ffdc9` pushed to Bigfoot?
  - `sync-hosts.sh` from main.
- On committing first: F5 commits only after F14, so `sync-hosts.sh` carries it to the hosts as a dirty tree (tagged `.dirty`, sync-hosts.sh:17-24). That sync also pushes the other sessions' uncommitted files to the shared host dirs, so agree on that with those sessions, or wait until they commit.
- Depends on: waves 1-2 committed, F5 excepted. Est. 0.5 h.
- Done when: the hosts and the holt binary are named.
- User: D-E, only if promotion is wanted.

**F13. Updates into the image.**
- What:
  - `vm-update --ship mageia10` on a cache host from pick-host, under `cmp-run.sh`.
  - The overlay goes to Chopin, which commits it and runs `vm-store publish mageia10`, then relinks it on every default host and pushes to Bigfoot.
  - Watch whether a third kernel arrives: `remove-old-kernels -n 2` must keep the running kernel and the `-latest` metapackages (:964-965).
  - *Check*: that after a kernel update `/boot/vmlinuz` and `/boot/initrd.img` link to the newest kernel's files, as K-mga wants. M2 saw the links only on the fresh install. **Confirmed ("What F13 found").**
  - *Check*: the file names in `/etc/yum.repos.d` (S-mga reads `mageia*.repo`; `mageia-x86_64.repo` is from mageia-facts) and their section names and URLs. No guest's has been read, so S-mga knows core release and core updates by URL (`media/core/release`, or `section=core` with `repo=release`), not by section name. **Read ("What F13 found").**
  - *Check*: that `mageia10`'s entry in `guest/spec.json` (F19) has `"judge": ["entry:testvm/test2/guest/known-lines.json#urpmi"]`, so that a new urpmi pattern re-judges it. **In (F19).**
- Depends on: F4 (or D-B = accept), F12. Est. 40 min wall.
- Done when: the new generation is published and on Bigfoot; note its id in the spec. F14, F15 and F17 name it.
- User: no.

**F18a. `mageia10-luks` build and console boots (M7-4 to M7-6).** These come first in wave 3: they need the console and a typed passphrase.
- What:
  - (M7-4) `rebuild-on build mageia10-luks --reserve 16 4` on a pick-host host. Its boot goes through `console-boot.py`, with PROMPT set to the family's prompt (systemd's for S, dracut's "Enter passphrase" for A). Check:
    - no failed unit;
    - BootCurrent `\EFI\mageia\grubx64.efi`;
    - `lsinitrd` showing `crypt`, and `systemd` for family S only;
    - crypttab `crypt_root`.

    Publish from Chopin and relink. `hosts.json` gets `cache_skip` on choubox if the guest is over its limits.
  - (M7-5) `vm-update --try mageia10-luks`.
  - (M7-6, M8's leftover) `bs1-qemu.py --nic-slot2 --luks-typed --luks-off`. This is the full BackShot1 cycle on the guest, which `mageia-bootstrap-qemu.sh`'s rehearsal (install, adopt, boots) didn't run.
- Depends on: F11, F12. Est. 1.5 h build plus ~1 h of runs.
- Done when: all PASS; commits per sub-step.
- User: no.

**F14. SticTest1 `mageia10` (M4 run).**
- What:
  - Run with both archivers on the hosts pick-host gives (spec :996-997), 0 FAIL, on F13's generation.
  - Record upeak/rdpeak and the time, then correct `--reserve`, `estimates.tsv` and the README.
  - Commit F5 with the PASS/LIMIT counts and the hosts in the message.
  - Add a "What M4 found" section, with the rocky10→solus49 correction.
- Depends on: F5, F12, F13. Est. ~7-10 min per run (est., from solus49's 410 s), plus fixes.
- Done when: 0 FAIL; commit.
- User: commit OK.

**F15. HoltTest1 `mageia10` (M5 run).**
- What: `ht1-farm.sh RUN --hosts H1,H2 mageia10=16%4`, with the hosts from pick-host. pick-host keeps D 16 off the small hosts. It uses F12's holt and runs on F13's generation. Each run must show:
  - fsjudge PASS;
  - the source booted through its own NVRAM entry, and the restored disk through the same entry (`ht1.sh`:1772-1778, :2376-2381). This proves the PARTUUID and `(,gpt2)` are kept;
  - F7's initrd check;
  - the dumps agreeing.

  Then put the measured peaks into `ram-sizes.tsv` (ram-size.sh's peak rule), and add a "What M5 found" section.
- Depends on: F6, F7, F12, F13. Est. 30 min wall, plus fixes 0-2 h.
- Done when: two PASS; commit.
- User: commit OK.

**F16. Reformat cell (optional, M5).**
- What: `HT_VARIANT=reformat-xfs HT_REFORMAT=/=xfs`, once. On xfs, `grub2-install` embeds another module, so this tests spec Decision 5's boot stage directly. ext4 is refused, as / is ext4 already ("Left for the Mac", 3).
- The cell's golden plan `holt/tests/corpus/mageia10/plan+reformat-xfs.txt` counts as part of the cell (classes.json `variants_why`), so F17 makes it.
- **Refused by bko-holt by design (run mga5r, czerny): no reformat variant is
  registered.** Its registration would have ridden on F19:
  - `classes.json` `reformat-xfs`;
  - `test_plan.py` `N_HOLT` (:38, "6 +reformat cells" becomes 7);
  - `estimates.tsv`.
- Depends on: F15, D-D. Est. 45 min.
- Done when: PASS.
- User: D-D.

**F17. The live dump and golden plan for `mageia10` (M6).** This runs in parallel with F14 and F15.
- What: one pick-host run of F13's generation under the guest's own vm-run-options (`--uefi --no-secure-boot --guest-vars uefi-vars.fd`) plus `--snapshot`. It produces:
  - a bko-holt dump from main into a private RAW dir, with a hand-written `provenance.tsv`;
  - the before hook (RULES `S-mga L-grub K-mga B-lin M-lin`) saved as `tests/fixtures/guest/mageia10-before.out`;
  - the same image sha256 before and after.

  Then:
  - `corpus_build` twice, with matching sha256s;
  - `collect-dumps.sh --scan` with 0 findings, and `leakscan.py scan --git-email` with 0 findings, on a staging copy outside the repo. This settles GENERIC_HOSTS (`holt/src/redact/tables.rs`:40). The expected answer is no change; if one is needed, it is its own commit;
  - `src.json`, `plan.json`, `plan.txt`, the `index.tsv` row and a corpus README paragraph. Add `plan+reformat-xfs.txt` if F16 runs;
  - a check of the plan for the `grub2-install` line, `DRACUT_EACH_KERNEL`, `grub2-mkconfig`, efibootmgr and no `initramfs-` name. This also strikes :716 and :759;
  - a `class Mageia` in `test_guest_judge.py` that reads the real fixture, plus edited failures.

  `cargo test` runs on a farm host. Raw dumps stay on the host.
- Depends on: F8, F12, F13. Est. 0.4 d.
- Done when: one corpus commit and one judge-test commit.
- User: no.

**F18b. `mageia10-luks` test cells (M7-7 to M7-9).** Written and registered 2026-12-26; M7-9 done the same day, from the first HoltTest2 PASS ("What F18b registered"). Console runs go first in their batch.
- What:
  - (M7-7) SticTest1 `mageia10-luks`: a `check.sh` that reuses F5's `inner.sh` and `judge.py`, with pikaos4-luks's LUKS2 fixture. Counts +1, recomputed at commit time.
  - (M7-8) HoltTest1 with the `console-boot.py` harness on two hosts, at D 16 est.
  - (M7-9) the dump and golden plan, as in F17.
- Depends on: F18a, plus F14 for M7-7, F15 for M7-8 and F17 for M7-9. Est. 0.3 d of code plus 2 h of runs.
- Done when: every run PASS; commits per sub-step.
- User: no.

**F19. Test2 registration (M5 + M6, batched as e4491e99 was).** Done 2026-12-03 for `mageia10` ("What F19 registered"); not committed. The self-test and `cargo test` below still to run.
- What: one commit. Re-read main per hunk first, because other sessions, the Guix session in particular, edit these same lines.
  - `classes.json`: Obscure (:46-48), `holt.uefi` (:68-70), drop `make-mageia.sh` from `unmapped_ignore` (:153), and the reformat variant if F16 ran.
  - `holt/spec.json`, with harness `nvboot-efivars.sh`, which the spec omitted.
  - `guest/spec.json`, modelled on solus49 (:2170-2183):
    - pm urpmi, rules `S-mga L-grub K-mga B-lin M-lin`, fw uefi;
    - **harness** `testvm/make-mageia.sh`, `testvm/mageia/**`, `testvm/update/in-guest.sh#Linux.common`, `#Linux.urpmi`, `testvm/compare/boot-state.sh`, `testvm/test2/guest/new-guest.sh`;
    - **judge** `entry:testvm/test2/guest/known-lines.json#urpmi`.

    For `mageia10-luks`, also its builder files: `realworld/mageia-bootstrap.sh`, plus `mageia-bootstrap-qemu.sh` (route 1) or make-bootstrap.sh's arm (route 2), and `console-boot.py`.
  - `estimates.tsv` `holt:` and `guest:` rows.
  - `guest/limits.json`, only if D-B picks accepting the degraded boot.
  - `holttest1all.batch`:13.
  - The counts, each +1 on whatever main says at commit time (88 today):
    - `plan.py` :2935-2936;
    - `test_plan.py` :38, :706, :717/:720, :855-:1053, :1706;
    - `test_holt.py`:709;
    - `test_guest.py` :58 and :81;
    - the README :24, :27, :192 and :531.
  - `world.py` (`GUESTS`, `UEFI`, `NEW_GUESTS`, `PM['urpmi']`, `LINUX_PMS`).
  - The p2 goldens re-blessed, with only Mageia's lines moving.

  `mageia10-luks` joins this pass if F18b has finished. Otherwise it gets a second, identical pass (D-F).
- Then run the Test2 suite, `t2 self-test --strict-watch` and holt's `cargo test` on a farm host.
- Depends on: F15, F17 (and F16, F18b). Est. 0.3 d.
- Done when: the suites pass; commit.
- User: commit OK.

**F20. Validation and close.** Closed for `mageia10` 2026-12-26, from the records ("What M6 found"). "What M7 found" waits for M7.
- What:
  - `t2 GuestTest2 mageia10` and `t2 HoltTest2 mageia10` (and `-luks`), via pick-host;
  - GuestTest1 grades written into the spec (no grades file exists);
  - "What M6 found" and "What M7 found";
  - fix the Guests row :856 for the family D-C picked (cipher aes-xts-plain64, `crypt_root none luks`);
  - the M10 doc rows: the HoltTest1 1Obscure row (:42), HoltTest1All (:333-346) and SticTest1's README;
  - the Pieces ticked and the memory note rewritten.
- Depends on: F19. Est. 40 min wall, plus 0.1 d.
- Done when: GuestTest2 and HoltTest2 PASS; commit.
- User: commit OK; the final push only if asked.

**F21. The A100 `--luks` (optional, Testing on Thinkpad session).**
- What: only if D-A resumes it.
  - Sync mybig512's backshot1 tools from main first.
  - Reinstall with `mageia-bootstrap.sh --luks --detach`, and capture the panic with a photo, or boot the GRUB recovery entry. The panic gets its own fixer.
  - Then rerun: adopt family S, a drive-unlocked reboot, the cycle, and a plain reboot of the restored disk for bs1-manifest.
- Attended; it goes first in that session's queue.
- Depends on: D-A, and the A100 being free. Est. 0.5 d plus ~1 h of the user's time.
- User: yes.

### Deferred, with reasons

- **BIOS `updtrans` on real BIOS Mageia (What M3 did), and diskdrake LVM-on-LUKS (:1410).** There is no BIOS guest and no BIOS hardware: spec Decision 10 left BIOS out of scope. Spec Decision 4 chose LUKS2 with a plain /boot, not LVM-on-LUKS.
- **DrakX's own LUKS crypttab name and cipher (`crypt_vda3`, aes-xts-benbi).** Only a DrakX GUI install would show them. `holt/src/scenarios/mageia.rs` (:138-150) uses `crypt_vda3` as an assumption, and that stays as it is.
- **`/etc/sysconfig/network` `HOSTNAME=` (What M8 built).** Harmless: adopt handles either case.

### Decisions for the user

- **D-A. M9.** Accept the plain hand-install PASS as M9 and record the A100 `--luks` as skipped (QEMU only, as the memory note says), or resume it (F21). Also say whether Secure Boot goes back on (the note says yes), and whether the restored A100 had its plain reboot. *Recommended: accept, keep "Secure Boot back on", and add the plain reboot to that session's queue if it is missing.*
- **D-B. Degraded boot.** Mask `lm_sensors` and `mdmonitor` in the guest (F4), or accept `"state degraded"` in `guest/limits.json`. The trade-off is B-lin's strictness against fidelity to stock Mageia: DrakX installs and the bootstrap rehearsal fail `mdmonitor` too. limits.json already accepts "state degraded" for bazzite and vanilla3. vm-update doesn't check `is-system-running`, so it is unaffected either way. *Recommended: accept in limits.json, which keeps the guest stock.*
- **D-C. `mageia10-luks`'s family.**
  - Family S is what spec Decision 4 called "BackShot1 family S's rehearsal guest". It matches `mageia-bootstrap.sh --luks` and the A100's panic.
  - Family A is stock Mageia: dracut without systemd, with `crypt` and dracut's prompt. It is what a DrakX LUKS user has (:524-531), and no other cell covers it.

  *Recommended: family S, built by route 1 (it is spec Decision 4 and the BackShot1 path); add a family-A twin later if wanted.*
- **D-D. Reformat cell (F16).** Run `reformat-xfs` or skip it. *Recommended: run it. It costs ~45 min and tests spec Decision 5's grub2-install directly.*
- **D-E. holt-bin.** Only asked if F12 finds that the promoted bko-holt lacks M3: promote a main build, or pass `HT_HOLT` per run (dbed9368 if a copy is still on the farm, otherwise a holt-warm build). *Recommended: `HT_HOLT` per run, with promotion left to its own decision.*
- **D-F. Registration passes.** Register `mageia10` now and `mageia10-luks` in a second pass, or hold everything for one pass. *Recommended: two passes, so `mageia10` doesn't wait on M7.*
- **D-G. The Dec 21 06:00 resume (cron 1e2eebf9, session-only).** Proceed now and delete the cron (F0), or keep the pause and replace the cron with a durable scheduled task. *Recommended: proceed now and delete it.*
- **D-H. A second copy of `rebuild-inputs/mageia10`.** The inputs are ~10 GB, take ~2 h to fetch again, and exist only on Chopin, whose disk was wiped once. Copy them to Bigfoot or cinqcent, or keep one copy. *Recommended: Bigfoot.*

### Totals and costs

*≈ 3.4 d of work (est.), plus 0-1 d of fixes. About 2 d wall, with waves 1-2 in parallel, F18a at the head of wave 3, and F14, F15 and F17 overlapped. Without M7 (F11, F18a, F18b): ≈ 2.3 d.*

**Queue time (est.):**
- SticTest1: ~7-10 min per run (solus49's 410 s) × 2 hosts × 2 guests;
- HoltTest1: ~10 min per run × 4 runs, plus ~15 min for the reformat run;
- `mageia10-luks` build and publish: ~1.5 h;
- vm-update `--ship`, `--try` and `--reproject`: ~1 h;
- GuestTest2 and HoltTest2: ~40 min;
- live dumps: ~1 h each.

**Disk:**
- one more qcow2 per cache host (`mageia10-luks`, ~3-4 GiB est.; `mageia10` is 2.7 GiB before F13);
- a new `mageia10` generation in vm-store and on Bigfoot;
- RAM-disk reservations of D 16 while HoltTest1 runs are live;
- ~10 GB more if D-H says copy.

**The user's time:** commit OKs and D-A to D-H. F21's ~1 h only if D-A resumes it.

## Why

- **DistroWatch #32** (*Check*: not from Mageia's sources), and the largest
  independent RPM system bko doesn't cover. None of the covered systems is
  related to it: Fedora, Rocky, openSUSE and Qubes each have their own
  lineage, and there is no Mandriva, OpenMandriva or ROSA code anywhere in
  the repo. `git grep -i mageia` finds only rEFInd's `os_mageia.png` icons on
  PikaOS's ESP (holt/tests/corpus/pikaos4/src.json:849, 1345, 1838, 2334;
  pikaos4-luks/src.json:975, 1471) and the untracked PCLinuxOS draft
  (docs/design/pclinuxos.md:151, 786: Mageia refused there by ID).
- **An RPM system that breaks Fedora's assumptions.** Its `ID_LIKE` names
  `fedora`, but its boot side isn't Fedora's:
  - the initrd is `initrd-K.img`, made by installkernel and bootloader-config,
    not kernel-install;
  - GRUB has no BLS entries and is built locally, without shim;
  - the ESP is at `/boot/EFI`.

  Supporting Mageia tests that bko-holt keys on what is on disk, not on the
  family name.
- **A third installer lineage among the RPM systems** (DrakX, after Anaconda
  and Agama), with its own layout rules: MBR on BIOS for disks under 2 TiB,
  and a warning for an encrypted `/` without a plain `/boot`.

## What Mageia is (as far as bko cares)

| | Mageia 10 | Nearest supported system |
|---|---|---|
| Release | 10, 2026-06-30; EOL 2028-03-31 (at least 18 months, or 3 months after the next release). 9 has been EOL since 2026-09-30. Upgrading 9 to 10 is supported; upgrading with a Live image is not (the release notes' "Not supported" list, which also rules out 8 to 10 and BIOS to UEFI). The support page's "3 months after the next release" line for 9 is stale | Rocky (point releases) |
| os-release | `ID=mageia`, `VERSION_ID=10` (an integer, no minor), `ID_LIKE="mandriva fedora"`, `PRETTY_NAME="Mageia 10"`, no `VERSION_CODENAME`. `/etc/os-release` links to `../usr/lib/os-release` (mageia-release-common-10-4). Also `/etc/mageia-release`, `/etc/version` and `/etc/product.id`, plus the Mandriva and Red Hat compatibility names | — |
| Media | Classic DrakX DVD `Mageia-10-x86_64.iso`: 5,697,957,888 bytes (5.7 GB, 5.3 GiB), sha512 `e02d5930…a26fd270`. Live Plasma, GNOME and Xfce: 4.6-5.2 GB (decimal). Netinstall: 114 MB, in a tree rebuilt with updates (VERSION "Mageia 10 Official-x86_64-Download 20261126"), so pin it by hash. Each ISO under `iso/10/` has `.md5`, `.sha3` and `.sha512`, each with a **`.gpg` that is an inline-signed message, not a detached signature**. The netinstall ISOs and `distrib/10/x86_64/install/images/*.img` have the sums but **no `.gpg`**: only HTTPS and a pinned hash protect them. Check a signed sum with `gpgv --keyring ./rel.gpg --output - X.sha512.gpg` (prints the sum, exit 0; tested), check the literal file name in it, then `sha512sum -c`. The download page's own `gpg --verify X.sha512.gpg X.sha512` is the detached form and wrong. The ISO key is "Mageia Release" B21076A0CBE4D93D66A9D08D835E41F4EDCA7A90, printed on the download page; it gave a good signature, made 2026-06-28, on the classic sha512. The package key is "Mageia Packages" 00EDB89585B012A8916F0DF8B742FA8B80420F66 | Solus (signed sums), Rocky (gpgv plus a pinned fingerprint, make-rocky.sh:89-94) |
| ISO boot | **`/boot/vmlinuz` and `/boot/all.rdz`** on the DVD, booted by GRUB 2 for BIOS and UEFI (`/boot/grub2/grub.cfg`, `EFI/BOOT/grub.cfg`); the DVD has no `isolinux/` (that tree is only in the mirror's `distrib/`). Settled by M1 | — |
| Installer | DrakX (Perl). Unattended by `kickstart=FILE` (the same option as `auto_install=`, install/install2.pm:713): a Perl hash `auto_inst.cfg.pl`. `kickstart=floppy` reads `auto_inst.cfg` or `.pl` from `removable_media__early_in_install()`: USB keys (`isKeyUsb`) or `media_type eq 'fd'` devices, trying ext4, vfat, then ntfs-3g (install/any.pm:1083-1102, 1373-1381). A virtio disk isn't one. `automatic=method:cdrom` answers stage 1, and the DVD's GRUB "Install Mageia" entry already passes it (M1); stage 1 also takes `method:disk,…` and `method:http,network:dhcp,…` (techinfos.txt:9-21, 31, 74-80). Every install leaves a template in `/root/drakx/auto_inst.cfg.pl` (install/any.pm:930, 943-994). Its keys are at install/any.pm:957, plus `default_packages` (:947) and `enabled_media` (:967, used at :536-539). **The template has no LUKS key**: partitions keep only `fs_type hd level mntpoint options parts size VG_name` (install/any.pm:948-953), and the key goes to cryptsetup through a private `/tmp/.dmcrypt_key-PID` (fs/dmcrypt.pm:106-109). It does keep root's and the users' **password hashes**; only `oldu oldg password password2` are dropped (install/any.pm:970-974). A serial-only install (`console=ttyS0,115200n8`, without `text`: What M1 found) is a *Check*. DrakX has a remote X display (`display=HOST:N`, install2.pm's parse_args) but no VNC or SSH mode (*Check*) | Rocky (kickstart), Leap (Agama JSON) |
| Layout | ext4 by default (fs/type.pm:305); btrfs, xfs, f2fs, jfs and nilfs2 are offered. btrfs gets no subvolumes, as far as the code shows (*Check*). The "simple" layout is `/` plus swap of at most 4 GB, and a separate `/home` only on disks of 51,200 MB or more (fsedit.pm:24-28). **The ESP is at `/boot/EFI`**, 100-300 MB, made with `pt_type => 0xef`, the EFI System type (fsedit.pm:58-63, 61). The table is GPT on UEFI or disks over 2 TiB, else MBR (partition_table.pm:256-261); BIOS on GPT gets a BIOS_GRUB partition (fsedit.pm:575-590). LVM is offered but not the default | Fedora (GRUB 2, an ESP in fstab) |
| Encryption | `cryptsetup --cipher=aes-xts-benbi --key-size=512 luksFormat` with no `--type`, so probably LUKS2 with argon2id on cryptsetup 2.8.3 (fs/dmcrypt.pm:108; the compiled-in default type is a *Check* with luksDump). An encrypted `/` without a separate `/boot` gets a `cdie` (fsedit.pm:472-475), a warning the user may be allowed to override (*Check*); an override gives a LUKS2 `/` behind `GRUB_ENABLE_CRYPTODISK=y` that GRUB 2.12 can't open if it is argon2id. Only an encrypted `/boot` is a hard `die` (:477-479). The release notes' encrypted-upgrade section describes LVM-on-LUKS with "/boot outside of the encrypted LVM" (*Check* that diskdrake offers it). drakx writes `/etc/crypttab` (fs/dmcrypt.pm:97-100) | Mint, Pop (plain /boot, LUKS2 root) |
| Boot loader | grub2 and grub2-efi 2.12-15. The config is `/boot/grub2/grub.cfg`, made by `grub2-mkconfig` (bootloader.pm:2141-2146); `update-grub` is a wrapper for it. No BLS. `/etc/default/grub` has `ENABLE_CRYPTODISK=y`, and drakx adds `GRUB_DEFAULT=saved` and `GRUB_SAVEDEFAULT=true` (bootloader.pm:2082-2110). The ESP holds `EFI/mageia/grubx64.efi` (bootloader.pm:304); `EFI/BOOT/BOOTX64.EFI` exists only with `--removable` (:304-305), and there is no shim fallback (fbx64). drakx writes `/boot/grub2/install.sh` (dxb `bootloader.pm:2161-2177`): on BIOS `grub2-install DEVICE`; on UEFI plain `grub2-install` (or `--removable`, or `--bootloader-id=tmp --no-nvram` with no ESP). The UEFI default has no `--no-nvram`, so it makes the NVRAM entry; the ID `mageia` comes from `GRUB_DISTRIBUTOR=Mageia`. **grub2-common's scriptlet re-runs install.sh on a GRUB update** (`[ "$LOADER" = "GRUB2" ] && /boot/grub2/install.sh`, when `/boot/grub2/updtrans` exists; grub2-common-2.12-15's rpm header). Tool names are `grub2-*` plus `update-grub`/`update-grub2`: **no `grub-install`** (grub2-common `usr/sbin`, `usr/bin`). 10_linux searches `initrd.img-V`, then `initrd-V.img`, before `initramfs-V.img` (grub2-common `etc/grub.d/10_linux:262-265`). Fedora's patches are in: `gen_grub_cfgstub` (an ESP stub grub.cfg pointing at /boot/grub2 by UUID), `grub2-set-bootflag`, `grub2-get-kernel-settings`, `08_fallback_counting`, `10_reset_boot_success`, `12_menu_auto_hide`, `14_menu_show_once`, `grub2-systemd-integration.service`. Whether DrakX writes an `EFI/mageia/grub.cfg` stub is a *Check* (M2). rEFInd 0.14.2 is an installer option | Fedora (`/boot/grub2`), minus shim |
| Secure Boot | **None.** There is no shim or mokutil in core, and the kernel has no module signing and no lockdown. OVMF and the A100 must run with Secure Boot off | PikaOS (`--no-secure-boot`) |
| Kernel | kernel-desktop (the default; drakx always picks it on x86_64, install/pkgs.pm:153-181), kernel-server and kernel-linus, each with a `-latest` metapackage. 6.18.35 at release, 6.18.60 in updates. `/boot/vmlinuz-6.18.35-desktop-1.mga10`, `initrd-6.18.35-desktop-1.mga10.img`, `config-…`, `System.map-…` and `symvers-….xz`, plus the symlinks `vmlinuz`, `initrd.img`, `vmlinuz-desktop` and `initrd-desktop.img`; the kernel %post makes them only `if [ -e initrd-K.img ]`. Config: no module signing, no lockdown; `CONFIG_EFIVAR_FS=m`, `VIRTIO_BLK=m`, `VFAT_FS=m`, as on Leap, harmless with a generic image | Leap (`initrd-K`) |
| Initramfs | dracut 109; `mkinitrd` is a link to dracut. The kernel's %post runs `/sbin/installkernel` (bootloader-utils), which runs `bootloader-config`, which runs `mkinitrd -f /boot/initrd-K.img K` (bootloader.pm:184-212) and adds the entry. **dracut itself defaults to `/boot/initrd-K.img`**: Mageia's patch sets `initrdname="initrd-${kernel}.img"` (dracut `usr/bin/dracut:1241-1244`) and uses `/boot/$initrdname` when `/boot/vmlinuz-K` exists and there is no BLS `loader/entries` and no `/lib/modules/K/initrd` (:1265-1268). `lsinitrd -k K` tries `initramfs-K.img` first, then `initrd-K.img` (`usr/bin/lsinitrd:140-143`), so a stray `initramfs-K.img` would win. **Generic, not host-only**: `hostonly=${hostonly-}` (dracut:1375), `/etc/dracut.conf` and `/usr/lib/dracut/dracut.conf.d` empty, bootloader-utils' `INITRDOPTS=""`. With swap, drakx writes **`/etc/dracut.conf.d/51-mageia-resume.conf`** (`add_device+=" <swap> "`) and adds `resume=<swap>` to the command line, the swap usually by `UUID=` (dxb `any.pm:169-178`; wild_device.pm:85-93) | Gentoo (dracut), Leap (`initrd-K`) |
| Packages | rpm 4.20.1, sqlite, in **`/var/lib/rpm`** (not `/usr/lib/sysimage`). **urpmi** 8.13x is the primary tool (`/etc/urpmi/urpmi.cfg`, `/var/lib/urpmi`). **dnf5** 5.4 is installed beside it on fresh installs, with the core release and updates repos enabled (mageia-repos-10-2). `/usr/bin/dnf` is a symlink to `dnf5` (M1). A DVD install leaves urpmi with only the DVD medium. Mageia's own `remove-old-kernels` 1.0.6 is in core and installed by default (rpmsrate:674, CAT_SYSTEM level 5). Core has `lib64nss-mdns2` 0.15.1 (+ `nss-mdns-data`), `avahi` 0.8, `openssh-server` 10.0p1, `python3` 3.13.13, `efibootmgr` 18, `shorewall` 5.2.8, `shorewall-ipv6` and `firewalld` 2.4.0 (core.txt) | Rocky (rpm) |
| Init and security | systemd 258.7, usr-merged. SELinux is built in, but `CONFIG_LSM="yama,landlock,bpf"` leaves it off; there is no AppArmor. Presets enable sshd, chronyd, NetworkManager, dhcpcd, avahi-daemon, firewalld and shorewall (whichever is installed), crond, `plocate-updatedb.timer`, `dnf-makecache.timer` and rpmdb-rebuild. The "SSH Server" group is selected by default (compssUsers.pl:211-215). Classic installs use **shorewall** (with mandi-ifw); firewalld with manafirewall is the newer option | — |
| msec | Security level "standard" (security/level.pm:8-25). `msec.service` runs at boot; `/etc/cron.hourly/msec` re-applies settings every hour; the daily and weekly checks write `/var/log/security*` and `/var/log/msec.log`. `CHECK_PERMS_ENFORCE=no` at "standard", so it reports file modes but doesn't change them; the only `force` entries in perm.standard are under /var/log. drakx's `security` is numeric: 0 none, 1 standard, 2 secure (security/level.pm:8-14, 39-45). `ALLOW_REMOTE_ROOT_LOGIN=without-password`, and **msec writes `/etc/ssh/sshd_config`**: its regex knows only `PermitRootLogin (no\|yes\|without-password\|forced-commands-only)` (msec `plugins/network.py:76`); with none of those uncommented in the main file (adopt's `prohibit-password`, or a drop-in), it appends `PermitRootLogin without-password` at the end (network.py:120-141; libmsec.py:535 `at_end_if_not_found=1`), at boot and hourly, once. sshd's first match keeps an earlier line, so login works, but the file changes | — |
| Per-boot churn | `mandriva-everytime.service` (its script `/usr/libexec/mageia_everytime`, initscripts) rewrites `/etc/issue` when `SECURE_LEVEL<4`, and `/etc/issue.net` only when `SECURE_LEVEL<3`; the default is 3 when `/etc/sysconfig/msec` doesn't set it, so issue.net looked unlikely to be rewritten; it is (settled 2026-12-01: both come back with the same bytes at every boot, Rehearsed). It also creates `/etc/resolv.conf` if missing, runs Globetrotter's `hwprofile` or `set-netprofile` if present, and runs harddrake's hardware check. **On new hardware harddrake can reconfigure X/KMS, the kernel command line and modules**, and shows dialogs with a 25 s timeout. It writes `/etc/sysconfig/harddrake2/{previous_hw,kernel,xorg}`. `mandriva-save-dmesg` rotates `/var/log/dmesg` | — |

## What already works, and what doesn't

**bko-holt `dump`:**

- **Distro gate: a gap.** `supported()` matches the ID plus the VERSION_ID
  major (holt/src/osrel.rs:333-339). A Mageia dump today stops with "this is
  Mageia 10 (ID=mageia, VERSION_ID=10), and bko-holt dump supports only …"
  (holt/src/osrel.rs:405-414); load refuses too
  (holt/src/load/layout.rs:242-256). The fix is a
  `("mageia", "10", "Mageia 10")` row, by major, as Solus and Leap have
  (holt/src/osrel.rs:192-197, 222-226).
  - Tests: 10 is accepted; 9 and 11 are refused; an `ID=openmandriva`
    and an `ID_LIKE=mageia` lookalike are refused.
  - The README list must be updated too (holt/README.md:79-88). Otherwise
    tests/readme.rs fails.
  - No code acts on `ID_LIKE`: its only use is redaction
    (holt/src/redact.rs:619), and a grep of testvm's scripts finds no branch
    on it either.
- **GRUB dir: works.** `grub_json` takes `/boot/grub2` when `/boot/grub` is
  absent (holt/src/boot.rs:233-238).
- **Loader: works.** On UEFI, `\EFI\mageia\grubx64.efi` gives `grub` by its
  name (holt/src/boot.rs:1249), and so does an ESP holding `/grubx64.efi`
  (holt/src/boot.rs:1316-1318). With no Mok variables and no "SHIM" in the path,
  `via_shim` is false. On BIOS, an MBR classed `grub2` gives `grub`
  (holt/src/boot.rs:1354-1357). Mageia's boot.img is classed `grub2` (F10): the
  DVD's grub2-2.12-15 `/usr/lib/grub/i386-pc/boot.img` (sha256 6343b7e9…4d3450),
  as packaged and as grub2-install leaves it on a hard disk; the ignored test
  `mageia_real_boot_img` reads it. The update's 2.12-15.1 wasn't checked.
- **ESP at `/boot/EFI`: works.** drakx makes it with `pt_type => 0xef`
  (fsedit.pm:61); that this maps to the GPT ESP GUID on a GPT disk is nearly
  certain; M2 confirmed it (C12A7328-…, What M2 found). `mounted_esps` takes any vfat
  mount of an ESP-type partition (holt/src/report.rs:1097-1110).
- **`loader.package`: cosmetic.** It comes out null, because Mageia's
  `grub2-efi` isn't in `grub_efi_packages` (holt/src/arch.rs:89-97) and
  `grub2` isn't in `grub_bios_packages` (holt/src/arch.rs:98).
  - Fedora, Rocky and Leap already have it null in the corpus. Its only
    reader in load is `grub_install_is_debians`
    (holt/src/load/commands.rs:7620-7631).
  - Adding `grub2-efi`, a name only Mageia uses, is safe. Adding `grub2` to
    the BIOS list would change openSUSE BIOS dumps, so it isn't proposed.
- **boot.packages fingerprint: a small gap.** `grub2`, `grub2-common`,
  `dracut`, lvm2, cryptsetup and efibootmgr are already listed
  (holt/src/boot/packages.rs:403-503). Add only names no other guest has:
  `grub2-efi`, `bootloader-utils`, `kernel-desktop-latest` and
  `kernel-server-latest`. `has_package` is an exact match
  (holt/src/boot/packages.rs:33-41), so versioned kernel package names can
  only be fingerprinted through the `-latest` metapackages.
- **Packages: works.** `installed_packages` reaches
  `/var/lib/rpm` and runs `rpm -qa`
  (holt/src/boot/packages.rs:106-124, 360-376).
- **Generator: works.** dracut is detected from the installed package
  (holt/src/boot.rs:1040-1080). The prebuilt test looks for
  `/usr/lib/kernel/*.initrd` (holt/src/boot.rs:1053-1060), which Mageia
  doesn't have (F17: mageia10 has none, and its dump says dracut).
- **Kernels: a gap.** `kernels_json` takes versions from the prefixes
  vmlinuz-, kernel-, initrd.img-, config-, System.map-, initramfs- and
  booster.img- (holt/src/boot.rs:793-801). It looks for the initrd only as
  `initrd.img-V`, `initramfs-V.img`, `initramfs-V` or `booster.img-V`
  (holt/src/boot.rs:817-821). On Mageia:
  - every kernel gets `initrd_bytes: null`;
  - `vmlinuz-desktop` becomes a kernel "desktop" with `vmlinuz_bytes` set
    (holt/src/sys.rs:428-433 follows the link) and `modules_installed:
    false`.

  That is harmless to load: `reformat::oldest_kernel` skips what doesn't
  parse (holt/src/load/reformat.rs:261-271), and `DRACUT_EACH_KERNEL` walks
  `/lib/modules/*`, not the dump's list (holt/src/load/commands.rs:944-955).
  It makes the record wrong, and K-mga and the golden read it. It is the
  same class (bogus kernel versions) as RustAudit's H4-04
  (testvm/audit/rust/findings.tsv:62, about `initrd.img-V.dpkg-bak`) and
  Slackware's "huge"; the symlink rule fixes "huge", not H4-04 itself. Fix
  (Decision 6):
  - look up `/boot/initrd-{v}.img`;
  - don't count a `vmlinuz-X` that is a symlink to another listed kernel's
    file as a kernel. Land this with the lookup, or before it: with the
    lookup alone, the pseudo-kernel "desktop" gets `initrd_bytes` through
    the `initrd-desktop.img` link (holt/src/sys.rs:428-433 follows links),
    and any per-kernel loop like Gentoo's (holt/src/load/commands.rs:7397-7409)
    would skip it only because `modules_installed` is false, with a
    misleading "no /lib/modules/desktop" note.
- **Redaction: cosmetic.**
  - `release_label`'s SYSTEMS (holt/src/redact.rs:414-436) lacks
    `mageia`, so a leftover ISO label would be pseudonymised.
  - `GENERIC_HOSTS` (holt/src/redact.rs:185-233, now redact/tables.rs): no
    change (F17). mageia10's hostname, `mageia10`, is replaced by a pseudonym,
    and the leak scans of its dump and plans found nothing. The guest's
    hostname is its installer profile's, so DrakX's own default stays unseen;
    it is harmless either way.

**bko-holt `load`:**

- **Partitions, LUKS, LVM, fstab and crypttab: works.** None of this is keyed
  on the distro. `crypttab_in_initramfs` is just whether /etc/crypttab exists
  (holt/src/boot.rs:1100).
- **SELinux: works** (no-ops). The relabel steps are gated on
  `/etc/selinux/config` (holt/src/load/commands.rs:5092, 6648), which a
  default Mageia lacks (F17: mageia10's `/etc/selinux` holds only
  `semanage.conf`).
- **BIOS: works, as on Fedora and Rocky.** The `("grub", false)` arm
  (holt/src/load/commands.rs:6344-6361) runs `grub2-install --target=i386-pc
  DISK`. The `grub2-` names come from `grub_tool`, keyed on `/boot/grub2`
  (holt/src/load/commands.rs:7224-7231). Mageia isn't in `DEBIAN_GRUB_IDS`
  (holt/src/load/commands.rs:19-28), so it gets `grub2-mkconfig -o
  /boot/grub2/grub.cfg` (holt/src/load/commands.rs:6980-6997). The goldens
  for this shape are tests/corpus/fedora44/plan.txt:87,90 and
  rocky10/plan.txt:76,79. The install disk comes from MBR detection.
- **BIOS `install.sh`: a gap** (Decision 11). load restores
  `/boot/grub2/install.sh` (`grub2-install /dev/sdX`, dxb
  `bootloader.pm:2161-2177`) unchanged, and grub2-common's scriptlet re-runs
  it on a GRUB update. After a restore to a differently named disk (sda to
  nvme0n1), a later update installs to the source's device name. It is the
  class of the debconf `grub-pc/install_devices` note
  (holt/src/load/commands.rs:6352-6359). On UEFI, install.sh names no device
  (plain `grub2-install`), so it needs nothing.
- **UEFI GRUB: a gap.** Mageia lands in
  `("grub", true) if self.grub_dir() == "/boot/grub2"`
  (holt/src/load/commands.rs:6387-6395). That arm runs no grub2-install and
  only remakes grub.cfg. Its note says "through shim (Fedora, Rocky,
  openSUSE)", which is wrong for Mageia. Mageia's grubx64.efi is
  grub2-install's own core image, so:
  - (a) its embedded prefix names /boot by UUID (grub2-install's strings
    include `search.fs_uuid %s root`) or by partition number (M2: by partition, `(,gpt2)/boot/grub2`), the
    Guix problem that `bko-holt grub-prefix` fixes
    (holt/src/load/grubprefix.rs:1-24). A `--reformat` (new UUID) or a
    layout that renumbers /boot breaks it. If DrakX writes a
    `gen_grub_cfgstub` stub `EFI/mageia/grub.cfg` (M2: it doesn't), the stub's
    UUID is what goes stale instead;
  - (b) it embeds only the module for the source /boot's file system, so a
    `--reformat` of /boot to another type leaves GRUB unable to read
    `/boot/grub2`.

  The generic arm (holt/src/load/commands.rs:6421-6437) would fix both, but
  it hard-codes `"grub-install"` (:6432-6433) instead of
  `grub_tool("install")`, and Mageia has no `grub-install` name (grub2-common
  ships only `grub2-*` plus `update-grub`/`update-grub2`), so it would fail.
  The fix is a Mageia arm (Decision 5), keyed on `os.id == mageia` so that no
  Fedora, Rocky or Leap golden moves:
  - run `chroot T grub2-install --target=x86_64-efi
    --efi-directory=<the ESP's mounted_at, /boot/EFI> --bootloader-id=mageia
    --no-nvram`;
  - refresh `EFI/BOOT/BOOTX64.EFI` the same way when
    `fallback_is_grub_copy` says it is GRUB's
    (holt/src/load/commands.rs:7633-7640);
  - then `grub2-mkconfig`;
  - then `efi_entries` makes the NVRAM entry
    (holt/src/load/commands.rs:8034-8180). `bootloader_id` already takes
    "mageia" from BootCurrent or from the ESP's grubx64.efi
    (holt/src/load/commands.rs:7958-8030).
- **Initramfs: works.** Plain dracut takes `DRACUT_EACH_KERNEL`
  (holt/src/load/commands.rs:944-955, chosen at :7301). It runs
  `lsinitrd -k K` and then `dracut --force --kver K`, both by dracut's
  default name, which on Mageia is `/boot/initrd-K.img` (dracut
  `usr/bin/dracut:1241-1244, 1265-1268`; lsinitrd's fallback at
  `usr/bin/lsinitrd:140-143`). So the restored image's `--add-drivers` and
  resume carry over (the Leap efivarfs lesson,
  holt/src/load/commands.rs:910-943), and the remade file is the one
  10_linux and the `initrd.img` symlink name. One caveat: if an
  `initramfs-K.img` ever exists beside it, lsinitrd reads that one. No
  Gentoo-style `DRACUT_ONE_IMAGE` arm (holt/src/load/commands.rs:964-972,
  `gentoo_initramfs` from :7359) is needed.
- **Swap UUID and `51-mageia-resume.conf`: works.** load keeps swap's UUID
  (`mkswap -U`: `mkswap` in holt/src/load/commands.rs), so drakx's
  `add_device+=` and `resume=UUID=` stay valid. No path gives it a new one
  (F10): the only other builder, rewrite.rs's `remake_swapfile`, passes `-U`
  too, and `--new-uuids` is refused as not built (commands.rs, `opts.new_uuids`).
  If that option is ever built, it must rewrite this conf.d file and the
  command line together. `mageia_swap_keeps_its_uuid` pins it on UEFI and BIOS.
- **`--reformat` image check: works.** `initramfs_images` already takes
  `initrd-*` (holt/src/load/rewrite.rs:928-935). The `initrd-desktop.img`
  symlink is skipped: `is_file` uses `symlink_metadata`
  (holt/src/load/rewrite.rs:450-451).

**The rescue image:** no change ([[one-kernel-rescue]]). The boot stage runs
the target's own grub2-install, dracut and grub2-mkconfig in the chroot, and
the stick's efibootmgr.

## Guests

`vm-run-options` is **`--uefi --no-secure-boot --guest-vars uefi-vars.fd`**,
as void-zbm writes it (testvm/make-void-zfs.sh:431). `--no-secure-boot`
(testvm/vm-run:21-26) because Mageia has no signed shim. `--guest-vars`
because vm-run otherwise gives every run a fresh copy of the variable store
(testvm/vm-run:27-48, 523-525), and with no boot entry OVMF boots only
`EFI/BOOT/BOOTX64.EFI`, which a default DrakX UEFI install doesn't write
(install.sh has no `--removable`, dxb `bootloader.pm:2161-2177`; `:304-305`).
Without it, every boot after the install (SticTest1, GuestTest, vm-update,
bs1-qemu's fallback) finds no loader. ht1.sh already boots the source and
the restored disk on copies of `vms/$G/uefi-vars.fd` under
`--no-secure-boot` (testvm/holttest1d/ht1.sh:354-380), and bs1-qemu.py's
`own_nvram` does the same (testvm/realworld/backshot1/bs1-qemu.py:294-304).
The other way, a postInstall `grub2-install --removable`, would change the
source tree away from DrakX's real layout, so it isn't proposed.

| Guest | Layout | What it covers |
|---|---|---|
| `mageia10` | DrakX's defaults on a 32 GiB disk under UEFI: GPT, a ~300 MB ESP at `/boot/EFI`, ext4 `/`, swap of at most 4 GB (so `51-mageia-resume.conf` and `resume=`), and no `/home` (the disk is under 51,200 MB). kernel-desktop, GRUB 2 with an NVRAM entry in the kept `uefi-vars.fd`, shorewall on with 22/tcp open | the default install; `/boot/EFI`; grub2-install rebuilt in load; dracut writing `initrd-K.img` by default; urpmi; msec |
| `mageia10-luks` (Decision 4) | The same disk size, with `/` on LUKS2 (`aes-xts-plain64`) as `mageia-bootstrap.sh --luks` makes it (family S, D-C), a plain ext4 `/boot`, and `crypt_root` in crypttab with `none luks`. LVM-on-LUKS with /boot outside, the layout the release notes describe, is the alternative (*Check* diskdrake) | dracut's systemd-cryptsetup unlock; plain `/boot` beside a LUKS root; BackShot1 family S's rehearsal guest. The passphrase is typed over serial by `console-boot.py` from `vms/mageia10-luks/console-passphrase`. Its `PROMPT` (testvm/console-boot.py:21) matches systemd's "Please enter passphrase for disk". Plymouth must be off (`rd.plymouth=0` or `plymouth.enable=0`, *Check*); [[front-load-manual-tests]] puts its runs first |

The ISO is the classic DVD (Decision 2), with its `.sha512`, the `.gpg` and
the release key, kept in Chopin's `/bkoscratch/rebuild-inputs/mageia10/`.
`rebuild-on` copies them to the build host (testvm/rebuild-on:7-23), never
whole images ([[update-guests-not-copy]]). The script pins the ISO's sha512
and the key's fingerprint (checked separately: gpgv exits 0 for any good
signature in its keyring), then runs `gpgv --keyring ./rel.gpg --output -
X.sha512.gpg`, since the `.gpg` isn't detached, checks that the literal file
name in the message is the expected `.sha512`, and runs `sha512sum -c`
(the shape of testvm/make-rocky.sh:89-94).

**How it is built** (Decision 2). The recommendation is DrakX's own
auto_install from the classic DVD: `testvm/make-mageia.sh FLAVOR ISO
WORK_DIR`, with `testvm/mageia/auto_inst.cfg.pl.in` and a post-install
script. Its template is make-rocky.sh, with make-fedora.sh's UEFI half:

- check the signed sums with gpgv as above (as testvm/make-rocky.sh:89-94);
- extract `/boot/vmlinuz` and `/boot/all.rdz` with xorriso (the DVD has
  no `isolinux/`; What M1 found)
  (make-rocky.sh:102);
- fill the profile with `@HOSTNAME@`, `@ROOT_PASSWORD_HASH@` and
  `@AUTHORIZED_KEY@` (make-rocky.sh:119), then check its syntax with
  `perl -cw`, as make-opensuse.sh checks its XML (:267);
- put it on a whole-disk ("superfloppy") FAT image made with `mformat -i`
  and `mcopy` (make-qubes.sh:35-38), which drakx reads through its raw_hds
  branch, and attach it as a **USB key**: `-device qemu-xhci,id=xhci
  -device usb-storage,bus=xhci.0,drive=stick,removable=on`, as
  make-opensuse.sh:382-383 attaches its stick (*Check* what `isKeyUsb`
  tests). Not as a virtio disk, as make-qubes.sh does: drakx wouldn't look
  there. A floppy on q35 would need an explicit `isa-fdc` (*Check*). Boot
  `-kernel … -initrd … -append "automatic=method:cdrom kickstart=floppy
  console=ttyS0,115200n8"` (no `text`: it makes the auto install interactive, What M1 found) with `-no-reboot` (make-rocky.sh:163-164).
  Fetching the profile over HTTP from 10.0.2.2 is a *Check*: the file is
  relative to the stage2 medium (install/any.pm:1117-1119);
- boot OVMF code with a **kept** variable store, written beside the disk as
  `uefi-vars.fd` (as make-opensuse.sh:380 keeps its store with
  `--uefi-vars uefi-vars.fd`), not make-fedora.sh's throwaway one
  (make-fedora.sh:262-270): grub2-install's NVRAM entry is the only boot
  path. Write `vm-run-options` with `--guest-vars uefi-vars.fd` (shape at
  make-fedora.sh:306-309), check that the disk isn't nearly empty, then
  take the snapshot `fresh-install` (:351).

The profile's keys are taken from a hand install's
`/root/drakx/auto_inst.cfg.pl` (install/any.pm:943-994; the exact names are a
*Check*, since the wiki was unreadable):

- `partitioning => { clearall => 1, auto_allocate => 1 }`;
- **`security => 1`** ("standard"), kept as the user would get it. The key
  is numeric (security/level.pm:8-14, 39-45): the string `'standard'`
  numifies to 0, so `configure_firewall`'s `$o->{security} >= 1` is false
  (install/steps.pm:818) and `security::level::set` gives msec level
  "none";
- **`firewall_ports => '22/tcp'`** (space-separated, e.g. `'22/tcp
  5353/udp'`): without it shorewall opens nothing in auto mode at level 1 or
  higher (install/steps.pm:814-824; drakx-net drakfirewall.pm:217-231);
- **an explicit package selection**: `compssListLevel => 5` and
  `compssUsersChoice => { … }` (rpmsrate flags); without `compssListLevel`
  the auto install selects nothing from rpmsrate (What M1 found);
- `users` with the `tester` user;
- `postInstall`, which sets root's key and generated password, adds
  `console=ttyS0,115200n8` to `GRUB_CMDLINE_LINUX`, sets text-mode boot
  and reruns `grub2-mkconfig`, replaces the DVD medium with online ones
  (`urpmi.removemedia -a; urpmi.addmedia --distrib --mirrorlist
  <mirrorlist>`, or the same in M2's first vm-update) so that
  `urpmi.update -a` and `S-mga` work, then echoes BACKOTTER-INSTALL-OK to
  ttyS0 (as testvm/make-solus.sh:185 checks);
- `autoExitInstall => 1`.

The other paths:

- **Fallback:** Mageia's Live ISO booted with a `systemd.run=` install.sh,
  as make-solus.sh does (:115, :141-151, :170-185). install.sh lays out
  DrakX's partitions by hand, then runs `urpmi --root` or draklive-install's
  copy, grub2-install and dracut. This is a copy of the installer, not the
  installer.
- **For `mageia10-luks`**, since auto_install can't take a LUKS key
  (install/any.pm:948-953): install.sh's LUKS path. It is the same script that
  BackShot1's `mageia-bootstrap.sh` mirrors, so one script serves both
  (Decision 4).
- **Not recommended:** `make-bootstrap.sh` (an Arch live system; dnf from
  Arch's extra repo is untested) and a hand install kept as a pinned image.

Each guest then gets:

- `testvm/rebuild-one.sh` lines: the recipe as at :188-191 (solus49), the
  ISO-check list at :259, and `shares()` (:43-49) so that `-luks` reads
  `mageia10`'s inputs;
- a `hosts.json` `cache_skip` on choubox if it is over choubox's limits
  (as at :111);
- `ram-sizes.tsv` rows: first est. D 16, MEM 4, as solus49 and pikaos4
  measured, not D 8;
- `vm-store` publish from Chopin only (testvm/rebuild-on:32-37), early, so
  the small hosts can take its cells ([[image-store-bigfoot]]; HOSTS.md:413-416);
- a GuestTest1 grade.

The builds run under `testvm/rebuild-on build mageia10 --reserve 16 4` on a
build host picked by `pick-host` ([[split-chopin-cinqcent]]), in
`/mnt/bko-ram` ([[work-in-ram]]).

**vm-update** (Decision 3): a new `# t2-section: Linux.urpmi` in
testvm/update/in-guest.sh, chosen by `ID=mageia` before the `Linux.dnf` arm
(:1321-1339). Today that arm would catch Mageia first, since dnf5 is
installed. The section runs:

- `urpmi.update -a`, then `urpmi --auto --auto-update`;
- Mageia's own `remove-old-kernels` (1.0.6, in core and installed by
  default, rpmsrate:674) with a keep-2 setting (its flags and config are a
  *Check*), rather than a hand-written removal pass. It must never remove
  the `-latest` metapackages or the running kernel (*Check*);
- `urpmi --clean`.

Also:

- testvm/update/pkgset.sh:185 already lists Mageia as `rpm` (`has dnf`);
  add `|| has urpmi`, so it doesn't depend on dnf being installed;
- fingerprint.py's `LINUX_KINDS` already has `rpm` (:99); add the boot
  packages named above;
- `vm-update --try` first, then `--ship` on a cache host, with Chopin
  committing and publishing ([[update-guests-not-copy]]).

## Tests

**SticTest1** (`testvm/stictest1/mageia10`, and `mageia10-luks` if built):

- `check.sh`, `inner.sh`, `judge.py` and `fixture.sh` come from `rocky10`'s
  (rpm, GRUB 2, ext4), with `fatattr.py` from `leap16` or `solus49` for the
  ESP, and `pikaos4-luks`'s LUKS2 made with the guest's header parameters
  for the `-luks` entry;
- the scratch disk is laid out from the guest's own `sfdisk -d`, with the
  ESP at `tree/boot/EFI` inside the backed-up path;
- real examples: `/boot`'s kernels, `initrd-K.img` and the four symlinks,
  `/boot/grub2`, the ESP's `EFI/mageia`, `/var/lib/rpm`'s sqlite database,
  `/var/lib/urpmi`, `/etc/security/msec`, `/etc/shorewall`,
  `/etc/dracut.conf.d/51-mageia-resume.conf` and `/boot/grub2/install.sh`;
- both archivers. Run on the hosts `pick-host` gives, not "both hosts" as a
  rule ([[split-chopin-cinqcent]]);
- registered in `stic/manifests.json` (as at :1299), `limits.json` (:428),
  `tests/test_stic.py:73`'s count (82 today, +1 or +2: re-read first), and
  `estimates.tsv` (as `stic:solus49` at :58, est. 400 s);
- SticTest1's README: the host table (:75) and the estimates line (:193).

**HoltTest1:** both guests join **1Obscure** (Decision 7). That means
`classes.json`'s `holt.families.Obscure` (:46-48) and `holt.uefi` (:68-70),
the holttest1d README's row (:42) with a Mageia paragraph, and
`batches/holttest1all.batch:13`.

- **judge.py:** the ESP tree is `boot/EFI/EFI/mageia/…`, which none of the
  existing lower-case `^(boot/)?efi/EFI` rules cover. A `MAGEIA_KEPT`
  pattern shaped like `OPENSUSE_KEPT` (testvm/holttest1d/judge.py:366-377),
  not `SOLUS_KEPT` (:358): SOLUS_KEPT holds the whole ESP because nothing on
  it is rewritten, while Mageia's grubx64.efi is. Detection beside opensuse
  and solus (:1056-1059).
  - **Allowed to change (`_WRITTEN`, judge.py:247):**
    `boot/EFI/EFI/mageia/grubx64.efi` and `boot/EFI/EFI/BOOT/BOOTX64.EFI`
    when it is a GRUB copy (a new MAGEIA rule); all of `boot/grub2`, which
    BOOT_STAGE already excuses (`^boot/grub2?(/|$)`, judge.py:249), because
    grub2-install copies every module, `.lst`, font and locale again;
    `boot/initrd-*` (judge.py:251, which already covers
    `initrd-desktop.img`, link included). For `grubenv`, compare bytes, not
    mtime: GRUB's save_env (`GRUB_SAVEDEFAULT=true`) rewrites its block in
    place, the same bytes when the same entry boots (*Check* in M2).
  - **Byte-identical to the source:** the rest of `boot/EFI/` (MAGEIA_KEPT;
    a `gen_grub_cfgstub` stub `EFI/mageia/grub.cfg`, if M2 finds one, is
    excused like openSUSE's stub), the `vmlinuz`, `initrd.img` and
    `vmlinuz-desktop` symlinks, and `etc/dracut.conf.d/51-mageia-resume.conf`
    with the rest of `/etc`. Holding `initrd-desktop.img` byte for byte
    would need an explicit rule that wins over :251; not proposed.
  - Unit tests go in judge-test.py, as at :1846 for solus.
- **The restored disk boots alone** under `--uefi --no-secure-boot`, on a
  fresh copy of `vms/mageia10/uefi-vars.fd` (ht1.sh:354-380), whose Mageia
  entry finds the restored ESP by its partition GUID (M5: load keeps it,
  and ht1's `GV_ENTRY` sees the entry). load's own
  efibootmgr entry is written in the rescuer's store; the plan shows it,
  and bs1-qemu and BackShot1 prove it. BootCurrent must be
  `\EFI\mageia\grubx64.efi`, and the running initrd must be the remade
  `initrd-K.img`: its mtime is after the load, and `lsinitrd` shows its
  modules.
- **`--reformat` variant: none.** `bko-holt` refuses both: `reformat-ext4` as /
  is ext4 already, `reformat-xfs` as GRUB reads /boot from / ("What M5
  found"; "Left for the Mac", 3).
- Rows in `ram-sizes.tsv` (:113 shape) and in `estimates.tsv`'s holt rows
  (as at :144).

**Test2** (in the batched registration pass):

- **The golden plan:** `holt/tests/corpus/mageia10/` (`src.json`,
  `plan.json`, `plan.txt`) and an `index.tsv` row (as at :77, result
  `dump`), from `bko-holt dump` of the live guest under `vm-run --snapshot`,
  as pikaos4, leap16 and solus49 were made. The procedure is
  holt/tests/corpus/README.md:1018-1055:
  - the guest is a HoltTest2 source first;
  - `collect-dumps.sh --sources`;
  - `corpus_build` twice, with the same sha256s;
  - `--scan` with 0 findings, then `leakscan.py` on the Mac;
  - merge the `index.tsv` row, then `report` (only mageia10
    `"new":true`), then `bless`.

  The plan must show `grub2-install --target=x86_64-efi
  --efi-directory=/boot/EFI --bootloader-id=mageia --no-nvram`,
  `DRACUT_EACH_KERNEL` (whose `dracut --force --kver K` writes
  `/boot/initrd-K.img` on Mageia), `grub2-mkconfig` and an efibootmgr
  entry, and **no `initramfs-` name**; the src.json shows `initrd_bytes` set
  and no "desktop" kernel. A `mageia()` scenario in
  holt/src/scenarios.rs (as `solus()` at :12709) covers UEFI, BIOS on MBR,
  and the vmlinuz-desktop symlink.
- **Registrations:**
  - `holt/spec.json`: `{"kind": "linux", "firmware": "uefi"}`, and the
    `-luks` entry with `testvm/console-boot.py` in its harness (as at :153);
  - `guest/spec.json` (as at :2155): pm `urpmi`; harness `make-mageia.sh`,
    `mageia/**`, `in-guest.sh#Linux.common`, `in-guest.sh#Linux.urpmi`,
    `compare/boot-state.sh` and `new-guest.sh`; `"judge":
    ["entry:testvm/test2/guest/known-lines.json#urpmi"]`; checks `S-mga`,
    `L-grub`, `K-mga`, `B-lin`, `M-lin` and fw uefi;
  - `estimates.tsv`;
  - the source and guest counts: `t2lib/plan.py:2935-2936` (88),
    `tests/test_plan.py:32` (`N_HOLT = 103`) and :1698,
    `tests/test_holt.py:709` (93), and the README's "88 sources"
    (testvm/test2/README.md:24, 190, 524);
  - `tests/fixtures/p2/world.py` (:36-76): `GUESTS`, `UEFI`, `PM` with a
    new `urpmi` key, `NEW_GUESTS` (:48, or a `|=` addition as at :69, as
    leap16 and solus49 got) with mageia10 (and `-luks`), and `urpmi` in
    `LINUX_PMS` (:76);
  - the p2 goldens, re-blessed with only Mageia's lines.
- **GuestTest2's new rules**, in two places: the judge in
  `t2lib/guest_judge.py`, and the collector arms in
  `testvm/test2/guest/check-image.sh`, which gathers each rule's data per
  rule (S-* at :16-44, e.g. `has_rule S-eopkg`; K-* at :253-300, e.g.
  K-pika's vmlinuz/booster pairs). `s_dnf` knows only Fedora's and Rocky's
  repo files (guest_judge.py:330-348; check-image.sh:17).
  - **`S-mga`:** the collector emits `/etc/urpmi/urpmi.cfg` and
    `/etc/yum.repos.d/mageia*.repo`. The judge wants online Core Release
    and Core Updates media in urpmi.cfg from a Mageia mirror (not the DVD),
    and the dnf repo files agreeing: core release and core updates enabled,
    known by their URLs (F17: the sections are `[mageia-x86_64]` and
    `[updates-x86_64]`), and a repo file
    whenever dnf is installed. It goes in `SOURCE_RULES`
    (guest_judge.py:623-626).
  - **`K-mga`:** the collector lists `/boot/vmlinuz-K` without the flavour
    symlinks (skip `-L`, e.g. `vmlinuz-desktop`) and tests `-e
    /boot/initrd-K.img`, printing `K no-initrd` as K-pika does. The judge:
    `KERNELS_MAX` 2 after vm-update's pruning (guest_judge.py:28-31); the
    running kernel is the newest installed; every `vmlinuz-K` has its
    `initrd-K.img`; the `initrd.img` and `vmlinuz` symlinks point at the
    newest.
  - `known-lines.json`'s `urpmi` lines come from M2's install and `--try`
    logs.

Done when two corpus builds have the same sha256s, the leak scans are 0 on the
hosts and the Mac, no other plan changes, and Test2's own tests pass. The
shared count lines, `classes.json`, the README rows, `world.py` and the
goldens are touched by other sessions: re-read main before each hunk.

**Corpus caution.** A Mageia `ID_LIKE` must never become a branch anywhere
(holt or testvm), since it names `fedora`. The SUPPORTED tests pin that.

## BackShot1 on the A100

The A100 is BackShot1's testbed `a100` (testvm/realworld/backshot1/a100.conf;
reached as `a100.local`, so avahi must publish). **Secure Boot
must be off in its firmware** for Mageia. That is the person's step; it is
put back afterwards for the other BackShot1All rows that need it.

**bs1-adopt** (testvm/realworld/backshot1/bs1-adopt):

- **Init, sleep, services: work.** PID 1 is systemd (:139-153), the
  logind sleep drop-in applies (:65-87), and `start_service ssh sshd`
  finds `sshd.service` (:921).
- **Packages: a gap.** `pkg_install` (:159-193) has no Mageia column. The
  Fedora names it would pass (openssh-server, python3, util-linux and
  avahi: :648, :661, :663, :707) probably exist unchanged on Mageia (core
  has all four). The real risk is whether a `dnf` command exists (*Check*:
  dnf5 may install only `dnf5`) and has online repos; without one, Mageia
  falls to "no package manager I know" (:191). nss-mdns isn't at stake:
  only Slackware's column lists it (:707); Mageia's is `lib64nss-mdns2`
  (core.txt), not needed for adopt. The fix:
  - a 12th MAGEIA column, and `elif [[ $distro == mageia ]]; then urpmi_add
    ${12}` before the apt and dnf arms, as for Solus (:177);
  - `urpmi_add` runs `urpmi --auto "$@" || { urpmi.update -a && urpmi
    --auto "$@"; }`;
  - names at the call sites (:648, :661, :663, :707): `openssh-server`,
    `python3`, `util-linux`, `avahi`;
  - **efibootmgr separately:** it isn't a pkg_install column but a `case
    $distro` with no default (:674-680), so Mageia needs its own `mageia)
    urpmi_add efibootmgr ;;` arm;
  - first, a check that urpmi has an online medium (`urpmq --list-media
    active`). A DVD install made offline has only the DVD, and adopt then
    stops and names `urpmi.addmedia --distrib --mirrorlist`.
- **Firewall: a gap.** `open_firewall` knows firewalld and ufw only
  (:748-761). A shorewall arm is needed: when `shorewall status` succeeds,
  adopt writes its own rules file (`# BackShot1`: ACCEPT net fw tcp 22 and
  udp 5353; the firewall zone is `fw`), INCLUDEs it from
  `/etc/shorewall/rules`, then runs `shorewall check && shorewall restart`,
  and the same for shorewall6.
  - drakx-net writes `zones`, `interfaces`, `policy` (`net all DROP info`,
    `all all REJECT`) and `rules.drakx` (0600, the ports). It writes `rules`
    only when it lacks `INCLUDE rules.drakx`, and then adds only that line;
    other lines are kept, and its interactive prompt defaults to keep
    (drakx-net shorewall.pm:149-226, 156-175). So adopt's INCLUDE survives
    drakfirewall; adopt must not write into `rules.drakx`.
  - `interfaces` names the NIC (`net enp1s0 detect`): see Risks.
  - On a firewalld install the existing arm already covers it.
- **Root login: works, but msec edits sshd_config.** `allow_root_key_login`
  (:688-703) adds `PermitRootLogin prohibit-password`, at the top of the
  main file or in a drop-in. msec's regex doesn't know `prohibit-password`
  (msec `plugins/network.py:76`), so at the next boot or hourly run it
  appends `PermitRootLogin without-password` to the main file (once).
  sshd's first match keeps adopt's value, but sshd_config differs from
  adopt's. Fix: on Mageia, adopt (and mageia-bootstrap) writes
  `PermitRootLogin without-password` in the main file, a value msec
  recognises and leaves alone (M2: OpenSSH 10.0 takes the alias;
  `sshd -T` prints `without-password`). The alternative is to accept the one-time append, but before the
  backup.
- **Hostname: settled (M2, M8).** `hostnamectl`'s name holds across
  reboots; adopt also rewrites a `HOSTNAME=` line in
  `/etc/sysconfig/network` if one is there (What M8 built).

**LUKS: family S** (bs1-luks; [[bs1-luks-unattended]]). `lk_generator`
gives `dracut` (bs1-luks:207-222), and `lk_dracut_systemd` gives S
(:1389-1397) if the initrd has systemd (M2: it has **not**; Mageia omits dracut's systemd module, What M2 found; M8 keeps family S for the bootstrap's install with a dracut drop-in: What M8 built). That means a
crypttab key field `/backshot1/keys/disk-passphrase:LABEL=mybig512` with
`keyfile-timeout=30s`, and the drop-in `/etc/dracut.conf.d/90-backshot1.conf`
(:1727-1733). Gaps:

- **`lk_current_image`** (:318-332) knows `initramfs-K.img`,
  `initrd.img-K` and `initrd-K`, but **not `/boot/initrd-K.img`**. Add it at
  :327. Without it, the systemd test falls back to a guess (:478-483).
- **`lk_remake`'s dracut loop works** (:250-255): its plain `dracut --force
  --kver K` writes `/boot/initrd-K.img` on Mageia (dracut
  `usr/bin/dracut:1241-1268`). No Gentoo-style arm.
- **GRUB on a plain /boot:** DrakX warns without one (a `cdie`,
  fsedit.pm:472-475), and both BackShot1 layouts have one, so
  `lk_grub_luks` (:1047-1056) keeps the install hands-free.
- **The command line:** if drakboot writes `rd.luks.options=` or
  `rd.luks.key=`, the install becomes family A (:1430-1447). *Check*.
- **Generic (not host-only) dracut:** then crypttab isn't in the image, and
  adopt's `install_items` path adds it (:1638-1670).
- **Typed passphrases** use the vconsole keymap that dracut includes.
  Keep the A100's install on a US layout, or type the passphrase in the
  installed layout.
- **Phase 1's cross-check** of the generator against the dump's
  `boot.initramfs.generator` (bs1-backup's `unlock_check`, :124-134) needs the dump to say
  `dracut`, which it does.

**bs1-manifest.** Most of the churn is covered already:

- `var/lib/*`, `var/cache/*` and `var/log/*` are expected (:87);
- so are `boot/initrd-*` and `boot/grub2/*` (:71), and `boot/EFI/*` (:154,
  the ESP as a whole);
- `boot/vmlinuz-*` and `etc/ld.so.cache` are REMADE.

New entries only once a plain reboot of the restored system shows them, as
BigLinux and Zorin were done:

- `etc/issue` and `etc/issue.net` (mandriva-everytime): settled
  2026-12-01, both rewritten at every boot with the same bytes, so both are
  in `MAGEIA_REMADE` (b70769a8). `etc/resolv.conf` only if it was missing;
- `etc/ssh/sshd_config`, if msec's append (see adopt) happened after the
  backup;
- `etc/sysconfig/harddrake2/*`;
- msec's `/etc/security/msec/perms.conf` and `security.conf`: settled on
  the A100, rewritten with the same bytes at every boot, in `MAGEIA_REMADE`
  (0a4c39b4).

`package_list` (bs1-common:478-499 reaches `rpm -qa`), `failed_units` and
`hold_snapshotters` need no change. Mageia has no snapshotter; msec runs from
cron and mgaapplet writes only under `var/`. The bs1-all.md row's "Held
besides sleep" column reads "none (msec cron, dnf-makecache: var only)".

**The install, remotely from the rescue stick** (Decision 8). The
recommendation is `testvm/realworld/mageia-bootstrap.sh [--luks] [--detach]
SERIAL INPUTS_DIR KEYS_DIR HOSTNAME`, modelled on pika-bootstrap.sh:

- **Where it runs.** It loop-mounts the Mageia Live Xfce ISO and chroots
  into its squashfs `/loopbacks/distrib.sqfs` (What M1 found),
  overlaid on a tmpfs. Everything is mounted under a private
  `/run/bko-mageia` made `--make-private` (pika-bootstrap.sh:112-138), never
  on `/mnt` itself (the d9c9f0e lesson; slackware-bootstrap.sh:144-152). The
  disk is taken by serial only and refused if it is USB or mounted
  (pika-bootstrap.sh:92-110).
- **The layout** is DrakX's own: GPT, a 300 MB ESP at `/boot/EFI` and ext4
  `/` plus swap. With `--luks`, a plain ext4 `/boot` and a LUKS2 `/` made
  with `--key-file` from a copy in the chroot's `/run`. The passphrase gets
  pika's checks (no final newline, printable ASCII; :79-86, :140-149) and an
  EXIT trap, and is never on a command line or in a log.
- **The packages.** From inside the live chroot, Mageia's own urpmi:
  `urpmi.addmedia --urpmi-root T --distrib --mirrorlist`, then `urpmi --root
  T --auto basesystem kernel-desktop-latest grub2-efi dracut cryptsetup
  openssh-server avahi shorewall msec …`. GPG checks stay on, and the cache
  lives on the drive (`<drive>/backshot1/mageia/`, as void and slackware
  keep theirs).
- **The boot side,** in a chroot of the target:
  `dracut -f /boot/initrd-K.img K`, `grub2-install --target=x86_64-efi
  --efi-directory=/boot/EFI --bootloader-id=mageia` and `grub2-mkconfig -o
  /boot/grub2/grub.cfg`, and stale NVRAM entries deleted, as slackware's
  script does. It also writes what DrakX would: `/boot/grub2/install.sh`
  (plain `grub2-install`), `51-mageia-resume.conf` and `resume=` for the
  swap, so the source looks like a DrakX install.
- **Set at install time,** so that adopt over SSH works at once: the fixed
  host key, root's `authorized_keys` with root's password locked, sshd and
  avahi enabled, the shorewall rule (22/tcp **and 5353/udp**, so avahi is
  reachable) and `PermitRootLogin without-password` in the main
  sshd_config (msec's value). It prints
  `BKO-MAGEIA-INSTALL-OK`. `--detach` runs it under `setsid nohup` with
  state in `/run/bko-mageia/` (void-zbm-bootstrap.sh:128-161), since SSH
  drops have happened before ([[pikaos-luks-backshot1]]).
- **Inputs** are pinned by hash and their signatures checked on a farm host
  (README.md:618-640).

The fallback is a DrakX GUI install by the person and adopt at the console,
about an hour of their time, as Solus, Leap and Mint were done.

**Real DrakX, console-free (an alternative).** stage1 takes
`automatic=method:disk,disk:…,partition:…,directory:…` or
`method:http,network:dhcp,server:…,directory:…` (techinfos.txt:9-21, 31,
74-80); the updated `distrib/10/x86_64` tree on a mirror has
`install/stage2/mdkinst.sqfs`; and `kickstart=floppy` reads any USB key, so
mybig512 could hold the profile. Kexec-ing the DVD's `/boot/vmlinuz` and
`all.rdz` from the rescue stick would then install with DrakX itself over
SSH. But the stick has no kexec-tools (no hit under stick/), so that is a
stick change, out of scope here (Decision 8). The profile wouldn't keep a
LUKS passphrase (install/any.pm:948-953; fs/dmcrypt.pm:106-109), but
`/root/drakx/auto_inst.cfg.pl` keeps root's and the users' password hashes
(install/any.pm:970-974): the install would remove it, or adopt would.

**QEMU rehearsals, before the A100:**

- `bs1-qemu.py --nic-slot2` on `mageia10` (PASS 2026-12-01: NVMe was
  fine, so no `--virtio`; `--nic-slot2` because shorewall names the card:
  Rehearsed), and `--luks-typed --luks-off` on `mageia10-luks`
  (testvm/realworld/backshot1/bs1-qemu.py:44-57, 309-324).
- `mageia-bootstrap-qemu.sh [--luks]`, modelled on pika-bootstrap-qemu.sh.
  It boots the rescue image with a blank NVMe (serial BKOMGATEST), a USB
  drive holding the inputs and keys, and fresh OVMF vars without Secure
  Boot. Then it checks:
  - no mount left in any namespace and no loop device;
  - the disk boots alone from NVRAM to SSH, with `ID=mageia`, no failed
    unit and BootCurrent `\EFI\mageia\grubx64.efi`;
  - with `--luks`: the typed, drive and no-drive boots, and the passphrase
    in no process's cmdline or environ and in no file under `/etc`,
    `/root`, `/var/log` or `/boot`.

## Pieces to build (ordered, est.)

| # | Piece | Effort |
|---|---|---|
| M1 | Fetch the classic DVD (5.7 GB, 5.3 GiB), its `.sha512`, `.sha512.gpg` and the release key into Chopin's `/bkoscratch/rebuild-inputs/mageia10/` (Decision 9), and check them with `gpgv --output -`, the file name in the message, the pinned fingerprint and `sha512sum -c`. Read the ISO offline: stage2's `install/any.pm` and `steps.pm` for the auto_inst key names (package selection, `firewall_ports`, `enabled_media`); isolinux.cfg; what `isKeyUsb` tests; whether `/boot/grub2/updtrans` is made by grub2's %pre on every update (so whether install.sh really re-runs, Decision 11); `remove-old-kernels`' flags; the Live ISO's squashfs path. (Settled by the RPMs already: dracut's default name, 10_linux's order, no `grub-install`.) Write what M1 found here | 0.25 d |
| M2 | `make-mageia.sh` (kept `uefi-vars.fd`, the profile on a USB key), `mageia/auto_inst.cfg.pl.in` and the post-install script; build `mageia10` by `rebuild-on build` (`--reserve 16 4`, WEAR_TAG `build:mageia10`); `rebuild-one.sh` lines; `Linux.urpmi` and the pkgset.sh line; `vm-update --try`; publish from Chopin. Settle every guest *Check* (os-release, `/boot`'s names, `lsinitrd -m`, shorewall, msec's sshd_config append, the ESP's type and tree, **whether DrakX writes `EFI/BOOT/BOOTX64.EFI` anyway**, **an `EFI/mageia/grub.cfg` stub** and the prefix (UUID or partition), `grubenv` by bytes, the urpmi media, `/root/drakx`, the hostname) and write "What M2 found". Done when the guest boots alone under `--uefi --no-secure-boot --guest-vars uefi-vars.fd` and `--try` is ok | 1.0 d |
| M3 | bko-holt, by a High-effort subagent: <br>• the `SUPPORTED` row, its tests and the README;<br>• `kernels_json`'s flavour-symlink rule, then (or with it) the `initrd-{v}.img` lookup;<br>• the Mageia UEFI GRUB arm (`grub2-install --no-nvram`, the fallback refresh, the note), keyed on `os.id`;<br>• the BIOS `install.sh` handling of Decision 11;<br>• `grub2-efi` in `grub_efi_packages`;<br>• the `PACKAGES` names;<br>• `mageia` in `release_label`'s SYSTEMS;<br>• a `mageia()` scenario for UEFI, BIOS on MBR (with install.sh), and LUKS with a plain /boot.<br>Done when `cargo test` passes and no other golden moves | 0.75 d |
| M4 | SticTest1 `mageia10`: both archivers, on the hosts `pick-host` gives, 0 FAIL; registrations and counts | 0.35 d |
| M5 | HoltTest1 1Obscure for `mageia10`: `MAGEIA_KEPT` (OPENSUSE_KEPT-shaped) and the grubx64/BOOTX64 `_WRITTEN` rule with judge tests, the restored disk alone on the guest's NVRAM copy (BootCurrent, the remade initrd), optionally a `reformat-ext4` or `reformat-xfs` run (then `test_plan.py:32` and :1700), RAM peaks into `ram-sizes.tsv`, the GuestTest1 grade | 0.5 d |
| M6 | Test2: the golden plan from a live dump; `classes.json`, the specs, estimates, counts, `world.py` (`GUESTS`, `UEFI`, `PM`, `NEW_GUESTS`, `LINUX_PMS`); `S-mga` and `K-mga` in guest_judge.py **and their collector arms in check-image.sh**; the leak scan's GENERIC_HOSTS *Check*; `known-lines.json`; the p2 goldens re-blessed with Mageia's lines only | 0.55 d |
| M7 | `mageia10-luks` (Decision 4): its build path, SticTest1 entry, HoltTest1 with `console-boot.py` (runs first), golden plan and registrations | 0.75 d |
| M8 | BackShot1 plumbing: `bs1-adopt` (MAGEIA column, `urpmi_add`, the `mageia)` efibootmgr arm, the media check, the shorewall arm, `PermitRootLogin without-password`, hostname if M2 shows it needed); `bs1-luks` (`initrd-K.img` in `lk_current_image`); `mageia-bootstrap.sh` and `-qemu.sh`; rehearsals with `bs1-qemu.py` on both guests and the bootstrap in QEMU, plain and `--luks` | 0.95 d |
| M9 | BackShot1 on the A100: Secure Boot off (the person), the remote install with `--luks`, adopt (family S), the run, `bs1-manifest` entries from the restored reboot, Secure Boot back on | 0.5 d + ~1 h of the user's time |
| M10 | Docs: holt/README.md's list, `osrel.rs`'s comment, HoltTest1's 1Obscure row and HoltTest1All, SticTest1's and Test2's READMEs, `layload.md`'s boot stage (the Mageia arms), BackShot1's README section "Mageia: DrakX, msec and shorewall" and the bs1-all.md row; memory (a mageia-support note) | 0.1 d |
| | *≈ 5.2 d without M9, ≈ 5.7 d with it; ≈ 4.45 d without M7* | |

Each piece is committed on main when its tests pass and the user says to
commit ([[work-on-main]]). Nothing is pushed until the user says so.

**Costs** (est.):

- **Downloads:** 5.7 GB (5.3 GiB) for the DVD, plus about 4.6 GB for the
  Live Xfce ISO (only for M8's bootstrap).
- **Builds:** 30-45 min each (DrakX installs from the DVD, about 1,500
  packages for a desktop).
- **Disk:** the qcow2 is ~8-10 GiB per cache host.
- **Queue time:** M4 and M5 about 1 h per host.
- **The user's time:** only the OKs, until M9.

## Risks

- **DrakX headless.** Serial-only stage 1 and stage 2 under `text` are a
  *Check*. If DrakX won't run without a screen, M2 falls to the Live ISO
  `install.sh` path (est. +0.5 d), which reproduces DrakX's layout rather
  than running DrakX.
- **The shorewall trap.** An auto_install at `security => 1` without
  `firewall_ports` gives a guest that boots fine and refuses SSH. The trap
  fires only at level 1 or higher (install/steps.pm:818); a string
  `'standard'` would dodge it by turning msec off, which is worse. M2's
  build waits for BACKOTTER-INSTALL-OK on serial and then checks SSH, so the
  failure is named rather than timed out.
- **The NVRAM trap.** The guest has no fallback loader, so any boot on a
  fresh variable store finds nothing. `--guest-vars uefi-vars.fd` covers
  vm-run; a harness path that brings its own fresh store (BackShot2's
  shared store, not in scope) would need the entry made first.
- **dracut's default name (settled).** Mageia's dracut writes
  `/boot/initrd-K.img` by default, so load's and bs1-luks's plain loops
  remake the right file. What remains: lsinitrd prefers an
  `initramfs-K.img` if one ever appears beside it, and a future dracut
  update could drop Mageia's patch. HoltTest1 checks which file booted, so
  either would show.
- **harddrake and shorewall on new hardware.** A restore to other hardware
  may reconfigure X, KMS and the kernel command line at its first boot, and
  show 25 s dialogs. And shorewall's `interfaces` names the source's NIC
  (`net enp1s0 detect`, drakx-net shorewall.pm): a NIC with another name is
  in no zone, so SSH is blocked (settled 2026-12-01: Rehearsed). bko-holt doesn't change
  either, since that is Mageia's own behaviour ([[restore-fidelity-first]]);
  load's plan notes both. BackShot1 restores onto the same A100, so it
  should find nothing.
- **GRUB updates after a restore.** On BIOS, grub2-common re-runs
  `/boot/grub2/install.sh`, which names the source's disk (Decision 11).
- **msec.** It reports file modes (`CHECK_PERMS_ENFORCE=no` at "standard")
  and re-applies its settings hourly. It appends `PermitRootLogin
  without-password` to sshd_config when none of its known values is there,
  so adopt writes that value itself; any other file it rewrites gains a
  manifest entry. A system at the "secure" level isn't covered by any
  guest.
- **urpmi and dnf on one rpmdb.** `dnf-makecache.timer` is known to crash
  urpmi during release upgrades (mga#25072). vm-update uses urpmi alone; a
  9-to-10 style release upgrade isn't in scope.
- **Mageia 11.** When it comes (est. 2027-28), the row is by major, so 11 is
  refused until a guest shows it. Mageia 10 stays supported until three
  months after 11.

## Out of scope

- Mageia 9: EOL, no guest. It is refused with the usual message.
- i686, aarch64 and armv7hl.
- BIOS guests: BIOS on MBR is covered by a scenario only, and BIOS on GPT
  with BIOS_GRUB not at all (Decision 10).
- rEFInd as Mageia's loader (an installer option). Load's rEFInd arm from
  PikaOS may already keep it, untested.
- btrfs, xfs and LVM roots (generic code, no Mageia guest).
- msec's "secure" level. Legacy loop-AES `encrypted` mount options, which
  DrakX still offers for non-system mounts (fs/format.pm:197, 253).
- Live-ISO installs as a separate guest: draklive-install gives DrakX's
  layout.
- Running `bootloader-config` or `installkernel` in load.
- BackShot2 cases on Mageia; changes to the rescue image or the stick.

## Decisions for the user

1. **Which release:** Mageia 10 only, with guests `mageia10*` and a
   `SUPPORTED` row for 10 (recommended: 9 is EOL since 2026-09-30, and its
   frozen repositories would fail vm-update and GuestTest2); or also accept
   9 without a guest (untested); or `mageia9` guests (not recommended).
2. **How the guest is built:**
   - DrakX's own auto_install from the classic DVD, with the profile on a
     floppy image and the serial console (recommended: the real installer,
     as Rocky's kickstart and Leap's Agama are);
   - or the Live ISO's `install.sh`, make-solus style (+0.5 d, drift from
     DrakX);
   - or a dnf/urpmi `--installroot` bootstrap from another system (not
     the installer; not recommended).
3. **vm-update's tool:** a new `Linux.urpmi` section, chosen by `ID=mageia`,
   that prunes kernels beyond two with Mageia's own `remove-old-kernels`
   (recommended: urpmi is Mageia's primary tool and what mgaapplet runs);
   or the existing `Linux.dnf` arm, since
   dnf5 is installed (less code, but not what Mageia's users run, and
   `s_dnf` still needs a Mageia branch).
4. **`mageia10-luks`:** yes, built by install.sh's LUKS path shared with
   `mageia-bootstrap.sh`, since the auto_install profile can't carry a LUKS
   key (install/any.pm:948-953), unless M1 finds another key that does
   (recommended: it is BackShot1 family S's rehearsal guest, and LUKS2 with
   a plain /boot is how DrakX encrypts without a warning; est. +0.75 d); or
   LVM-on-LUKS with /boot outside, the release notes' layout (*Check*
   diskdrake); or later; or not at all.
5. **The UEFI boot stage:**
   - a Mageia arm that runs `grub2-install --target=x86_64-efi
     --efi-directory=<mounted_at> --bootloader-id=mageia --no-nvram` (and
     the fallback refresh), keyed on `os.id == mageia` (recommended:
     Mageia's GRUB isn't signed, so nothing is lost; it fixes the
     partition-number prefix and a `--reformat` of /boot, and moves no other
     golden);
   - or keep the restored grubx64.efi as Fedora's arm does, plus
     `bko-holt grub-prefix` (fewer commands; still wrong after a
     file-system change to /boot);
   - or key the arm on "no shim on the ESP" rather than on the ID (more
     general, but it could change Fedora or Leap plans with Secure Boot off).
6. **Dump's kernels (load's initramfs needs nothing new):**
   - a generic rule: a `vmlinuz-X` that is a symlink to another kernel's
     file isn't counted as a kernel, landed with or before an
     `initrd-{v}.img` lookup; load keeps `DRACUT_EACH_KERNEL`, which already
     writes `/boot/initrd-K.img` on Mageia (recommended: the symlink rule
     also fixes Slackware's "huge" in new dumps, the H4-04 class though not
     H4-04 itself; Leap's and Slackware's dumps already have `initrd_bytes:
     null` (corpus leap16/src.json:1251, slackware15/src.json:718) and no
     existing golden reads it);
   - or both keyed on `ID=mageia` only (narrower);
   - or `bootloader-config --action rebuild-initrds` in the chroot
     (Mageia's own tool, but it also edits boot entries, and it would lose
     the `--add-drivers`/resume carry-over that `DRACUT_EACH_KERNEL` has).
7. **HoltTest1's group:** **1Obscure** (recommended: no family it belongs
   to; Leap and Solus went there too); or **1F** beside Fedora and Rocky
   (rpm, but a different boot side; classes.json:41); or a new group.
8. **BackShot1's install on the A100:**
   - `mageia-bootstrap.sh` from the rescue stick over SSH, in a chroot of
     the Live ISO with Mageia's own urpmi, rehearsed in QEMU first
     (recommended: hands-free, repeatable for BackShot1All, and the same
     LUKS handling as pika-bootstrap.sh; est. inside M8);
   - or a DrakX GUI install by the person and adopt at the console (about
     an hour of the user's time per install, the real installer);
   - or real DrakX kexec'd from the stick over SSH (`automatic=method:http`
     or `method:disk`, the profile on mybig512): the real installer and
     console-free, but it needs kexec-tools on the stick, a stick change
     outside this spec, and the profile's password hashes removed after;
   - or a dnf `--installroot` from the stick (needs a stick image change;
     not recommended).
9. **The ISOs:** download the classic DVD (5.7 GB, 5.3 GiB) and, for M8,
   the Live Xfce ISO (~4.6 GB), with their sums and `.gpg`, verified with
   gpgv against the Mageia Release key
   B21076A0CBE4D93D66A9D08D835E41F4EDCA7A90 (as the download page prints
   it) and pinned in the scripts (recommended); or the user downloads and
   checks them. The netinstall isn't used: it has no `.gpg`.
10. **BIOS:** no BIOS guest, BIOS on MBR covered by a scenario only
    (recommended: load's BIOS path is Fedora's, already tested, and DrakX's
    MBR default needs nothing new beyond Decision 11); or a `mageia10-bios`
    guest (est. +0.5 d).
11. **BIOS `install.sh` after a restore:**
    - load rewrites the device in `/boot/grub2/install.sh` to the disk it
      ran `grub2-install --target=i386-pc` on, when the file names a
      `/dev/` path that differs, keyed on `os.id == mageia`, with a plan
      note; judge and bs1-manifest expect the change (recommended: the
      restored machine's next GRUB update then installs where it booted
      from, which is load's job, not a hardening);
    - or leave it and add a note, as the debconf `grub-pc/install_devices`
      note does (holt/src/load/commands.rs:6352-6359) (less code; the next
      GRUB update on renamed hardware writes to the wrong disk or fails);
    - either way only if M1 confirms the scriptlet re-runs it on updates.
