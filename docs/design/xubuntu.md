# Xubuntu 26.04.1 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/xubuntu-bootstrap.sh` installs Xubuntu 26.04.1
LTS ("Resolute Raccoon", release 20260826.1) on the A100 from the rescue
stick. It lays out the disk the way Xubuntu's own installer does when a
person picks "Erase disk" and "Use LVM and encryption" (Advanced features),
with Secure Boot off. The installer is the ubuntu-desktop-bootstrap snap,
revision 589: a Flutter UI over subiquity, which drives curtin
24.0.0-193-g67962f8bb. The script replays subiquity's and curtin's steps one
by one, as their Python code in the snap does them, with the live system's
own tools. The result is a stock installer-made system for BackShot1;
bs1-adopt adds family S's unlock afterwards. `xubuntu-bootstrap-qemu.sh`
rehearses the install and BackShot1's adopt and unlock boots in QEMU. Unit
tests are in `testvm/test2/tests/test_xubuntu_bootstrap.py`.

**Status (2026-12-12): the QEMU rehearsal passes (run 2, Cinqcent, all
four boots, UNLOCK=drive); no run on the A100 yet.** The work is on branch
`os/xubuntu` (docs/os-branches.md). Unit tests: 64, green; `bash -n` and
shellcheck 0.10.0 clean. See "Rehearsal" below for the runs.

The script follows `kubuntu-bootstrap.sh` (docs/design/kubuntu.md) and keeps
its disk-serial checks, its KEYS_DIR contract and its BackShot1 additions.
The live root is mounted as in `lubuntu-bootstrap.sh` (the same three
squashfs layers), and BackShot1's unlock is family S, dracut, as for Lubuntu
(docs/design/lubuntu.md).

## What was verified from the ISO

ISO: `xubuntu-26.04.1-desktop-amd64.iso`, 5186390016 bytes, sha256
`0cd5160f72ae6b7a26be7a29248b60cbd579b9e6aa8fbd274e95264da0ade43d`, in
`/bkoscratch/rebuild-inputs/xubuntu2604/` on Cinqcent. The pin matches the
`SHA256SUMS` beside it. That file's `SHA256SUMS.gpg` is signed by key
843938DF228D22F7B3742BC0D94AA3F0EFE21092; the signature was not verified in
this work (Cinqcent has no copy of the public key). The script checks the
sha256 and `.disk/info`.

These were read (bsdtar and unsquashfs on Cinqcent, nothing booted or run):

- `casper/install-sources.yaml`: the default source is `xubuntu-desktop`,
  `minimal.standard.squashfs`, which curtin stacks on `minimal.squashfs`;
  `kernel: default: linux-generic`. `boot/grub/grub.cfg`: `linux
  /casper/vmlinuz  --- quiet splash`.
- The snap (`var/lib/snapd/seed/snaps/ubuntu-desktop-bootstrap_589.snap` in
  the live layer): subiquity's server (storage guided LVM_LUKS, sizes, boot
  plan, apt, install and postinstall, the models' files, shutdown's log copy),
  its `etc/subiquity/postinst.d` hooks and curtin (block_meta and
  block_meta_v2, mkfs, swap, curthooks, install_grub, distro, extract).
- The images: `/etc/default/grub`, dracut 110 (`dracut.sh` and its
  configuration), `/usr/sbin/update-initramfs` (dracut's wrapper),
  `/usr/lib/grub/grub-multi-install`, cloud-init's `cloud.cfg` and `cc_ssh`,
  `/etc/group`, the apt sources, `os-release` (NAME="Ubuntu"), the live
  layer's `whitelabel.yaml` (`flavor: xubuntu`).

Two points of the first reading were wrong and are corrected here:

- **The installed system's initrd is host-only.** Nothing in the image sets
  `hostonly`, and dracut.sh then defaults to host-only (it is generic only
  with `hostonly="no"`; the `hostonly/` and `generic/` conf sub-directories
  are read only with `--add-confdir`). So dracut also writes the host-only
  command line (`rd.luks.uuid=`, `rd.lvm.lv=`) and 70crypt copies crypttab
  into the initrd: systemd-cryptsetup in the initrd opens the volume as
  crypttab's `dm_crypt-0`.
- **The running kernel.** The installer's chroot runs under the live
  kernel (casper/vmlinuz, 7.0.0-30-generic), the script's under the rescue's.
  apt and unattended-upgrades keep the booted kernel's packages from
  auto-removal, so the script hands them that protection for the live kernel
  through `APT_CONFIG` (see curthooks). Other `uname -r` readers
  (ubuntu-drivers' warning, postinst messages) see the rescue's kernel.
- **`/usr/sbin/update-initramfs` exists** (dracut's wrapper). curtin diverts
  it at the start of curthooks (`dpkg-divert --add --rename --divert
  ...curtin-disabled`, then `#!/bin/true`), puts it back at "final kernel
  configuration" and then runs `dpkg-reconfigure` on each installed kernel,
  whose postinst.d hooks run dracut and update-grub.

## The disk and the installed system

UEFI, GPT, subiquity's scale factors (uefi 538..1075 MiB prio 538, bootfs
1792..2048 MiB prio 1024, rootfs 900 MiB.. prio 10000). On any disk over
about 23 GiB both small partitions take their maxima:

| part | where, size | what |
| --- | --- | --- |
| p1 | at 1 MiB, 1075 MiB, type C12A7328-... | `mkfs.vfat -I -F 32`, /boot/efi |
| p2 | at 1076 MiB, 2048 MiB, no type (sfdisk's Linux filesystem) | `mkfs.ext4 -F -U <uuid4>`, /boot |
| p3 | at 3124 MiB, to 1 MiB before the end | LUKS (`cryptsetup luksFormat` with no options: the live cryptsetup 2.8.4's defaults), opened as `dm_crypt-0` |

No partition names and no file system labels. On `dm_crypt-0` the VG
`ubuntu-vg` (`vgcreate --force --zero=y --yes`), with the LV `ubuntu-lv`
(`lvcreate --zero=y --wipesignatures=y --yes --size <N>B`), ext4 at /. The
mapping name is curtin's action id: subiquity gives it none. curtin's sfdisk
script, VG size (the volume less 16 MiB of LUKS header and 1 MiB, aligned
down to 4 MiB extents) and mkfs flags (`-b`/`-S` only with sectors over 512)
are the script's functions, tested to the byte. The script refuses a disk
under 25 GiB.

- **Swap**: no swap volume. curtin's `/swap.img` on /, by its
  `suggested_swapsize` (8 GiB of RAM: 4 GiB), made with its `rm -f; umask
  0066; truncate; chattr +C; fallocate; mkswap` line.
- **fstab**: curtin's header; for /, /boot and /boot/efi, in that order, the
  "# PATH was on DEV during curtin installation" comment and `SPEC PATH TYPE
  defaults 0 1`, SPEC the `/dev/disk/by-id/dm-uuid-LVM-...` link for the LV
  and `/dev/disk/by-uuid/...` for the partitions; then `/swap.img	none	swap
  sw	0	0`, tab-separated.
- **crypttab**: `dm_crypt-0 UUID=<UUID> none luks`, mode 644.
- **apt** (the network is up): the image's `cdrom.sources` (the ISO's pool on
  /cdrom) and `ubuntu.sources` (the archive) both in use; `sources.list` moved
  to `sources.list.d/original.list` and the lists fetched anew; at the end
  sources.list back, `apt-get update`, `cdrom.sources` deleted. curtin's
  apt-config (subiquity's mirror model has `preserve_sources_list: false`)
  also writes `/etc/cloud/cloud.cfg.d/curtin-preserve-sources.cfg`
  (`apt:` / `  preserve_sources_list: true`, mode 644), because cloud-init is
  in the target: without it cloud-init's first boot (apt_configure) would
  rewrite `ubuntu.sources` from its own template. The script writes it.
- **setup_target and OEM** (before curthooks): the keyboard controller's
  `setupcon --save-only` in the target (the cached console keymap from
  `/etc/default/keyboard`); then, OEM listing being on for the desktop
  variant, `ubuntu-drivers list-oem` in the target. The installer would
  install each OEM metapackage it names (with its own apt source, then
  `apt-get update` of that source and a second install) and, when one asks
  for the OEM kernel (`Ubuntu-Oem-Kernel-Flavour`), `linux-oem-26.04` in place
  of linux-generic with the image's kernels on the remove list. The script
  does not replay that path: it stops ("this machine takes OEM
  metapackages") when the list is not empty. `ubuntu-drivers` runs under the
  rescue stick's kernel, not the live session's (it reads only the running
  kernel's version, for a warning).
- **curthooks**: update-initramfs diverted; cryptsetup, lvm2, efibootmgr,
  grub-efi-amd64, grub-efi-amd64-signed and shim-signed installed (apt
  removes grub-pc, which conflicts); `apt-get install linux-generic`, and if
  that brought a newer kernel from the archive, the image's kernels purged.
  Verified in the snap's code: subiquity's `models/kernel.py` `render()`
  gives curtin `kernel: {package: linux-generic, remove: existing}` (a list
  only on the OEM path, `server/controllers/install.py`); curtin's
  `commands/curthooks.py` `install_kernel` wraps the install in
  `distro.ensure_one_kernel` (`distro.py`), which lists the `ii` packages
  providing `linux-image` before and after and, if the set grew, calls
  `purge_packages(before)`: `run_apt_command("autopurge",
  assume_downloaded=True)`, that is `eatmydata apt-get --quiet --assume-yes
  --option=Dpkg::options::=--force-unsafe-io
  --option=Dpkg::Options::=--force-confold autopurge
  linux-image-7.0.0-30-generic` (eatmydata because the target has it), no
  `apt-get update` first, the environment subiquity's plus
  `DEBIAN_FRONTEND=noninteractive`, in `util.ChrootableTarget`, which binds
  /dev with a plain `mount --bind` (no /dev/pts, hence apt's "E: Can not
  write log (Is /dev/pts mounted?)" there too). apt's resolver then installs
  `linux-image-unsigned-7.0.0-30-generic` in place of the purged signed
  image, the other half of `linux-main-modules-zfs-7.0.0-30-generic`'s
  `Depends: linux-image-7.0.0-30-generic |
  linux-image-unsigned-7.0.0-30-generic` (dpkg warns "removing anyway"
  first); `purge` and `remove` plan the same. So the old kernel stays,
  unsigned, with its modules, zfs modules, headers and tools, and
  `dpkg-reconfigure` makes its initrd. Checked on 2026-12-12 in two chroots
  of the ISO's minimal and minimal.standard layers after `apt-get install
  linux-generic` (7.0.0-48): curtin's command and the script's left the same
  `dpkg -l 'linux-*7.0.0-30*'` (signed image `un`, the unsigned one, modules,
  zfs, headers and tools `ii`), also with `uname -r` faked to the live
  kernel. The installer runs all this under the live kernel (7.0.0-30), which
  apt (libapt's `GetProtectedKernelsFilter`) and unattended-upgrades keep as
  the booted one; under the rescue's kernel the 7.0.0-30 packages were
  auto-removable after the purge, and the installer's unattended-upgrades run
  removed them (rehearsal 1: `linux-image-unsigned-7.0.0-30-generic` left
  in `rc`, no 7.0.0-30 in /boot). So every apt in the target reads
  `APT_CONFIG=/run/bko-live-kernel.conf` (the target's /run, a tmpfs),
  `APT::NeverAutoRemove` entries `^PATTERN-7\.0\.0-30-generic$` for each
  `APT::VersionedKernelPackages` pattern, the regex libapt adds for a booted
  kernel; with it nothing is auto-removable, as under the live kernel. The
  rehearsal checks that state on the installed system; the swap file; curtin's write_files (the
  machine-id 0444, `/etc/default/keyboard` us/pc105, netplan's
  `00-installer-config.yaml` and cloud-init's networking-off file, both 0600);
  fstab; crypttab; update-initramfs back and `dpkg-reconfigure` of each
  kernel. The script then checks each initrd: dracut's systemd and lvm
  modules, and crypttab's `dm_crypt-0` line in its `etc/crypttab`.
- **GRUB**: `GRUB_CMDLINE_LINUX_DEFAULT` replaced by curtin's carry-over of
  the live command line after ` --- ` (from the ISO's grub.cfg: `quiet
  splash`, the image's own value); `dpkg-reconfigure grub-efi-amd64`,
  `update-grub`, `/usr/lib/grub/grub-multi-install` with no arguments (it
  takes /boot/efi as its ESP), `efibootmgr -v`. The script checks
  `EFI/ubuntu/shimx64.efi` and `grubx64.efi` and an NVRAM entry for the shim
  on this ESP. /boot is not encrypted, so no GRUB cryptodisk.
- **Postinstall**: the user `tester` (`useradd --comment --shell /bin/bash
  --groups adm,cdrom,dip,lpadmin,lxd,plugdev,sudo,users --create-home`: the
  installer's list as the target has it; `chpasswd --encrypted` with a
  SHA-512 hash); the language packs `check-language-support -l en_US` names
  (subiquity's locale model passes the locale up to its `.`: the country
  stays, so not every English country's packages);
  cloud-init's files (99-installer.cfg with the datasource None: growpart off,
  no resize, the user unlocked, locale en_US.UTF-8, time zone Europe/Paris,
  cloud-init disabled after the first boot; 20-disable-cc-dpkg-grub.cfg,
  ds-identify.cfg, clean.d/99-installer), `/etc/hostname`, `/etc/hosts`;
  unattended-upgrades' security run with the installer's temporary
  configuration; apt put back; the late hook's `update-grub`. The locale and
  time zone are cloud-init's work at the first boot, as after the installer.
- **BackShot1's additions**: openssh-server from the archive (avahi-daemon is
  in the image), root by key only (`sshd_config.d/10-backshot1.conf`), the
  fixed host key, both units enabled, and
  `/etc/cloud/cloud.cfg.d/90-backshot1.cfg` with `ssh_deletekeys: false`:
  cloud-init's ssh module would otherwise delete every host key at the first
  boot (cc_ssh's default) and the fixed key with them.
- The passphrase is read only by cryptsetup from KEYS_DIR on its stdin, and
  the script checks it is in no file of the new /etc, /root, /boot or
  /var/log. A random password for tester is in `/root/tester-password`
  (mode 600); root stays locked. The script ends with
  `BKO-XUBUNTU-INSTALL-OK`.

## Where the script is not the installer

- **The live session.** The ISO is not booted: its three squashfs layers
  (minimal, minimal.standard, minimal.standard.live) are mounted under a tmpfs
  overlay on the rescue stick and chrooted into; sfdisk, mkfs, cryptsetup,
  lvm, rsync and mkswap run there, as in the live session. The target is at
  the live root's /target.
- **The apt-configured source.** subiquity configures apt in an overlay of
  the source and curtin rsyncs that overlay; the script rsyncs the plain
  source (`rsync -aXHAS --one-file-system`, as curtin runs it) and then makes
  the same apt changes in the target. The files that end up on disk are the
  same.
- **The mirror** (UNVERIFIED). curtin's apt-config regenerates
  `ubuntu.sources` from subiquity's mirror model (a country mirror when geoip
  answers). The script keeps the image's `ubuntu.sources`
  (archive.ubuntu.com and security.ubuntu.com).
- **The LV size** (UNVERIFIED). The root LV takes the whole VG (`SIZING=all`).
  subiquity's own default is SCALED (100 GiB on a disk over about 200 GiB);
  the Flutter UI's compiled code has both strings and which one it sends was
  not readable. An attended install's
  `/var/log/installer/curtin-install/subiquity-partitioning.conf` would
  settle it; `lv_bytes scaled` is ready if it is SCALED.
- **No recovery key** (UNVERIFIED). curtin adds one only if the UI sends one;
  the UI's recovery-key pages may be for TPM installs only.
- **cryptsetup's defaults** (verified in the rehearsal). luksFormat runs
  with no options, as curtin does, so the live cryptsetup 2.8.4's
  compiled-in defaults apply: luksDump shows LUKS2, aes-xts-plain64,
  argon2id. The key comes on stdin (`--key-file=-`) instead of subiquity's
  temp file: the same bytes.
- **The wipe.** wipefs on each node, then the first 4 MiB and last 1 MiB
  zeroed, and the new partitions' first MiB; curtin's is
  `superblock-recursive`.
- **os-prober is off while building** (a grub.d drop-in, removed before the
  end), so the stick and the backup drive aren't listed in grub.cfg. The
  installer has it on (probe_additional_os).
- **The live session's own state.** `/etc/machine-id` is a fresh id (the
  installer copies the live session's). 10_copy_network_config and
  10_copy_bluetooth_config copy the live session's NetworkManager connections
  and Bluetooth pairings: the stick's are not the live session's, so none.
  10_override_desktop_settings works on a live user `ubuntu` (hard-coded; it
  exits unless `id ubuntu` succeeds), which Xubuntu's live session hasn't:
  the ISO's casper.conf leaves FLAVOUR unset, so casper names the live user
  after the first word of `.disk/info` ("Xubuntu" -> `xubuntu`), and no
  layer's `/etc/passwd` has an `ubuntu`. The hook is a no-op (checked against
  the ISO's initrd and the ubuntu-desktop-bootstrap snap's hook).
  `/var/log/installer`
  gets a note instead of the live session's logs (curtin's, subiquity's, the
  journal), mode 0770, group adm.
- **netplan** (UNVERIFIED). `00-installer-config.yaml` is written as the
  network model renders a desktop where NetworkManager owns every device:
  the comment line and `network:` with empty `ethernets:` (and `wifis:` when
  there is a Wi-Fi card) maps and `version: 2`.
- **The user.** subiquity takes the person's real name and password; the
  script uses `tester` for both name fields and a random password.
- **The fstab specs.** They are read from udev's links, as curtin's
  get_volume_spec does; where the rescue's udev rules make no such link, the
  script writes the name the link would have (`dm-uuid-` from the LV's
  `dm/uuid`, `by-uuid/` from blkid).
- **/cdrom** (UNVERIFIED). The installer's rmdir of /target/cdrom fails while
  it is mounted, so the empty directory is believed to stay; the script
  leaves it too.
- **OEM machines.** A machine for which `ubuntu-drivers list-oem` names a
  metapackage is refused (see setup_target and OEM above); the installer
  would install it and maybe the OEM kernel. Checked 2026-12-12 against the
  apt sources list-oem reads: the archive's resolute and resolute-updates
  indexes (all four components) have one `oem-*-meta`, `oem-qemu-meta`
  (`meta(dmi:*:pnUBUNTUQEMUTEST:*)`), and the ISO's pool has none. So the
  A100 (Lenovo IdeaCentre A100, F0J6006UFR, BIOS O6MKT0DA) matches nothing,
  as long as no new OEM metapackage reaches the archive: recheck the indexes
  just before the real run.
- **Online only.** The script refuses to run unless archive.ubuntu.com
  resolves: the installer's offline path (no updates, no language packs
  beyond the pool) is not replayed.
- **The bootloader id** (UNVERIFIED). `ubuntu`, from GRUB_DISTRIBUTOR (the
  image's os-release NAME). grub-multi-install also writes
  `EFI/BOOT/BOOTX64.EFI` (seen in the rehearsal's ESP listing); nothing
  depends on it.

## BackShot1's unlock: family S

The installed initrd is dracut's, with its systemd module, so bs1-luks takes
family S (generator dracut; bs1-luks checks dracut before update-initramfs,
which here is dracut's wrapper). `lk_early` finds `dm_crypt-0` under the
root LV. The AdoptFamilyS test (bash 4) runs bs1-luks's luks_adopt, a second
adopt and luks_off on a fake root with the installer's crypttab and gets:

- the record `family=S generator=dracut volumes=dm_crypt-0:<UUID>:S
  label=mybig512 path=/backshot1/keys/disk-passphrase fstype=xfs`;
- crypttab `dm_crypt-0	UUID=<UUID>	/backshot1/keys/disk-passphrase:LABEL=mybig512
  luks,keyfile-timeout=30s` (tab-separated, the installer's `luks` kept);
- the installer's crypttab kept in `/etc/backshot1/orig/` for --luks-off;
- `/etc/dracut.conf.d/90-backshot1.conf` with `filesystems+=" xfs "`;
  crypttab reaches the initrd through host-only, so no `install_items`;
- a second adopt changes and remakes nothing; luks_off restores the line.

GRUB's command line (`root=/dev/mapper/ubuntu--vg-ubuntu--lv ro quiet
splash`) has none of the `rd.luks.*` options that would override crypttab.
No change to bs1-luks or other existing code was needed.

## Rehearsal (QEMU, on a KVM host): PASS (2026-12-12)

```
xubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]     # PORT 2979 by default
```

A test image from `make-img.sh --test`, a 40 GiB NVMe disk (serial
BKOXUBTEST, host name xubtest), a fake mybig512 (USB, GPT, 12 GiB XFS), OVMF's
Secure Boot build with an empty store, 8 GiB of RAM, QEMU's user network
(the guest needs the Ubuntu archive). Four boots:

1. **rescue**: the drive staged over SSH, xubuntu-bootstrap.sh run; then
   nothing of the target mounted, no `dm_crypt-0` or `ubuntu-vg` mapping
   left, no loop device on the ISO or its layers, the NVRAM entry, the drive
   unmounts.
2. **xubuntu**: the disk boots from NVRAM, the passphrase typed blind, root's
   SSH answers with the fixed host key (cloud-init kept it); the layout above
   (partition starts and sizes, the LV the whole VG, the LUKS2 volume, no
   labels), fstab, `/swap.img` at 4 GiB, crypttab, the host-only initrd,
   GRUB's command line, the ESP, the packages, cloud-init run once
   (`boot-finished`, no error in `result.json`) and disabled (`cloud-init
   status` then says `status: disabled`, never `done`: the marker file
   decides), `curtin-preserve-sources.cfg`, the locale and time zone, the installer's files and modes, the user's
   groups, no passphrase in /etc, /root or /boot. Then BackShot1's scripts
   staged and bs1-adopt twice, with the checks of the section above on the
   guest.
3. **xubuntu-drive**: nothing typed; bs1-verify --unlock says UNLOCK=drive.
4. **xubuntu-nodrive**: the disk alone, the passphrase typed after
   keyfile-timeout's 30 s; bs1-verify --unlock says it was typed; no
   passphrase in /etc, /root, /var/log or /boot.

No farm guest builder exists for Xubuntu (none was asked for).

Runs 1 and 2 were on Cinqcent (Chopin's RAM disk was full that day), under
`cmp-run.sh --reserve 10 12` in /mnt/bko-ram, `DISK_DIR=/bkoscratch/xubuntu-wt`,
from a copy of `os/xubuntu` in `~/backotter-work/xubuntu-wt`, with the test
image `backotter-live-linux-dev.20261212.cf9c247-amd64.img`. Their logs and
fact files are kept in `~/backotter-work/xubuntu-wt/runs/run{1,2}/` there.

| run | commit | result |
| --- | --- | --- |
| 0 | 25848b09's code (b91b5ca4 records it) | Chopin, a scheduled run (the user approved it on 2026-12-11; the task was cancelled after it had run), test image 20261209.f5c0310: PASS, about 32 min. It ran the code from before b6aaa87d, so its install had the old-kernel removal that run 1 found; its checks didn't look for it |
| 1 | 25848b09 | PASS, 56 checks; about 28 min, the install 23 min (the root copy 250 s, the postinstall 14 min: language packs and unattended-upgrades). But the facts showed the image's 7.0.0-30 kernel packages gone: see below |
| 2 | b6aaa87d | PASS, 57 checks (the new old-kernel check included); about 26 min, the install 20.5 min. SSH 21 s after power-on with the drive, nothing typed; 72 s with the passphrase typed after keyfile-timeout |

Run 1's finding: `apt-get install linux-generic` brought 7.0.0-48, and
curtin's autopurge of 7.0.0-30's signed image installs
`linux-image-unsigned-7.0.0-30-generic` for the zfs modules' OR dependency,
as curtin does too (checked in chroots of the ISO's layers). But under the
rescue stick's kernel apt didn't count 7.0.0-30 as the booted kernel, so
unattended-upgrades later removed its packages; the installer, running under
7.0.0-30, keeps them. Fixed in b6aaa87d: every apt in the target reads
`APT_CONFIG=/run/bko-live-kernel.conf`, which marks the live kernel's
version as booted, and the xubuntu boot checks the old kernel's package
state and files in /boot.

Settled by the rehearsal: cryptsetup's defaults (LUKS2, aes-xts-plain64,
argon2id), `EFI/BOOT/BOOTX64.EFI` written, `ubuntu-drivers list-oem` names
nothing for a QEMU machine. Still open: the LV sizing policy, a recovery
key, the mirror, netplan's file, /cdrom (an attended install would settle
them).

## Real run on x13: PASS (2026-12-19)

BackShot1 on x13 (ThinkPad X13 Gen 1, internal disk serial 214532A60C34,
the user's OK to erase it for this run), Secure Boot off, from Bigfoot.
Run record: `~/backotter-work/backshot1-runs/214532A60C34/ubuntu-26.04-20261219-073928`
and the logs in `~/backotter-work/xubuntu-x13/`.

- **OEM check.** x13's DMI modalias is `pn20T3S40Q00` (ThinkPad X13 Gen 1).
  The archive's only OEM metapackage that day was `oem-qemu-meta`
  (`dmi:*:pnUBUNTUQEMUTEST:*`), so none matched; the bootstrap log says
  "OEM metapackages: none".
- **Install** (`backshot1 --on x13 bootstrap bs-xubuntu xubuntu-bootstrap.sh
  --erase-serial 214532A60C34 --input
  cinqcent:/bkoscratch/rebuild-inputs/xubuntu2604/xubuntu-26.04.1-desktop-amd64.iso
  --ok BKO-XUBUNTU-INSTALL-OK --limit 90 -- {SERIAL}
  {INPUT:xubuntu-26.04.1-desktop-amd64.iso} {KEYS} {HOST}`): PASS in 15 min
  plus the ISO's copy (208 s). LUKS2 argon2id aes-xts-plain64; the VG
  252765536256 B with 0 free, the LV 235.4G (the LV sizing: the whole VG,
  the user's choice 2026-12-19); kernels 7.0.0-48 and the unsigned
  7.0.0-30; NVRAM Boot0005 "Ubuntu".
- **First boot**: the passphrase typed once on the screen; running, no
  failed unit, cloud-init disabled. btrfs-progs installed (for the
  `--reformat /=btrfs` restore), and dracut remade the initrd.
- **Stage, adopt** (family S): crypttab became `dm_crypt-0
  UUID=e91244e2-… /backshot1/keys/disk-passphrase:LABEL=bs1-x13
  luks,keyfile-timeout=30s`, both initrds remade; a second adopt changed
  nothing; the restart unlocked from the drive in 56 s.
- **Backup** (phase1): 231,993 files, 14.6 GiB, data check OK.
- **Restores**, each followed by a boot unlocked from the drive and verify:

  | | restore | result |
  |---|---|---|
  | R1 | plain | restore PASS; verify FAIL: `etc/lvm/archive` added |
  | R2 | `--load-wipes` | the same |
  | R3 | `--load-wipes --reformat /=btrfs` | the same; / is btrfs, `/swap.img` NOCOW and in use |
  | R4 | plain, bko-holt from fix/lvm-pv-used (7fef1f55) | PASS, 11 of 11 checks, 0 unexpected |

  PV, VG and LV UUIDs were the source's in every round.
- **etc/lvm/archive** was a bko-holt fault, older than Xubuntu: load wrote
  the vgcfgrestore file at the source's seqno, so the VG landed one above
  it; the restored `/etc/lvm/backup` then mismatched and LVM's first
  command archived and rewrote it. Earlier LVM rows hid it, their sources
  already having the directory (bs1-manifest's allowance). The fix,
  branch fix/lvm-pv-used (approved by the user 2026-12-19, pushed; the Mac
  merges), restores the VG at the source's seqno, keeps the old behaviour
  for fitted and thin-pool VGs, and warns at close when the seqno is
  off. HoltTest1 `lvmfix1` on Cinqcent with it: `ubuntu26-luks` and
  `rocky10-lvm` PASS, fsmeta 0 differences, judge 0 of 820 and 0 of 615
  fields (judge.py ignores VG seqno, so only BackShot1 shows the fix).
- **fwupd.conf.** R4's first verify had one more unexpected item,
  `etc/fwupd/fwupd.conf` 0644 to 0640, nothing else of it changed: the
  overdue `fwupd-refresh.timer` (3.5 h after the last boot) started fwupd
  at boot, and fwupd tightens its config at its start (the file's ctime is
  that second). bs1-manifest now expects that mode change alone (4273a65d);
  verify again: PASS.

## Real run (the A100): not run yet

Put `xubuntu-bootstrap.sh` and the ISO in `backshot1/xubuntu/` on mybig512,
beside the existing `keys/` (with `disk-passphrase`). Boot the A100 from the
rescue system (one BackOtter disk plugged in, wired network up) and run, as
root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup   # a100.conf's BACKUP_LABEL
bash /mnt/bs1-backup/backshot1/xubuntu/xubuntu-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/xubuntu/xubuntu-26.04.1-desktop-amd64.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

It ends with `BKO-XUBUNTU-INSTALL-OK`. The first boot asks for the
passphrase on the screen. Then `backshot1 stage`, BackShot1's adopt (family
S), one reboot with the drive plugged in and nothing typed, and the cycle
(testvm/realworld/backshot1/README.md).

## Open points

- The UNVERIFIED items above: a recovery key,
  the mirror, netplan's file, /cdrom. One attended install's
  `/var/log/installer` (curtin's configs and log) would settle most of them.
- The real run on the A100, after the user says so (the rehearsal passed
  2026-12-12; x13 passed 2026-12-19, which meets the gate's hardware run).
- The bs-xubuntu row needs bko-holt with fix/lvm-pv-used.
- `xubuntu-bootstrap.sh`'s tester password is random, not the fixed
  BackShot test password.
