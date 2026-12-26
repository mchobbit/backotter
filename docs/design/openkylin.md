# openKylin: bootstrap install on the A100, then BackShot1

Status (2026-12-13): rehearsal ten (QEMU) installs, boots typed and runs
bs1-adopt (family A); its two failed checks are settled in "Rehearsal ten".
The user approved its family D proposal (2026-12-13), now in bs1-luks and
the rehearsal's expectation ("Family D on openKylin's ostree"); not yet
rehearsed. The A100 is untouched.

## Goal

Install openKylin's current release on the Thinkpad (A100) by bootstrap, then
run BackShot1. Layout: the installer's default full-disk install, with its
encryption option. Secure Boot off.

Files:

- `testvm/realworld/openkylin-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`
  (the same disk-serial safety checks as kubuntu-bootstrap.sh)
- `testvm/realworld/openkylin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`
- `testvm/test2/tests/test_openkylin_bootstrap.py`
- later, at the gate's end: the row in docs/design/bs1-all.md

## Release and ISO

- openKylin 3.0 SP1, released 2026-11-12.
- `openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso`, 7,640,821,760 bytes, on
  Chopin in `/bkoscratch/rebuild-inputs/openkylin3sp1/`.
- MD5 `953b174011791d3c97540d8d7b87806a` (the vendor's download page; no
  SHA256 and no signature published). The file matches it. The script pins
  its SHA256, `637d7ea4755b8aaa9315ed6f0e1423e5635f3834971f1dc27c6d4e6b0e6015f0`.
- `.disk/info`: `openKylin "Huanghe" - Build amd64 LIVE Binary 20261110-21:13`.

### The 4 GiB trap

The ISO is made with `genisoimage -allow-limited-size -iso-level 3`
(`.disk/genisoimage_params.txt`). `/casper/filesystem.squashfs` is
7,475,769,344 bytes, past ISO 9660's 4 GiB. Its ISO 9660 directory record
keeps the size modulo 2^32: 3,180,802,048 (xorriso and isoinfo show that).
`-allow-limited-size` also implies `-udf`: the ISO has UDF 1.02 (BEA01,
NSR02, TEA01 at blocks 20-22), whose file entry has the whole size, and
libblkid calls the ISO `udf`. So a plain `mount -o loop,ro` shows the whole
file where the kernel has udf.ko (Chopin's 7.2.12+deb13 does; so does the
rescue's 7.3.0-11-generic, whose squashfs has `fs/udf/udf.ko.zst`), and the
cut one with `-t iso9660`. The first QEMU rehearsal (Chopin,
`/bkoscratch/openkylin-wt/reh1`) stopped there: the bootstrap then required
the cut size, and the rescue's mount (udf, by every sign: the log names
only the expected size) showed something else. Its other FAILs followed
from that stop, and its "no loop device is left" one was the check's own:
it matched any `squashfs`, and the rescue's live layers stay on loop devices
(`ubuntu-server-minimal*.squashfs`); it now names `filesystem.squashfs`.
The bytes are contiguous from 2048-byte block 22424 (3,650,278 blocks).
Their SHA256,
`b4fef625579eb5e4334c977926f49b7e545629907fb9cef0675680e57f986b8a`, matches
the ISO's own `SHA256SUMS`.

The bootstrap therefore depends on no mount's view: it only logs the
filesystem type and size the kernel shows. It reads the extent's start from
the ISO's own bytes (`iso_extent`: the primary volume descriptor at block 16,
then the ISO 9660 directory records of `/casper/filesystem.squashfs`), the
length from the squashfs superblock there (`squash_extent`: magic `hsqs`,
`bytes_used` at byte 40, rounded up to 4096 as mksquashfs pads it), which
must be the pinned 7,475,769,344, and checks the carved bytes against the
pinned SHA256. It stops only when those bytes are wrong.

casper in the ISO's initrd (1.445-ok11.6) does nothing about the cut:
`scripts/casper-helpers` `setup_loop` (lines 128-170) loop-mounts the file
as the mounted medium shows it, with an offset but no size limit. The ISO's
own live session most likely gets the whole squashfs by mounting the medium
as udf (not checked on a real boot). The bootstrap doesn't depend on it: it
copies the bytes itself (below).

## Installer

`kylin-os-installer` 0.2.2-0k1.19 (`/usr/bin/kylin-os-installer`, plugins
`/usr/lib/libKPartition.so.1`, `libPluginService.so.1`). `kylin-installer`
2.0.2.1 is a different package (the package manager's front end), not the
OS installer. The live session starts it through
`kylin-os-installer.service`, `data/start-kylin-os-installer` and the
autostart entry `/usr/bin/kylin-os-installer-live`, which runs
`sudo /usr/lib/udisks2/udisks2-inhibit /usr/bin/kylin-os-installer`.

Paths below are under `/usr/share/kylin-os-installer/scripts/` in the
squashfs, unless they say otherwise. Line numbers are the ISO's.

### The driver

The GUI edits the preseeded `/var/log/installer/ky-installer.cfg` with
QSettings (a copy of `../ky-installer.cfg`), then runs `/bin/bash z.sh` in
the scripts directory (libPluginService's strings). z.sh:

- `do_copy_config` (z.sh:14-57): not an automatic install, so
  `cp /var/log/installer/ky-installer.cfg /tmp` (:51).
- `do_os_prober` (:705-714, run at :818): `dmsetup remove` of every
  device-mapper device.
- `do_select_disk` (:716): only for `automatic` or `ple-mode|test-mode` on
  the command line.
- `do_prepare` (:102): `run_scripts_dir prepare`. `run_scripts_dir`
  (utils:700-711) *sources* each executable file of the directory, in glob
  order, in z.sh's shell (`set -e`, `set -o pipefail`).
- `do_run_target` (:212-223): copies `utils` and `/tmp/ky-installer.cfg` to
  the new root's `/tmp`, `k.sh` and `in_chroot/` to `/tmp/k-i/`, then
  `chroot $new_root bash /tmp/k-i/k.sh`. k.sh runs
  `run_scripts_dir /tmp/k-i/in_chroot` (k.sh:100).
- `do_after` (:226): `run_scripts_dir after`.
- Then `do_cdrom_post_actions` (`/cdrom/.kylin-post-actions` in the new
  root), `do_update_installer` (no `/cdrom/patches`), `do_apps_third` (no
  `/cdrom/apps-third`), `do_copy_overlay_data_backup_deploy` (:332-339:
  rsync `ovl-<root deployment>` to `ovl-<backup deployment>`),
  `do_chown_sysroot_permissions` (:342-349: `chattr +i` on the
  deployments), `do_copy_log` (:429-448: `/var/log/installer` to the new
  root, then `sed -i` deletes the `password` and `encryptyPWD` lines of that
  copy), `INSTALL_SUCCESS`, fstab and lsb-release to `/target/etc`
  (:893-898), `umount_all` (lazy), `do_finished` (touches
  `/tmp/z-finished-install`).

### What the GUI writes

From libKPartition and libPluginService (disassembled; the strings and the
`KServer::WriteSettingToIni` calls):

- "Full install" (`MainPartFrame::writeSettingIni`, button 0): `devpath`,
  `automatic-installation=1`, `factory-backup` (the checkbox; off).
- `FullPartitionFrame::setEncryptyToDisk`: `[Encrypty]` `encrypty`,
  `TPMEncrypt`. The full-disk page has the "Full disk encryption" checkbox.
  The passphrase goes in as `encryptyPWD=@ByteArray(...)`.
- `FullPartitionFrame::initUI` reads `/var/log/installer/os-prober.log` and
  writes `virtual-machine=true` when it says so. That line comes from
  `data/os-prober:349-352` (`systemd-detect-virt`).
- `clickNextButton`: `data-customize-size` (`false` by default).
- The user pages: `username`, `password=@ByteArray(...)`, `hostname`,
  `autologin`, `language`, `timezone`.
- Never written by the GUI, so the seed's values stay: `lvm=false`,
  `enable-swapfile=false`, `disk-custom=false`, `data-device=` (empty),
  `data-unformat=false`, `oem-config=false`, `edition=default`.

utils reads them: `get_value` greps `^key=` (utils:15-20) and
`get_value_bytearray` strips `@ByteArray(` and the last `)` (utils:22-34);
`isluks_lvm` is `encrypty` (:694), `tpm` `TPMEncrypt` (:696), `lvm` (:698);
`is_efi` comes from archdetect, `amd64/efi` (:573-620); `virtual_machine`
from `virtual-machine` (:622); `is_swapfile` from `kyswapfile` on the
command line or `enable-swapfile` (:625-632).

### prepare/, in order

- `00umount`: `sudo -u $(id -un 1000) gsettings set
  org.ukui.flash-disk.autoload ifautoload false`; `swapoff -a`; unmount
  `/media`, `/target`, `/var/lib/os-prober`; `delete_lvm` on `devpath`.
- `10partition` (BIOS) returns on EFI; `10partition-custom` and
  `10partition-efi-custom` return (`disk-custom` false).
- `10partition-efi` runs (automatic-installation 1, EFI). It sources
  `autopart-efi.sh` (:20) for the sizes (its line 120, `[
  $data_customize_size -gt 0 ]`, prints `[: false: integer expected`: the
  GUI leaves `data-customize-size=false`, the test fails as false and
  `set -e` ignores an `if` test, so the data LV keeps its computed size;
  the GUI's run prints the same, nothing else follows from it), then: `parted -s disk mktable gpt`
  (:31); `mkpart "EFI" fat32 1MiB 513MiB` (:37); `mkpart "boot" ext4`
  513-2561 MiB (:42); `mkpart "SYSROOT" ext4 2561MiB 100%` (:49, with
  encryption, TPM or LVM). Encryption, no data disk (:53-151):
  `set 1 esp on`, `partprobe`, `disk=${disk}p` for an NVMe or a name ending
  in a digit (:58-62), `modprobe sm4_generic || true` (:64), then:
  - `grep -q sm4 /proc/crypto`: `echo "${PASSWORD}" | cryptsetup -c
    sm4-xts-plain64 -h sha256 -s 256 luksFormat "${disk}"3 -q`, else
    `-c aes-xts-plain64 -h sha256 -s 512` (:118-122);
  - `echo "${PASSWORD}" | cryptsetup luksOpen "${disk}"3
    "${disk##*/}"3_crypt` (:123), so `nvme0n1p3_crypt`;
  - `echo "${disk##*/}3_crypt PARTUUID=${root_uuid} none luks"
    >/etc/crypttab` (:126; the live root's, copied later);
  - `pvcreate -ffy`, `vgcreate kylin-vg`, `lvcreate --wipesignatures n -L
    root_size -n root` (:127-129); bare metal: `-L data_size -n data`
    (:140), `-L backup_size -n backup` (:144), `-l 100%free -n swap`
    (:145). A VM gets data and swap only (:131-138).
- `12mkfs-log`: progress text.
- `13mount-target` (EFI branch :144-258): `mkfs.vfat -n ESP` p1 (:39-46),
  `mkfs.ext4 -Fq -L SYSBOOT` p2 (:54-61), `-L SYSROOT` root (:216),
  `-L KYLIN-BACKUP` backup (:220), `-L DATA` data (:226), `mkswap -L SWAP`
  and `swapon` (:229-232), root on `/target` (:235), the part-* keys into
  the config (:249-256). `13mount-target-custom`, `-savedata` and
  `15custom-parted-ui` return.
- `16copy-basic-filesystem`: rsync `/cdrom/casper/filesystem.squashfs` to
  `/target/sqfs/data`, mount it, rsync its `sysroot/` (an ostree repo) to
  `/target` (:306-316); `/boot` (:343-345); `ostree admin deploy` of the
  ref in `/etc/ostree-release` with `--karg=root=UUID=<root> rw` (:357),
  `ostree admin pin 0` (:360), a second deploy with `--retain` (:362); the
  new root is the second deployment, rbound at `/kylin-sysroot` (:379-381);
  `/rofs/boot/config-*` (:399); ESP, data, `/home` and `/root` bound from
  data (:410-423); kylin's overlay dirs `ostree/pkgs/ovl-<deployment>/
  {etc,usr,var}-ovl` (:427-438); the deployment's `/var` moved to the root
  LV's `/var` and bound (:445-448); overlays on the new root's `/etc`,
  `/usr` and `/var/lib` with upper dirs `etc-lower`, `usr-lower`,
  `var-lower/lib` (:452-454), so everything later written there lands in
  kylin's layers; the root LV on the new root's `/sysroot` (:457-463); the
  backup LV (:476-483); `ostree-version.info` (:486); the live crypttab
  into the new root's `/etc` (:489-494); kare dirs and the squashfs copy
  removed (:509-550); the installer's directory copied into the new root
  (:707-708).
- `18setup-swapfile` returns (no swap file); `20setup-chroot` binds `/dev`,
  `/run`, `/cdrom` and mounts devpts, proc, sysfs and efivarfs in the new
  root; `30mkfs-hw-sde` and `32copy-kylin-os-installer` return.

### in_chroot/ and after/

- `00setup-timezone` (`/etc/timezone`, the localtime link, `hwclock -w`),
  `03setup-locale`, `05setup-recovery-flag`, `06setup-hostname`
  (`/etc/hostname`, `127.0.1.1` in `/etc/hosts`), `15setup-sourceslist`
  (`deb file:/cdrom huanghe main`, `apt-get update`).
- `18setup-bootloader`: `MODULES=most` to `dep` (:11-12); `apt install -y
  grub-efi efibootmgr` from the ISO's pool when absent (:46-48);
  `grub-install` with no arguments (:49): `EFI/openkylin/grubx64.efi`
  (GRUB_DISTRIBUTOR's first word, lower case), no shim in the pool.
- `21setup-user`: `useradd -m -s /bin/bash -u 1000`, `chpasswd`, groups
  adm cdrom sudo dip plugdev users lpadmin sambashare and others.
- `27generate-fstab`: `genfstab -p -U /sysroot >/etc/fstab` (:29), cdrom
  lines removed, `/backup` `noauto` (:44-47), `UUID=<data> /data none
  rw,relatime 0 0` (:55-57), `/data/home` and `/data/root` bound on `/home`
  and `/root` (:60-65). genfstab is the ISO's `in_chroot/genfstab`
  (arch-install-scripts'): each mount under `/sysroot` (findmnt -R) and
  each swap in `/proc/swaps`, the source by `write_source`, which asks
  `lsblk -rno UUID` and `LABEL` (lsblk reads them from udev's database,
  `/run/udev/data`, not by probing) and falls back to the device path when
  lsblk says nothing. A swap shown as `/dev/dm-N` is first named by its
  `/sys/class/block/dm-N/dm/name` (`/dev/mapper/kylin--vg-swap`); any other
  path goes to write_source as it is. Every swap listed is written, with
  `pri=N` when its priority is not negative. 27generate-fstab's own `/data`
  UUID is `lsblk -o UUID` of `part-data` too.
- `30update-initramfs`: `apt purge -y casper`, `update-initramfs -u`
  (ostree-aware in the commit: the image goes under
  `/boot/ostree/openkylin-<bootcsum>/`), `update-grub`, then
  `mv /boot/grub/grub.cfg /boot/loader/grub.cfg` and a link back (:61-62).
- `99remove-packages`: purges kylin-os-installer, casper,
  ukui-installer-wayland and ubiquity when installed. `99setup-edu`
  (edition default is professional), `99setup-oem-service` returns.
- after/: `15setup-sourceslist`, `21setup-auditmode` (returns),
  `95install-third-party-packages` (no third-party dir),
  `96rsetup-sourceslist`.
- `/.kylin-post-actions` (ISO root): the installed system's apt sources
  (`archive.build.openkylin.top` huanghe, -security, -updates; main cross
  pty; the anything and software PPAs), then `mkinitramfs -o
  /boot/initrd.img-<k>` for each kernel.

### The installed system

An ostree system ("immutable"): the squashfs's `/sysroot` holds a bare repo
with one commit, ref `openkylin:openkylin/desktop/v3.0sp1/community/general/
all/release/amd64`, os name `openkylin`. The commit: kernel 7.0.0-4-generic,
`/usr/etc/default/grub` (`GRUB_CMDLINE_LINUX_DEFAULT="quiet splash
loglevel=0  systemd.unified_cgroup_hierarchy=1 psi=1"`,
`GRUB_DISABLE_OS_PROBER=false`), initramfs-tools 0.150ok3.10 (`MODULES=most`
before 18setup-bootloader, zstd), cryptsetup 2:2.8.4 with
cryptsetup-initramfs, lvm2, avahi-daemon (enabled), python3, no
openssh-server, no efibootmgr. The initramfs's `scripts/local` mounts the
root LV at `/tmproot` and the deployment from `ostree=`; its
`init-bottom/system-layer` mounts kylin's overlays. `/etc/resolv.conf` is a
link to `/run/systemd/resolve/resolv.conf`.

### LUKS cipher

The live kernel 7.0.0-4-generic has `CONFIG_CRYPTO_SM4_GENERIC=m` and ships
`sm4_generic.ko.zst`, so 10partition-efi's `modprobe sm4_generic` puts sm4
in /proc/crypto: **sm4-xts-plain64, 256-bit key, sha256**, LUKS2
(cryptsetup 2.8.4's default type; argon2id assumed from its defaults).

The live root's cryptsetup 2.8.4 uses OpenSSL 3.5.5, which gives it no
SM4-XTS: run on Chopin (Debian 7.2.12, no SM4 in its kernel),
`cryptsetup benchmark -c sm4-xts-plain64 -s 256` says "Cannot initialize
cipher sm4, mode xts" while aes-xts works (its OpenSSL backend asks for
`sm4-128-xts`, a name OpenSSL doesn't have; OpenSSL's own is `SM4-XTS`).
So SM4 is the kernel's, and how luksFormat reaches it depends on the
version (read from cryptsetup's source, tags v2.8.4 and v2.8.7):

- 2.8.4 (the live root's): the format-time check (`LUKS_check_cipher` ->
  `LUKS_decrypt_from_storage`) tries OpenSSL, then AF_ALG `xts(sm4)`, and
  on ENOENT or ENOTSUP a temporary dm-crypt mapping. The keyslot itself
  (`luks2_encrypt_to_storage`, built with `ENABLE_AF_ALG`) is encrypted by
  `crypt_storage_init` only: OpenSSL, then AF_ALG, **no dm-crypt fallback**;
  its failure is "Cannot use %s-%s cipher for keyslot encryption."
- 2.8.7 (the rescue's): the keyslot goes through `crypt_storage_wrapper_init`,
  which falls back to a temporary dm-crypt mapping as root (its release
  notes: AF_ALG is being deprecated in the kernel). `--debug` then says
  "Failed to initialize userspace block cipher." and "Using temporary
  dmcrypt to access data."

The volume itself is always dm-crypt. `xts(sm4)` takes its
tweak from the single-block cipher `sm4`, which only `sm4_generic` gives;
`sm4-aesni-avx` and `-avx2` give only `ecb`, `cbc` and `ctr(sm4)`
skciphers (they speed up the ecb half when loaded). A `grep sm4
/proc/crypto` matches those too, so it proves nothing about xts.

### SM4 on the BackOtter rescue

Second rehearsal (24d07c6e, Chopin, `-cpu host`): 10partition-efi failed
with `modprobe: FATAL: Module sm4_generic not found in directory
/lib/modules/7.3.0-11-generic` and then `Cannot use sm4-xts-plain64 cipher
for keyslot encryption.` (bootstrap.log lines 75-76). The modprobe line is
harmless: it is the live root's modprobe, whose /lib/modules has only
7.0.0-4-generic. The grep matched because the bootstrap's own preflight had
loaded `sm4_generic` (nothing else puts a word "sm4" in /proc/crypto at
boot: none of the SM4 modules has an x86cpu alias).

What the rescue (`kubuntu2604-rescue/rescue-test.img`, kernel
7.3.0-11-generic, cryptsetup 2.8.7, OpenSSL 4.0.3) has, read from its
squashfs layers: `/boot/config-7.3.0-11-generic` sets `CRYPTO_SM4=m`,
`CRYPTO_SM4_GENERIC=m`, `CRYPTO_SM4_AESNI_AVX_X86_64=m`,
`CRYPTO_SM4_AESNI_AVX2_X86_64=m`, `CRYPTO_XTS=y`, `CRYPTO_ECB=y`,
`CRYPTO_USER_API_SKCIPHER=m`, `DM_CRYPT=m`; `kernel/crypto/sm4.ko.zst` (the
library), `sm4_generic.ko.zst`, `af_alg`, `algif_skcipher` and
`arch/x86/crypto/sm4-aesni-avx{,2}-x86_64.ko.zst` are in the base layer, and
both layers' `modules.dep` and `modules.alias` list them (`crypto-sm4` ->
all three drivers); `modules.builtin` has `xts` and `ecb`. That is the live
kernel 7.0.0-4's set line for line: same config lines, same modules, same
aliases; `sm4_generic` imports the same four symbols in both. No rename, no
merge, no AVX-only build. So the rescue image has what an sm4-xts-plain64
volume needs, by its contents.

Third rehearsal (54a310d4): the preflight's `sm4_use` by the rescue's
cryptsetup 2.8.7 formatted and opened the volume, then stopped at its own
`status` check: the check wanted `keysize: 256 bits`, and cryptsetup 2.7
and later print `keysize: 256 [bits]` (`action_status`; 2.6 and older
printed `bits`). The script's checks (and the QEMU rehearsal's) now take
both, and a failed check prints the lines it read (all of `status`'s; only
luksDump's cipher and key-size lines, never salts or digests).

**Why rehearsal two's luksFormat failed (confirmed by rehearsal four,
9af84e17)**: the kernel's AF_ALG restriction. Kernel 7.3 added
`/proc/sys/crypto/af_alg_restrict`, default 1: AF_ALG binds only an
allowlist (unprivileged: `xts(aes)`, `hctr2(aes)`, two adiantum; with
CAP_SYS_ADMIN also `cbc`/`ctr`/`ecb` of aes and des for iwd and bluez), no
sm4 of any kind, and refuses the rest with ENOENT; 2 refuses every AF_ALG
socket (Eric Biggers' patch "crypto: af_alg - Add af_alg_restrict sysctl,
defaulting to 1", LKML 2026-06; the v7.3 docs, admin-guide/sysctl/crypto).
The rescue runs 7.3.0-11-generic, openKylin's own live kernel 7.0.0-4 (no
such restriction). Inferred after rehearsals two and three:

- Rehearsal two, the live root's 2.8.4: the format-time check passed (AF_ALG
  ENOENT, then its dm-crypt fallback, which worked in the chroot), then the
  keyslot, which has no fallback in 2.8.4, failed with exactly "Cannot use
  sm4-xts-plain64 cipher for keyslot encryption."
- Rehearsal three, the rescue's 2.8.7: luksFormat passed, by 2.8.7's
  dm-crypt fallback for keyslots, not by AF_ALG.

Confirmed by rehearsal four (9af84e17, Chopin;
`chopin:/bkoscratch/openkylin-wt/reh4/work/bootstrap.log`), on the rescue's
kernel 7.3.0-11 with `af_alg_restrict` 1 (the log's `AF_ALG:
af_alg_restrict 1` line):

- The rescue's cryptsetup 2.8.7 made, opened, wrote and read back the
  sm4-xts-plain64 volume, its keyslot by "Using temporary dmcrypt to access
  data." (and "Failed to initialize userspace block cipher."), not by
  AF_ALG.
- openKylin's live-root cryptsetup 2.8.4, in the chroot, ran luksFormat up
  to "# Updating keyslot area [0x8000].", then rolled back ("Rolling back
  in-memory LUKS2 json metadata.") and ended "Command failed with code -1
  (wrong or missing parameters)." The bootstrap stopped there, before the
  erase, as designed.

What it rules out: the chroot's setup. AF_ALG is a socket, not a file under
`/dev`, `/sys`, `/proc` or `/run`; module autoloads (`net-pf-38` for
`af_alg`, `algif-skcipher`, `crypto-sm4`) run the kernel's modprobe outside
the chroot; and dm-crypt worked in it (the check's fallback made and removed
a mapping through the rbound `/dev/mapper/control`, with `/run/udev`
bound), so udev and `DM_DISABLE_UDEV`/`--disable-locks` don't matter.
Rehearsal two's preflight ran `modprobe sm4_generic` first (the `modprobe
sm4` after `||` only if that failed), and its `grep -w sm4 /proc/crypto`
passed. `af_alg` and `algif_skcipher` weren't loaded by hand then, but an
allowlist refusal doesn't depend on that. So no bind or module would fix
it, and the bootstrap's chroot setup is unchanged.

**Decision (the user, 2026-12-12): relax the restriction only for the
install.** The ways out were: set `af_alg_restrict` to 0 for the install and
put the old value back, or give the chroot a cryptsetup of 2.8.7 or later
(not openKylin's own binary). The user chose the first, narrowed to the
steps that need it. `openkylin-bootstrap.sh` now:

- reads `/proc/sys/crypto/af_alg_restrict` once in its preflight and logs
  it (`af_alg_note`); that value is the one it puts back. No file (a
  kernel before 7.3) or 0: it changes nothing. A value that isn't a number
  is refused.
- sets it to 0 (`af_alg_relax`, which reads it back and logs "af_alg_restrict
  N -> 0 for ...") for two spans only, and puts the original back right
  after each (`af_alg_restore`, which reads it back and logs "back to N"):
  1. the live root's `sm4_use` in the chroot (before the erase);
  2. z.sh's run (10partition-efi's luksFormat and luksOpen of p3), restored
     as soon as z.sh returns, whatever it returned, before its exit is
     looked at.
- calls `af_alg_restore` first in its EXIT trap too, on every exit (a die,
  set -e, a signal); it is idempotent, a no-op once the value is back. Only
  a SIGKILL could leave it at 0.
- treats a restore that doesn't read back as an error: "!!! AF_ALG: ...
  the rescue's AF_ALG hardening is still relaxed; put it back by hand (echo
  N >/proc/sys/crypto/af_alg_restrict) !!!" on stderr; after a step it dies,
  in the trap it fails even an otherwise clean exit; before
  `BKO-OPENKYLIN-INSTALL-OK` it checks the value once more.

The window during which the hardening is off is therefore the live root's
`sm4_use` (seconds) and z.sh's run (the whole install: partitioning,
luksFormat, the ostree deploy, the in_chroot jobs with BackShot1's apt,
GRUB; the longest part of the run). Any process on the rescue may bind
AF_ALG to any algorithm meanwhile; the rescue then runs only this
bootstrap. The rescue's own `sm4_use` runs before, with the value as it
was, and must pass by 2.8.7's dm-crypt fallback. Never AES: p3 is
sm4-xts-plain64 or the run stops.

After z.sh the restriction is back, so the checks of what it made use
cryptsetup that needs no AF_ALG: luksDump's cipher (sm4-xts-plain64) and
key size (256 bits) by the live root's 2.8.4 as before (a header read),
and the passphrase test (`open --test-passphrase`, which decrypts a
keyslot) by the rescue's 2.8.7, as restore will. The QEMU rehearsal reads
`af_alg_restrict` on the rescue before the bootstrap, as root after
`modprobe af_alg` as the bootstrap reads it, checks that the bootstrap's
own `AF_ALG: af_alg_restrict N` line says the same value (reported "not
reached", not FAIL, when the log has no `AF_ALG:` line at all: the
bootstrap stopped before its preflight said it, as rehearsal seven did),
and checks, beside its other "nothing left" checks, that it is back to
that value after.

The file comes with the af_alg module, not with the kernel: rehearsal five
(3c6d9633) read it before the bootstrap without loading af_alg and found
none, and the same user read a number after the bootstrap's preflight had
loaded it (the bootstrap's own reading, after its modprobe, was 1, read
back as 1 after each window). So an absent file means a kernel before 7.3
only once af_alg is loaded; the bootstrap reads it after its `modprobe
af_alg`, so its "no file" case and its restore target are right. (Seen on
the rescue's 7.3.0-11; not checked against the kernel's source, which
wasn't reachable.)

It couldn't be reproduced off the rescue (no x86 kernel with SM4 within
reach without a QEMU run). The bootstrap loads `af_alg`, `algif_skcipher` and `sm4_generic` itself,
requires the `sm4` cipher in /proc/crypto (`kernel_sm4`), and makes the
volume for real twice before touching the disk (`sm4_use`), by the rescue's
cryptsetup and by the live root's: a LUKS2 file with `-c sm4-xts-plain64
-h sha256 -s 256` (the keyslot step that failed), luksDump's cipher and key
size, `cryptsetup open` (dm-crypt), `status`'s cipher and key size, 1 MiB
written through and read back, closed. A failure refuses with cryptsetup's
words and luksFormat's `--debug` lines, so the next rehearsal says which
path failed. Never AES: no code in the script names it (a unit test
holds that).

CPUs: Chopin's Ryzen 5 5600H (Zen 3) has avx, avx2, aes and vaes, no gfni
and no AVX-512 (the guest's console: XSAVE features x87, SSE, AVX only);
the A100's Intel N100 (Gracemont) has avx, avx2, aes-ni, vaes and gfni, no
AVX-512 (Intel's specification, not read off the machine). Both can run
`sm4-aesni-avx2`; neither changes what xts needs (`sm4_generic`). The
rehearsal and the A100 are alike here.

**Restore**: bko-holt restoring this system opens or re-creates the LUKS on
the rescue, with the rescue's cryptsetup and kernel: `sm4_generic` (by the
`crypto-sm4` alias), `xts` (built in) and `dm_crypt` are there, so restore
is not blocked by the image's contents. Its keyslots need no AF_ALG:
the rescue's 2.8.7 falls back to a temporary dm-crypt mapping as root
(confirmed above: rehearsal four's rescue-side `sm4_use` passed whole,
under `af_alg_restrict` 1, by "Using temporary dmcrypt to access data"). **If it fails with the rescue's
own cryptsetup, that is a gap in the rescue image and blocks both the
rehearsal and restore of SM4 volumes**: report it for the image (what
`--debug` names; the kernel needs `CRYPTO_SM4_GENERIC`, `CRYPTO_XTS`,
`CRYPTO_USER_API_SKCIPHER` and `DM_CRYPT` usable). The only alternative is
an AES volume, which isn't what the installer makes on the A100: it needs
the user's decision, not a fallback.

## The layout on the A100

The A100's Samsung PM9C1a 512 GB (serial S7XMNF0Y787118) is taken as
512,110,190,592 bytes (1,000,215,216 sectors; not recorded in our docs, the
figure the other bootstrap tests use): `fdisk -s` / 1024 = 488,386 MiB.
The A100 has 16 GB of RAM (steamos.md:435); its MemTotal under the rescue
kernel isn't recorded, so it is taken here as 15,900,000 kB. The rescue
kernel's MemTotal is what counts, and the swap moves by 1.2 MiB per MiB of
it (data moves the other way); the script and its checks read the real
figure at install time, so only this table is an estimate.

| | MiB | What |
|---|---|---|
| p1 `EFI` | 512 (1-513) | vfat `ESP`, esp flag, /boot/efi |
| p2 `boot` | 2048 (513-2561) | ext4 `SYSBOOT`, /boot |
| p3 `SYSROOT` | 485,825 (to sector 1,000,214,527) | LUKS2 sm4-xts-plain64, `nvme0n1p3_crypt`, PV of `kylin-vg` |
| LV root | 102,400 | ext4 `SYSROOT`: ostree sysroot, kylin's overlays, /var |
| LV data | 310,532 (asked 310,529) | ext4 `DATA`: /data, /home, /root |
| LV backup | 54,268 (asked 54,265) | ext4 `KYLIN-BACKUP`: /backup, noauto |
| LV swap | 18,608 (100%free; asked 18,632) | swap `SWAP` |

(An earlier draft took the A100 as 8 GiB: data 319,848 and swap 9,292.)

p3's end is parted's `100%` (parted 3.6, the live root's libparted
2.0.5): the last sector before a MiB boundary (its 1 MiB optimal alignment)
within GPT's usable area, which ends 33 sectors (512-byte) before the disk
does. On a disk of whole MiB that is 1 MiB short of the end (the 96 GiB
rehearsal disk: 201,324,543 of 201,326,592 sectors, seen in rehearsal
five; parted 3.6 gives the same on a file of either size). `table_ok`
wants exactly that sector, derived from the disk's size.

Rules (autopart-efi.sh:59-123): backup = disk/9, 16,384 to 102,400; swap =
MemTotal kB x 12 / 10240, at most 64,000; free = disk - 512 - 2048 - backup
- swap; root = 60% of free, at least 16,384, at most 102,400 (50% of free if
free < 204,800); data = free - root. lvcreate rounds to 4 MiB extents; the
swap LV is what is left after LUKS2's 16 MiB header and the PV's 1 MiB.

crypttab: `nvme0n1p3_crypt PARTUUID=<p3's> none luks`.

## How the script installs

`openkylin-bootstrap.sh` runs the installer itself: z.sh and all its
scripts, unchanged, as root in a chroot of the live root, as the GUI runs
them. In order:

1. Arguments, root, UEFI, the keys, the passphrase's shape
   (`check_passphrase`: Kubuntu's rules, plus no `\` or `"`, which QSettings
   escapes, and no leading `-`, which the installer's `echo` would take as
   an option). The rescue's command line must have none of the mode words
   the scripts grep for (`cmdline_ok`). `af_alg`, `algif_skcipher` and
   `sm4_generic` loaded (the live root has no modules for the rescue's
   kernel, so the installer's own modprobe can't load them; without SM4 the
   volume would be AES); the `sm4` cipher must be in /proc/crypto
   (`kernel_sm4`); `af_alg_restrict` read and logged (`af_alg_note`):
   the value put back after each span that sets it to 0 (the live root's
   `sm4_use`, z.sh) and by the EXIT trap. No device-mapper device may be open (do_os_prober
   removes them all). An sm4-xts-plain64 LUKS2 volume with a 256-bit key
   made, opened and used for real by the rescue's cryptsetup (`sm4_use`,
   above), and again by the live root's once the chroot is up, before the
   erase. The ISO's size and SHA256.
2. The disk by serial: Kubuntu's checks, word for word.
3. A private tmpfs at `/run/bko-openkylin`. The ISO loop-mounted
   (`losetup --find --show --read-only`; the mount's type and squashfs size
   only logged); its `SHA256SUMS` line checked. The squashfs copied once,
   from the extent its ISO 9660 record gives (block 22424) for the length
   its superblock gives, beside the ISO as
   `openKylin-Desktop-V3.0-SP1-20261110-x86_64.filesystem.squashfs`
   (7 GiB on the backup drive), and checked by SHA256 on every run. No loop
   device may be on the ISO or the copy at the start; the EXIT trap, set
   before the first mount, unmounts everything and detaches the loop devices
   on both on every exit, a failure's too.
4. The live root: that squashfs under a tmpfs overlay, with `/dev`, `/sys`,
   a fresh `/proc` with the ISO's "Install openKylin" command line bound
   over `/proc/cmdline`, `/run`, `/tmp`, `/cdrom` (the ISO, with the whole
   squashfs bound over its cut file, so 16copy-basic-filesystem copies the
   real thing), `/rofs` (the squashfs). casper's live user `openkylin` (uid
   1000), whom 00umount runs gsettings as.
5. The GUI's config (`gui_cfg`): the seed with the keys above set
   (`devpath=/dev/nvme0n1`, `automatic-installation=1`, `encrypty=true`,
   `TPMEncrypt=false`, the user `bko`, `en_US`, `Europe/Paris`, no
   autologin, no factory backup, `data-customize-size=false`), checked by
   `cfg_keys_ok`. No `virtual-machine` key: the layout is always the
   bare-metal one. The secrets reach the file from their files, never from
   a command line.
6. Four jobs of its own among the installer's (none holds a secret):
   `prepare/11zz-bko-scrub` deletes `encryptyPWD` from both copies of the
   config right after 10partition-efi; `prepare/20zz-bko-udev` binds the
   live root's `/run/udev` on the new root's right after 20setup-chroot
   (above, "The fstab a live session writes");
   `in_chroot/22zz-bko-scrub` deletes `password` from the new root's copy
   after 21setup-user;
   `in_chroot/98zz-bko-backshot1` adds BackShot1's sshd, root's key, the
   fixed host key, `PermitRootLogin prohibit-password`, and enables ssh and
   avahi-daemon. openssh-server comes from openKylin's archive (the sources
   `.kylin-post-actions` gives the installed system; lists and debs in the
   live `/run`). The script checks that each sits right between the two
   scripts it belongs between (`job_placed`).
7. The erase (Kubuntu's); the rescue's own swaps off (`host_swaps_off`;
   a unit's masked for the runtime first, so that nothing starts it again,
   then swapoff, then the units bound to it stopped: zram0's setup
   service, whose reset comes after the swapoff);
   then `bash z.sh` in a mount namespace whose root is the live root
   (`live_pivot`), with `af_alg_restrict` at 0 for its run only and put
   back as soon as it returns; what z.sh left running in its namespace
   stopped (so the namespace and its mounts go), `/proc/swaps` logged, the
   rescue's swaps unmasked and on again (`host_swaps_back`: a unit's by
   `systemctl start`, zram0 reset first if it is still set up; each checked
   for its priority and its units active).
8. Checks of what it made: parted's table, LUKS2 with the cipher and key
   size, the passphrase opens it (by the rescue's cryptsetup), the LV
   sizes against `layout_mib`, every file system's type and label, then a
   read-only view (the root LV, the deployment with `etc-lower` and
   `usr-lower` over its `/etc` and `/usr`):
   os-release, hostname, crypttab's line, fstab's eight lines with their
   UUIDs (`fstab_ok`, above), the user, sshd and its config, the host key,
   root's key on DATA, ssh and avahi enabled.
   No secret in any file of the root LV (but the ostree objects and the
   deployments' `/usr`), DATA, /boot, the ESP or backup. The NVRAM entry
   `\EFI\openkylin\grubx64.efi`, first in BootOrder.
9. The teardown: the checks' mounts, the disk's swaps off (by device:
   major:minor from `/sys`),
   `kylin-vg` deactivated, the mapping closed, the live root's processes
   stopped and its mounts gone; the EXIT trap does the same on a failure.
   Logs (secrets filtered out) in `/var/log/bko-openkylin-install/` on the
   rescue.
   `af_alg_restrict` checked once more against the value read at the
   start. It prints
   `BKO-OPENKYLIN-INSTALL-OK`, then exits 3 if a swap of the rescue's
   didn't come back as it was (said with `!!!` where host_swaps_back ran):
   the install is good, the rescue isn't as it was.

### Where it departs from the GUI

- The two scrub jobs. Without them the installer leaves the disk passphrase
  and the user's password in the new system's `/var/tmp/ky-installer.cfg`
  (do_run_target's copy, never deleted; only systemd-tmpfiles' 30-day age
  cleans it). The user's password was still written there before
  22zz-bko-scrub deletes the line: its bytes may stay in free blocks of the
  root LV, inside LUKS. The passphrase never reaches the disk.
- The BackShot1 job (packages and files the GUI's install doesn't have).
- No VM test: always the bare-metal layout, so the rehearsal's VM gets the
  A100's layout, backup LV included.
- The udev job (`/run/udev` bound into the new root, which a live
  session's `/run` carries by itself), and the rescue's own swaps off while
  z.sh runs (a live session has none), zram0's unit masked for the runtime
  meanwhile. z.sh runs with the live root as its
  mount namespace's root (pivot_root(2), by the rescue's busybox), as in
  a live session, not in a chroot.
- `LC_ALL=C.UTF-8` in the installer's environment, not the live session's
  `zh_CN` locale (no script on this path parses translated output; the
  glob order is the same).
- The installer's side effects on the machine running it: `swapoff -a`
  (nothing left to take off: the bootstrap took the rescue's off already),
  `hwclock -w`, the NVRAM entry, os-prober in update-grub (grub.cfg may list
  the rescue stick's system, as the GUI's install lists other disks').
- The jobs' files stay in the new system's copies of the installer's
  directory and `/var/tmp/k-i/`, beside the installer's own.

### The fstab a live session writes

In a live session, udevd runs in the live root, its database is a
directory of the live `/run`, and 20setup-chroot's `mount --bind /run`
carries it into the new root, so genfstab's lsblk finds every UUID.
13mount-target's `swapon` runs in the live root, whose `/dev` is at its
namespace's root, so `/proc/swaps` says `/dev/dm-4`. casper's 13swap turns
on only swap partitions of `/dev/[hsv]d*`, and the squashfs has no zram
generator or other swap service (checked: no zram-generator, no
zram-config, no systemd-zram-setup; only util-linux's zramctl), so the
target's swap LV is the only swap. 27generate-fstab then writes (spacing
aside; the `#` lines are write_source's comments):

```
# /dev/mapper/kylin--vg-root LABEL=SYSROOT
UUID=<root LV>   /          ext4  rw,relatime  0 1
# /dev/nvme0n1p2 LABEL=SYSBOOT
UUID=<p2>        /boot      ext4  rw,relatime  0 0
# /dev/nvme0n1p1 LABEL=ESP
UUID=<p1>        /boot/efi  vfat  rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro  0 0
# /dev/mapper/kylin--vg-backup LABEL=KYLIN-BACKUP
UUID=<backup LV> /backup    ext4  noauto  0 0
# /dev/mapper/kylin--vg-swap LABEL=SWAP
UUID=<swap LV>   none       swap  defaults  0 0
UUID=<data LV>   /data      none  rw,relatime  0 0
/data/home       /home      none  defaults,bind  0 0
/data/root       /root      none  defaults,bind  0 0
```

`fstab_ok` wants exactly these eight lines with the UUIDs the rescue's blkid
reads from the volumes (options checked only for `/backup`, `/data` and the
binds; `/` must have pass 1).

Rehearsal six (84db6254) ran z.sh to exit 0 and wrote instead, all three
faults from the bootstrap's environment, none from the installer:

```
/dev/mapper/kylin--vg-root / ext4 rw,relatime 0 1
/dev/nvme0n1p2 /boot ext4 rw,relatime 0 0
/dev/nvme0n1p1 /boot/efi vfat rw,relatime,fmask=0022,... 0 0
/dev/mapper/kylin--vg-backup /backup ext4 noauto 0 0
/run/bko-openkylin/live/dev/dm-4 none swap defaults 0 0
/dev/zram0 none swap defaults,pri=100 0 0
UUID= /data none rw,relatime 0 0
/data/home /home none defaults,bind 0 0
/data/root /root none defaults,bind 0 0
```

- **The swap's path.** 18setup-swapfile returns (no swap file): the swap
  LV is 13mount-target's `swapon /dev/mapper/kylin--vg-swap`, sourced by
  z.sh in the live root, outside the new root's chroot. z.sh ran under
  `chroot $L`, so swapon opened `dm-4` through the live root's `/dev`, a
  mount at `/run/bko-openkylin/live/dev` of the rescue's namespace.
  `/proc/swaps` prints that path with d_path, relative to the reader's
  root, or from the namespace's root when the path is outside the reader's
  root. genfstab read it in the new root's chroot, outside of which the
  swap's `/dev` lies, so it got `/run/bko-openkylin/live/dev/dm-4`, which
  is not `/dev/dm-N`, and lsblk on it found nothing. Fix: z.sh runs under
  `live_pivot`: `unshare --mount --propagation private`, `pivot_root` into
  the live root, the rescue's tree detached (`umount -l`), then `env -i`
  as `live` gives. The live root's `/dev` is then at its namespace's root
  and `/proc/swaps` says `/dev/dm-4`, as in a live session (checked by
  experiment in a user namespace: an fd opened that way reads `/dev/null`
  from a chroot below, and the long path after a chroot; the unit test
  does the same). Seen from the rescue it is `/dev/dm-4` while the
  namespace lives and `/dm-4` once it is gone (the swap keeps the detached
  `/dev` mount alive), which is why the teardown finds the disk's swaps by
  device (`swaps_on`: major:minor from `/sys`), not by path. The
  installer's scripts are unchanged.
  Rehearsal seven (8260cda3) stopped at the preflight's tool check, before
  anything was touched: `this system has no pivot_root`. The rescue
  (`kubuntu2604-rescue/rescue-test.img`, read from its squashfs layers)
  has util-linux 2.42.2 without a `pivot_root` command (nor
  `switch_root`); `unshare` (with `--propagation` and `-R/--root`) and
  `nsenter`; busybox 1:1.38.0-3ubuntu4 in `/usr/bin`, whose applets
  include `pivot_root` (no link to it on `PATH`); klibc-utils'
  `/usr/lib/klibc/bin/pivot_root` (off `PATH`, needs its `klibc-*.so`);
  python3.14 with `_ctypes` (no `pivot_root` wrapper: a raw `syscall`,
  whose number is per architecture). The live root has util-linux's
  `/usr/bin/pivot_root`, dynamically linked against its own libc (it
  would have to run from the rescue's root before the switch, through the
  live root's loader and `--library-path`). `unshare --root` is no help:
  it is a chroot in the new namespace, whose root is still the rescue's,
  so the kernel prints the same long path. live_pivot now calls
  `busybox pivot_root . run/bko-pivot` (the one-word change: same
  arguments, the same pivot_root(2) call, run from the rescue's root by
  the rescue's own binary and libc; pivot_root(2) moves the calling
  shell's root and cwd with it), and the preflight checks for `unshare`,
  `busybox` and its `pivot_root` applet (`busybox --list`) instead of a
  `pivot_root` command. Evidence: the rescue's own busybox, run by the
  rescue's loader and libc on Chopin in an unprivileged user and mount
  namespace, pivoted into a tmpfs (the mount at the namespace's `/` was
  that tmpfs, and its only mounts those under it); the unit tests do
  live_pivot in a user namespace with busybox's applet and a `pivot_root`
  that fails first on `PATH`, and check that the mount at the namespace's
  `/` is the live root's overlay, a process's root reads `/`, nothing of
  the rescue's tree is mounted, and that an fd opened on the live root's
  `/dev` reads `/dev/null` from a chroot below, but the long path after a
  chroot or `unshare --root`. The rescue's root is casper's overlay, a
  mount with a parent, so pivot_root(2)'s refusal for a root on rootfs
  does not apply (not tried on the rescue itself).
- **The rescue's zram0.** The rescue's swap is zram-generator's
  `dev-zram0.swap` (priority 100). 00umount's `swapoff -a` ran in the live
  root and should have taken it off, but it was on again when genfstab read
  `/proc/swaps`, and at the rescue's shutdown. Why is not known: a bare
  swapoff makes systemd stop zram-generator's units, which reset the device
  (linuxlite-bootstrap.sh's first rehearsal), and something during z.sh
  started it again. Fix: as linuxlite-bootstrap.sh does, the bootstrap
  takes every swap of the rescue's off before z.sh, a unit's through
  `systemctl stop`, a bare one by swapoff, logs each (`host_swaps_off`),
  and puts them back as soon as z.sh returns (`host_swaps_back`; the EXIT
  trap too). host_swaps_back says loudly if one is on again before it
  restarts it (it came back during z.sh), and the bootstrap logs
  `/proc/swaps` as z.sh left it.
- **No UUIDs.** genfstab and 27generate-fstab take UUIDs from lsblk, and
  lsblk takes them from udev's database (inferred from lsblk's source and
  from rehearsal six, where no lsblk in the chroot found one: lsblk
  probes with libblkid only when udev doesn't know the device at all, and
  udev knows it from sysfs even with no database entry). The live root's
  `/run` is the bootstrap's tmpfs with the rescue's `/run/udev` bound on
  it, and 20setup-chroot's `mount --bind /run` (not `--rbind`) left that
  bind out of the new root: its `/run/udev` was an empty directory, so
  every lsblk in the chroot said nothing. All the genfstab lines fell back
  to device paths (no `# ... LABEL=` comments either), and /data's line
  got `UUID=`. `/dev/disk/by-uuid` was there (the shared devtmpfs); a
  `udevadm trigger` would not help (the rescue's database had the UUIDs).
  A live install writes UUIDs on all those lines, no `/dev/mapper` path.
  Fix: the job `prepare/20zz-bko-udev`, right after 20setup-chroot, binds
  the live root's `/run/udev` on the new root's. umount_all's lazy
  unmount of `/kylin-sysroot` takes it with the rest.

The fourth fault was the bootstrap's: the teardown didn't close the disk
("Logical volume kylin-vg/root contains a filesystem in use", "Can't
deactivate volume group "kylin-vg" with 3 open logical volume(s)", "Device
nvme0n1p3_crypt is still in use"). The swap LV was already off: the check
step's swapoff ran before the fstab check and didn't fail; with the swap on,
four LVs would have been open; and the rescue's shutdown deactivated four
swap units, by their names (inferred) all zram0's: `/dev/zram0`, its
by-label, by-uuid and by-diskseq links.
The three open LVs were root, data and backup, mounted read-only under
`$W/check` for the checks: `umount_checks` ran `umount -R $W/check`, and
`umount -R` takes only a mount point, which `$W/check` was not, so it did
nothing. Fixes: `$W/check` is a tmpfs of its own; the EXIT trap stops the
live root's processes first (those in z.sh's namespace, by its id and its
overlay root: their root reads `/` from the rescue), then unmounts the
checks, then `close_disk`: every swap on a device of the disk off (by
device, so the rescue's zram0 is left alone), `vgchange -an kylin-vg`,
`cryptsetup close`; after the teardown's unmounts it tries the disk once
more with the rescue's tools if the mapping is still open, then the
rescue's swaps go back on.

### Rehearsal eight

Rehearsal eight (c1f0bae6) ran z.sh to exit 0 in 2219 s, under busybox's
pivot_root. The fstab had all eight lines with their UUIDs and one more,
the rescue's zram0 (`UUID=4d86e85a-... none swap defaults,pri=100 0 0`); the
teardown left the swap LV on (`/dm-4` in the rescue's `/proc/swaps`), so
`vgchange -an` and `cryptsetup close` failed ("Logical volume kylin-vg/swap
in use", "Device nvme0n1p3_crypt is still in use"); and the "swaps after
z.sh" line was an awk syntax error. Three causes, all the bootstrap's:

- **zram0 started again during z.sh.** host_swaps_off had `systemctl stop
  dev-zram0.swap` (the setup service, BindsTo= it, stopped with it and
  reset zram0); host_swaps_back found it on already. genfstab writes every
  swap in `/proc/swaps` (the ISO's `in_chroot/genfstab`, its `</proc/swaps`
  loop at :485-511, `pri=N` for a priority that isn't negative), so only
  what is on when 27generate-fstab runs counts, and zram0 was on by then.
  Its priority, 100, is the unit's `Priority=`: the rescue's systemd
  started dev-zram0.swap (zram-generator's setup only runs mkswap; z.sh's
  only swapon is 13mount-target's of the swap LV, priority -2). Which start
  job did it is not in the logs (the console has systemd's status lines
  only at boot and shutdown, and the kernel logs no zram swapon). The
  rescue's units, read from its squashfs layers (systemd 261.3,
  systemd-zram-generator in the BackOtter layer, the generator run on
  Chopin with `ZRAM_GENERATOR_ROOT`): `dev-zram0.swap` (`Requires=` and
  `After=` `systemd-zram-setup@zram0.service`, `Before=swap.target`,
  `Priority=100`, `Options=discard`), a `swap.target.wants/dev-zram0.swap`
  link, and the setup service's drop-in `BindsTo=dev-%i.swap`. So three
  things pull the stopped unit in: `swap.target` (Wants=),
  `dev-zram0.device` (systemd makes a device `Wants=` a swap unit on its
  node, so a device that turns up again starts it), and the setup service
  (BindsTo=). No udev rule of the rescue starts anything for zram (its only
  zram rules are 60-block's `watch` and `ID_BLOCK_SUBSYSTEM`), but z.sh's
  partprobe, mkfs, LVM and cryptsetup make plenty of block events (inferred,
  not proven). Fix: host_swaps_off masks the unit for the runtime
  (`systemctl mask --runtime`: a link to `/dev/null` in
  `/run/systemd/system`, which comes before `/run/systemd/generator`), then
  stops it: a masked unit takes no start job from any of them ("Unit ... is
  masked"). host_swaps_back unmasks it, then starts it; the EXIT trap runs
  host_swaps_back too, so a failure in between unmasks it as well; a mask
  left by a killed script goes with the rescue's next boot. A failed stop
  unmasks before it stops the bootstrap. The "was on again before it was
  turned back on" check stays (a bare swapon would still get past a mask).
- **The swap LV not found by the teardown.** 13mount-target turns it on
  (`mkswap -L SWAP` and `swapon /dev/mapper/kylin--vg-swap`, :229-232 of
  the EFI branch) and nothing of the installer's turns it off (00umount's
  `swapoff -a` comes before; umount_all only unmounts; `umount.sh`'s
  `swapoff -a` is the GUI's, not z.sh's): a live session reboots. The
  bootstrap's close_swap, first in the checks, is meant to, and close_disk
  again in the teardown. Both found nothing: they took the disk's kernel
  names from `lsblk -lnro KNAME`, which util-linux 2.41 and later refuse
  ("mutually exclusive arguments: --pairs --tree --list --raw"; the rescue
  has 2.42.2), with the error in `/dev/null`; the unit test's lsblk
  stand-in accepted exactly those words. The `/dm-4` path, the awk error and
  the order against the unmounts had nothing to do with it (the old
  matching gave `/dev/dm-4` for `/dm-4`). Fix: `disk_devs` reads the disk's
  devices from `/sys/class/block` (the disk, its partitions, down the
  `holders` links the LUKS mapping and kylin-vg's LVs, and those two by
  their `/dev/mapper` names as well), each with its major:minor and its
  node's name (the uevent's DEVNAME); `swaps_on` matches each swap of
  `/proc/swaps` by major:minor from `/sys` (of the kernel name of the node
  its path resolves to on the rescue, else of the path's last component, as
  for `/dm-4`) and gives `/dev/DEVNAME`, a real node, to swapoff.
  close_swap stops the bootstrap if `/sys` doesn't know the disk or a swap
  of it stays on; close_disk says what stays on and goes on to `vgchange
  -an` and `cryptsetup close`. zram0 is on no device of the disk. A test
  refuses `-l` with `-r` in any lsblk of the two scripts.
- **The awk.** `printf "...", NR > 1 ? "; " : "", ...`: in print's
  arguments a bare `>` is an output redirection. The rescue's awk said
  "syntax error"; mawk takes it as a redirection into a file named by the
  ternary. Fix: the ternary in parentheses (and `none` when no swap is on).
  The tests run that line under mawk and gawk (its output, and no file in
  the cwd), and check every awk program of the bootstrap and the
  rehearsal: no `>`, `<`, `|` or `?` at the top level of a print's
  arguments (but an explicit `> "/dev/stderr"`), and each parses under
  gawk. There was no other.

### Rehearsal nine

Rehearsal nine (8782eaef) passed the install: BKO-OPENKYLIN-INSTALL-OK, the
fstab right (no zram0 line), the disk closed, af_alg_restrict back. One check
failed: the rescue's swaps after the bootstrap were none, not `/dev/zram0
100`. host_swaps_back's `systemctl start dev-zram0.swap` said "A dependency
job for dev-zram0.swap failed", within seconds of z.sh's return.

- **The cause (inferred: the rescue's journal went with it, and its
  console has systemd's status lines only at boot and shutdown).** The
  failed dependency was the setup service, not `dev-zram0.device`: the
  failure came at once, not after a device job's 90 s, and the device stays
  ready unconfigured (the rescue's `99-systemd.rules` has no
  `SYSTEMD_READY=0` rule for zram, and at boot `dev-zram0.device` was found
  before the service set zram0 up). The service's `zram-generator
  --setup-device` writes zram0's `comp_algorithm` and `disksize`, which the
  kernel refuses (EBUSY) on a zram that is set up already, so zram0 was
  still set up: the reset of the service's ExecStop (`--reset-device`, a
  write to zram0's `reset`, refused while anything has the device open)
  hadn't taken. Why: `systemctl mask --runtime` reloads systemd, and a unit
  loaded masked has no unit file, so `dev-zram0.swap` had lost its
  `After=systemd-zram-setup@zram0.service` (the `BindsTo=` stays: it is the
  service's drop-in). host_swaps_off's `systemctl stop dev-zram0.swap` then
  stopped the swap and the service (BindsTo=) in one transaction with no
  order between them, and the service's reset ran while zram0 was still a
  swap. Rehearsal eight's stop, before the mask existed, had the order: the
  swapoff, then the reset. `systemctl unmask` reloads too (the start said
  nothing of a mask).
- **Fix.** host_swaps_off masks the unit first (as before), then turns the
  swap off by `swapoff` (the kernel's, done before systemd hears of it),
  then stops each unit `BindsTo=` it (`systemctl show -p BoundBy`): the
  setup service's stop, which systemd starts on its own once it sees the
  swap gone, waited for, so its reset comes after the swapoff. The setup
  service can't be kept running (its `BindsTo=` stops it whenever the swap
  goes, however it goes), so zram0 comes back the way it came at boot:
  host_swaps_back unmasks the unit (and runs `systemctl daemon-reload` if
  the unit still reads masked), clears the service's failed state, and, if
  the service is stopped and zram0 still set up (its reset refused: udev's
  blkid opens the device as the swapoff closes it, a narrow window), resets
  zram0 itself (`udevadm settle`, `zramctl --reset`, five tries); then
  `systemctl start dev-zram0.swap`: the service sets zram0 up anew (zstd,
  half the RAM up to 8 GiB, mkswap) and the unit's swapon gives it
  `Priority=100` and `Options=discard`, as at boot. This doesn't rest on
  how systemd orders the stop nor on whether the reset took. Then it checks
  each swap: on, with its priority, its unit and the units bound to it
  active. A swap with no active unit goes off by swapoff and on by `swapon
  -p` with its old priority, as before.
- **A failure to restore is loud but leaves a good install one.** Each
  shortfall is said with `!!!` and sets HOST_SWAPS_FAILED; the run goes on
  (the checks, the teardown), prints `BKO-OPENKYLIN-INSTALL-OK`, then says
  so once more and exits 3. The EXIT trap's run of host_swaps_back (on a
  failure, whose exit status stays) does the same checks. Before, a failed
  restore only warned and the exit was 0.
- The unit tests' stand-in models the rescue's systemd and zram as read
  from its layers (the generator run with `ZRAM_GENERATOR_ROOT`): the
  `BindsTo=` stop when the swap leaves `/proc/swaps`, the reset refused
  while zram0 is a swap or udev holds it, the setup refused on a zram set
  up, a masked unit's lost order and refused start, the reload of mask and
  unmask. It gives rehearsal nine's failure for the old order, and the old
  host_swaps_off and host_swaps_back fail the new tests.

### Rehearsal ten

Rehearsal ten (bd1965a2) is the first whole install that boots:
BKO-OPENKYLIN-INSTALL-OK, every rescue check, then the disk from NVRAM
(`\EFI\openkylin\grubx64.efi`) with the passphrase typed, root's SSH by
key 57 s after power-on, the layout, cipher, crypttab, user and no leak as
expected, `/run/ostree-booted` present; bs1-adopt passed twice, the second
changing nothing, the passphrase in neither log. Two checks failed.

**dnsmasq.service failed: stock, not the bootstrap's.** The harness saved
only `systemctl --failed` (no status, no journal), so the cause is inferred
from the squashfs (`unsquashfs -e` of the files below; the live root and
the commit's `/usr/etc` agree):

- dnsmasq 2.92-ok1 (the daemon package, not only dnsmasq-base) is in the
  ISO's manifest and installed in the commit, and enabled there:
  `/usr/etc/systemd/system/multi-user.target.wants/dnsmasq.service`, dated
  with the image build (2026-11-10). `/etc/dnsmasq.conf` is all comments,
  `/etc/dnsmasq.d/` has only its README, `/etc/default/dnsmasq` sets only
  CONFIG_DIR; the systemd-helper adds `--local-service`, no
  `bind-interfaces`. So dnsmasq binds port 53 on every address.
- systemd-resolved 259.5-ok1.5 is enabled (`sysinit.target.wants`), its
  `resolved.conf` empty and its only drop-in `00-disable-mdns.conf`, so its
  stub listener holds 127.0.0.53:53 and 127.0.0.54:53 (TCP and UDP) before
  dnsmasq starts (`After=network-online.target`). dnsmasq's wildcard bind
  then fails with "failed to create listening socket for port 53: Address
  already in use", the usual result of enabling both. The rehearsal's
  mounts show resolved running (`/run/credentials/systemd-resolved.service`).
  NetworkManager.conf sets no `dns=` (so no NM dnsmasq), and libvirt isn't
  installed.
- Nothing of the installer touches it (no `dnsmasq` or `resolved` in
  `/usr/share/kylin-os-installer`), and the bootstrap's
  `98zz-bko-backshot1` installs openssh-server (which doesn't depend on
  dnsmasq) and enables ssh and avahi-daemon only (avahi was enabled in the
  commit already, and uses 5353). None of this is hypervisor-specific:
  a stock install on bare metal (the A100 too) comes up `degraded` the same
  way.

Handling, as SteamOS's kdumpst-init (docs/design/steamos.md): the rehearsal
leaves the install as openKylin ships it and lists the unit as a known
stock failure, `KNOWN_FAILED` in openkylin-bootstrap-qemu.sh, each entry a
unit and the journal line of its known cause. dnsmasq is known only when
its own journal this boot has "failed to create listening socket ... Address
already in use"; failing for anything else, or any other unit failing,
is still a FAIL. Every boot now saves each failed unit's `systemctl status
--no-pager -l`, its `journalctl -b -u` and what listens on port 53 in
`NAME-failed-units.txt`, so the next run confirms the inference or shows
another cause. The restore judges will need the same line as known.

**The record: right as bs1-luks wrote it.** Got `family=A
generator=prebuilt volumes=`; the rehearsal expected
`generator=initramfs-tools volumes=nvme0n1p3_crypt:<uuid>:A`, which no
family-A record has ever held:

- `volumes=` is the list of volumes BackShot1 unlocks from the drive,
  `NAME:UUID:HOW` with HOW a family's way (S, D, E, B, P, K):
  bs1-unlock-key reads it in the initramfs, bs1-common's `unlock_mode` per
  volume. Family A unlocks none, so `luks_adopt` writes A's record with an
  empty list for every OS (`lk_record "$family" "$gen" "$fstype" ""`), and
  `unlock_mode` stops at `family == A` ("attended: REASON", each open volume
  typed). The volume was found: "the drive's key opens every LUKS volume on
  nvme0n1" is printed after `lk_luks_volumes` (blkid and lsblk on the disk,
  not crypttab) and a `--test-passphrase` of each. The volume loop runs
  for A too, but only to put A's reason in `unhandled`. There is no
  crypttab or `/etc`-overlay bug, and nothing in bs1-luks changes.
- `generator=prebuilt`: `lk_generator` returns it for any system with
  `/run/ostree-booted`, before it looks for any tool, to match holt's
  `initramfs_json` (on Bazzite the initramfs is the image's own). It is
  what the current bs1-luks rightly says; whether it should say
  initramfs-tools on openKylin is the proposal below.

After rehearsal ten the rehearsal expected, for family A, `family=A
generator=prebuilt volumes= label=mybig512 path=/backshot1/keys/disk-passphrase
fstype=xfs` and the reason `ostree (bko-holt load refuses LUKS there)`.
Since the family D change below it expects family D only.

#### Family D on openKylin's ostree (approved by the user 2026-12-13, done)

The proposal as written after rehearsal ten follows; "What was
implemented" after it says what bs1-luks does now.

What openKylin does (from the squashfs): its initramfs is made on the
installed system, by initramfs-tools, and that is how kernel updates work.

- `/usr/sbin/update-initramfs` is kylin's: when `/etc/ostree-release` and
  `/boot/ostree` exist, `set_initramfs` and `get_sorted_versions` take
  `BOOTDIR=/boot/ostree/<osname>-<bootcsum>` (osname from
  `/etc/ostree-release`'s `version=`, bootcsum from kylin's `ostree admin
  csum`) and write `initramfs-<k>.img` there, the file the BLS entries boot
  (`initrd /ostree/openkylin-0c11.../initramfs-7.0.0-4-generic.img` in
  rehearsal ten). The installer's `30update-initramfs` made the booting
  image that way.
- Kernel packages go in with apt on the booted system:
  `/etc/kernel/postinst.d/initramfs-tools` (update-initramfs into the
  bootcsum dir), then `zz-ostree-update` -> `ostree-update-kernel.py
  update`, which moves `/boot/vmlinuz-<k>` into the same dir and rewrites
  the booted deployment's `/boot/loader/entries/ostree-N.conf`.
  `/usr/sbin/ostree-update-initramfs.sh OS CSUM SERIAL BOOTCSUM` makes a new
  deployment's image by `chroot DEPLOY mkinitramfs` and copies it into its
  bootcsum dir.
- `/etc` and `/usr` are kylin's overlays (`ostree/pkgs/ovl-<deploy>/
  {etc,usr}-ovl`, upper `*-tmpupper`), writable; `system-layer` empties the
  tmpupper dirs only after a maintenance-mode switch (`SwitchState`), so
  bs1-adopt's crypttab line, its initramfs-tools hook and
  `/usr/local/lib/backshot1/unlock-key` last across ordinary boots.

So family D works there as on Debian: crypttab's keyscript, the hook, and
`update-initramfs -u -k all` writing the image that boots. What bs1-luks
would change, each in a small hunk:

1. `lk_generator`: on an ostree-booted system, `initramfs-tools` when the
   system's update-initramfs is ostree-aware (it writes under
   `/boot/ostree/`: `grep -q /boot/ostree "$(command -v update-initramfs)"`)
   and the booted BLS entry's initrd (the entry whose `options` carry
   `/proc/cmdline`'s `ostree=`) is an `initramfs-<k>.img` in
   `/boot/ostree/<osname>-<bootcsum>/`; `prebuilt` otherwise, as now.
2. `luks_adopt`: the `/run/ostree-booted` -> A line becomes
   `ostree-booted && gen != initramfs-tools`, so openKylin falls to the
   `initramfs-tools) family=D` arm. Its reason stays for the rest.
3. Nothing else: `lk_remake initramfs-tools` is already `update-initramfs
   -u -k all`; `lk_check` reads the images written since its stamp in
   `/boot` (maxdepth 5 reaches `/boot/ostree/openkylin-<bootcsum>/`), not
   `lk_current_image`, which only mkinitcpio uses (so the `.kylin-post-
   actions` `/boot/initrd.img-<k>` does no harm); `--luks-off` remakes the
   same way. The rehearsal's family D branch already checks the BLS entry's
   image, then boots with the drive and nothing typed, and without it.
4. Tests in test_bs1_luks.py: the path `/run/ostree-booted` and the
   update-initramfs lookup made overridable (as `LK_CMDLINE` is), then an
   ostree root with kylin's update-initramfs and a `/boot/ostree` BLS entry
   gives D, and one with Debian's or dracut gives A.

Risk to the other ostree systems, the only ones this touches: every one
now family A by the ostree line. Bazzite and the Fedora atomic desktops use
dracut, have no `update-initramfs`, and their initramfs comes with the
image: `lk_generator` still says prebuilt, so A as before (and Bazzite has
no LUKS, so it never gets this far). An ostree Debian derivative with
stock initramfs-tools (writing `/boot/initrd.img-<k>`, which ostree's
entries don't boot) fails the `/boot/ostree` test and stays A. SteamOS and
the ABRoot and sysupdate systems aren't ostree-booted and don't reach the
line. So low, if the test is on kylin's ostree-aware update-initramfs and
the booted entry, not on `ID=openkylin`.

Risks on openKylin itself:

- Both deployments share the bootcsum dir (rehearsal ten: `.0` and `.1`,
  one `initramfs-7.0.0-4-generic.img`), so the rollback boots the
  BackShot1 image too. Harmless on the testbed; `--luks-off` undoes it.
- An image upgrade (a new commit, kylin's updater) makes the new
  deployment's image in a chroot of its checkout, whose `/etc` and `/usr`
  aren't the booted overlays: if crypttab's keyscript line is there but
  `/usr/local/lib/backshot1/unlock-key` isn't, cryptroot's hook only warns
  (`copy_exec`), the image names a keyscript it lacks, and that boot can't
  open the volume (no prompt: the keyscript replaces it). Not seen yet; BackShot1 doesn't upgrade the OS between baseline and
  restore, and the rehearsal's second deployment came from the install.
- The bootcsum no longer matches the image's checksum. ostree doesn't
  recheck it (it only names the dir), and kylin's own update-initramfs does
  the same on every kernel update.

What it gives: on the A100, the installed openKylin unlocks
`nvme0n1p3_crypt` from mybig512 with nothing typed, so BackShot1's boots
(the baseline, bs1-verify, check-boots) run unattended, with the typed
prompt after `LUKS_WAIT` without the drive. It doesn't lift the restore
blocker by itself (bko-holt load then refused ostree with LUKS and LVM;
lifted for openKylin since, "bko-holt support" below);
`/boot`, with the BackShot1 image, is in the backup, and the restore's
boot stage remakes nothing on ostree, so a restored system would unlock
the same way once load takes it.

**What was implemented** (2026-12-13, the user's approval of the above).
The rule is the capability, never `ID=openkylin`:

- `lk_ostree_ith` (new) is true when `update-initramfs` is on PATH and its
  text has `/boot/ostree` (kylin's ostree-aware one), and
  `lk_ostree_initrd` (new) finds the booted entry's image: the
  `/boot/loader/entries/*.conf` whose `options` carry `/proc/cmdline`'s
  `ostree=` word exactly, its `initrd` (relative to /boot, `/boot/`
  prefix or not) `/ostree/OSNAME-*/initramfs-*.img` with no deeper
  directory and no `..`, OSNAME taken as kylin's update-initramfs takes it
  (`/etc/ostree-release`'s first `version=`, up to its colon), and the
  file there. With no ostree-release, no matching entry, an image
  elsewhere or missing, it's false.
- `lk_generator`: on an ostree-booted system, `initramfs-tools` when
  `lk_ostree_ith`; `prebuilt` otherwise, as before. luks_off and
  lk_sysupdate read the same generator, so `--luks-off` remakes by
  update-initramfs too.
- `luks_adopt`: the ostree line is `lk_ostree && gen != initramfs-tools`
  (family A, the same reason, for every other ostree system), so openKylin
  falls to `initramfs-tools) family=D`.
- `lk_check`, family D on ostree: besides the images written since the
  stamp each having the keyscript and the record (the early volume's
  check, as on Debian), the booted entry's image must be one of them;
  if update-initramfs wrote anywhere else (a bootcsum dir other than the
  one the entry names), adopt fails and puts everything back (luks_off).
- `lk_early` also reads `/sysroot`'s source on ostree, so the volume
  counts as the initramfs's even if `/` and `/usr` are kylin's overlays
  and no swap is on (rehearsal ten had the swap LV on, which was enough).
- `/run/ostree-booted` and `/etc/ostree-release` are `LK_OSTREE_BOOTED`
  and `LK_OSTREE_RELEASE`, for the tests (as `LK_CMDLINE` is);
  `lk_ostree` tests the first.

Tests: test_bs1_luks.py `OstreeGenerator` (openKylin gives
initramfs-tools; `/boot/ostree/...` entry paths; Bazzite's dracut, Debian's
update-initramfs, no update-initramfs, no ostree-release, another OS name,
the booted entry's image elsewhere or missing, no matching `ostree=`, a
`..` path all give prebuilt; `lk_early` and `/sysroot`) and `AdoptOstreeD`
(family D's crypttab line, record, keyscript and hook; a second run
changes nothing; `--luks-off` puts it all back and remakes; an
update-initramfs that doesn't rewrite the booted image, or an image
without the keyscript, puts everything back; dracut's ostree and stock
initramfs-tools on ostree stay family A with `generator=prebuilt`, crypttab
untouched). test_openkylin_bootstrap.py checks the rehearsal's record and
`OSTREE_INITRD` against bs1-luks's own functions on a fake of rehearsal
ten's boot.

The rehearsal (openkylin-bootstrap-qemu.sh) now expects `family=D
generator=initramfs-tools volumes=nvme0n1p3_crypt:<uuid>:D
label=mybig512 path=/backshot1/keys/disk-passphrase fstype=xfs`, the booted
entry's initramfs under `/boot/ostree/openkylin-*/` with the keyscript, the
record and xfs, its `cryptroot/crypttab` naming the keyscript; then, as
before for D, the openkylin-drive boot (nothing typed, `UNLOCK=drive`) and
the openkylin-nodrive boot (typed after the keyscript's wait,
`UNLOCK=attended`). Not yet rehearsed: whether kylin's `ostree admin csum`
names the bootcsum dir the booted entry loads (else adopt puts everything
back, by the check above), that cryptroot's hook copies the keyscript from
`/usr/local` through kylin's overlay, and the keyless and fallback boots
themselves.

The risk stays: an OS image upgrade (a new commit, kylin's updater) builds
the new deployment's initrd in a chroot of its checkout, without
bs1-adopt's changes (see "Risks on openKylin itself" above); run
`bs1-adopt --luks-off` before such an upgrade, or bs1-adopt again after.

### Rehearsal twelve (2026-12-13): PASS

Chopin, `/bkoscratch/openkylin-wt/reh12`, commit af8b550b. Every check
passed (53 ok, no FAIL): BKO-OPENKYLIN-INSTALL-OK; the first boot from NVRAM
(Boot0002, `\EFI\openkylin\`) with the passphrase typed, `/sysroot` on
kylin-vg's root LV in `nvme0n1p3_crypt`; bs1-adopt twice, recording
`family=D generator=initramfs-tools volumes=nvme0n1p3_crypt:<uuid>:D
label=mybig512 path=/backshot1/keys/disk-passphrase fstype=xfs`, with the
booted entry's initramfs under `/boot/ostree/openkylin-*/` holding the
keyscript, the record and xfs; the openkylin-drive boot with nothing typed
(`UNLOCK=drive`); the openkylin-nodrive boot typed after the wait
(`UNLOCK=attended`); the passphrase in no file. The only failed unit at each
boot was the stock dnsmasq.service, for its known cause. So kylin's
`ostree admin csum` does name the booted bootcsum dir, and cryptroot's hook
does copy the keyscript through kylin's overlay. (Rehearsal eleven never
ran: it waited for room on Chopin's /bkoscratch, which earlier rehearsals'
disks had filled, and was stopped.)

Still open before BackShot1 can pass: bko-holt support is in (below,
"bko-holt support"), but HoltTest1 hasn't run it. /backup is backed up
(the user's decision, 2026-12-13: the dump's mount hint, "bko-holt
support"). The A100 run is not done; it needs the user's go-ahead.

## bko-holt support (2026-12-13, os/openkylin)

`holt/src/osrel.rs` takes `ID=openkylin` with `VERSION_ID` 3.0 ("openKylin
3.0"; not 2.x, never checked, nor a 4 until one shows). The dump reads it as
any ostree system (`boot.ostree`: stateroot `openkylin`, deployments `.0`
and `.1`, `/boot/loader -> loader.0`, entries `ostree-{1,2}.conf`), plus one
new field: `boot.ostree.update_initramfs_ostree`, true when
`/usr/sbin/update-initramfs` writes under `/boot/ostree` (kylin's
ostree-aware copy; `src/ostree.rs`). The scenario is
`holt/src/scenarios/openkylin.rs`, built from rehearsal twelve's system
(nvme0n1, the SM4 container, kylin-vg's four LVs, kylin's overlays, family
D's crypttab).

**What was lifted.** `src/load/ostree.rs` refused every ostree system with
LUKS or LVM. It still does, unless `update_initramfs_ostree` is true and
os-release's `ID` is `openkylin` (another ostree system with an
update-initramfs like kylin's is untested, so refused as before):

- **LUKS.** The container is made again as on any other system:
  `cryptsetup luksFormat` with the source's UUID, cipher
  (`sm4-xts-plain64`), key size (256), sector size, data offset, PBKDF
  (argon2id, its memory, threads and iterations), hash, metadata and
  keyslot area sizes; `luksHeaderRestore` instead when `--luks-header-dir`
  kept the header. The boot stage on ostree remakes nothing (no chroot, no
  initramfs, no GRUB), and needs to: the initramfs under
  `/boot/ostree/openkylin-<bootcsum>/` comes back byte for byte with /boot,
  with initramfs-tools' cryptroot, its crypttab (by PARTUUID, which sfdisk
  keeps) and, under family D, BackShot1's keyscript inside it. So it opens
  the new container as it opened the old one. No AF_ALG change: the
  rescue's cryptsetup 2.8.7 writes the keyslot through its temporary
  dm-crypt mapping, under `af_alg_restrict` 1 (rehearsal four, "SM4 on the
  BackOtter rescue" above); restore has no `luksAddKey` on ostree.
- **LVM.** `pvcreate --uuid ... --restorefile` and `vgcfgrestore` as on any
  other system, so the VG and LV names and UUIDs (and `/dev/mapper/kylin--vg-*`)
  are the source's. openKylin has no devices file (lvm.conf's
  `use_devicesfile` is commented out); a devices file, where one exists,
  comes back as restored, in the deployments' etc and in the initramfs
  (initramfs-tools' lvm2 hook copies /etc/lvm), which nothing remakes.

**What stays refused there**, each with its reason in the plan's problems:

- a crypttab key file (key field other than `none`/`-`): the boot stage adds
  no keyslot for it, and on ostree it is in a deployment's etc or kylin's
  overlay layers, not at its path in the restored tree; so is mkinitcpio's
  encrypt-hook key file (FILES=), whose keyslot would be load's temporary
  key, which nothing replaces;
- a crypttab device that isn't named by `UUID=`, `PARTUUID=`,
  `PARTLABEL=` or `LABEL=` (or their /dev/disk/by-uuid, by-partuuid,
  by-partlabel, by-label links), nor by a logical volume's path of the
  layout (`/dev/VG/LV`, `/dev/mapper/VG-LV`; vgcfgrestore keeps the names,
  sfdisk the partition's UUID and name): the initramfs's crypttab comes
  back as it was, and `/dev/nvme0n1p3` or a `/dev/disk/by-id/` link names
  the source's hardware;
- `tpm2-device=`, `fido2-device=`, `pkcs11-uri=` in crypttab, and any LUKS2
  token on a container: a token's unlocking on ostree is untested;
- no `cryptsetup-initramfs` among the packages: no cryptroot to open the
  container;
- every ostree system whose update-initramfs doesn't write under
  /boot/ostree (Fedora's atomic desktops, Bazzite: the image's own dracut
  initramfs, `rd.luks.uuid=` and `rd.lvm.lv=`; docs/design/bazzite.md);
- the rest as before: BIOS boot, composefs `verity`/`signed`, required
  fs-verity, no separate /boot, no `/` in fstab.

**MODULES=dep and the target's transport.** kylin's initramfs.conf says
`MODULES=dep` (the dump's `boot.initramfs.modules` is MODULES as
mkinitramfs has it, by openKylin 3.0 SP1's /usr/sbin/mkinitramfs:
initramfs.conf, then /usr/share/initramfs-tools/conf.d less the names
/etc's has (`[ -e ]`, which follows links: a dangling one masks nothing),
then /etc/initramfs-tools/conf.d, of both the files `maybe_add_conf`
takes (its two greps' name filter, line by line, `[[:alnum:]]` as the C
locale's; there by `[ -e ]`; not a directory), then
/usr/share/initramfs-tools/conf-hooks.d (any name, there, not a
directory), each in name order (bytes), the last assignment winning, an
expansion or command substitution kept as written, not run; on ostree
read through the running /etc, the deployment's with kylin's overlay;
COMPRESS the same way; no corpus system sets either in conf.d, and golden
plans come from the stored dumps): the image has the storage drivers of the disk it was made on
(`nvme` on the A100), and on ostree nothing remakes it. Wherever
`update_initramfs_ostree` is true and the dump's `boot.initramfs.modules`
is `dep`, each target's transport (`Mapping::transports`, from the target's
`BlockDev::transport` when load maps the disks) must be its source disk's
(`storage.disks[].transport`): NVMe to NVMe (the A100) and virtio-blk to
virtio-blk (HoltTest1's guest, built on virtio) pass; NVMe to virtio-blk or
to SATA is refused, as is a target or source whose transport can't be told.
The problem says what to do: restore to a disk on the source's transport,
or set `MODULES=most` on the source, run `update-initramfs -u` and back up
again. SATA, SCSI, USB and MMC name a bus, not the controller's driver
(ahci or ata_piix, uas or usb-storage, an HBA's), which the dump doesn't
record: same to same passes with a note.

**The cipher, tried before the disk is written** (any system, not ostree
only). For every LUKS container on a disk being restored whose cipher isn't
AES and that was open at the dump (load makes nothing on one that was closed),
the partition stage first makes a throwaway container of that cipher,
key size and (LUKS2) sector size in `/run/bko-holt/cipher-probe.img`
(`luksFormat` with PBKDF2 at 1000 iterations, `open`, `close`), before any
wipefs or sfdisk, and stops with "the rescue can't use the LUKS cipher ..."
if the rescue's kernel or cryptsetup can't; a `close` that fails says so
instead. LUKS2 with integrity (authenticated encryption) gets a note and no
probe (it would need `--integrity` and a dm-integrity format of its own),
as does a LUKS version other than 1 or 2, which never reaches the shell.
Not `cryptsetup benchmark`: that goes through AF_ALG only, which `af_alg_restrict` 1 refuses for SM4 on the rescue's 7.3 kernel,
where luksFormat and open fall back to dm-crypt ("SM4 on the BackOtter
rescue" above). AES layouts get no such step: every golden plan is
unchanged.

**Two smaller changes** the plan needed (both in `src/load/`):

- **/var.** openKylin's installer moves the deployment's /var to the root
  LV's top-level `/var` and binds it; there is no fstab /var. The boot
  stage's log now goes into the physical root's directory the running /var
  was bound from, when the dump's /var mount is an alias of
  `storage.physical_root` on the same device (here `/var` at the target's
  top); else, as before, into the stateroot's var. Kinoite's /var is a
  subvolume of its own and is unchanged.
- **`/data` with fstab type `none`.** kylin's fstab names `/data`
  (`/dev/mapper/kylin--vg-data`) with type `none`, options `rw,relatime`,
  not a bind; `mount -t none` fails on the rescue. A type-`none` line
  without `bind`, `rbind` or `move` is now mounted for the restore with the
  file system the dump found on its device (ext4), with a note; fstab comes
  back as it was. No corpus system had such a line, so no golden plan
  changed. `/home` and `/root` are binds from /data (aliases) and aren't
  mounted by the restore.

**/backup** (`/dev/mapper/kylin--vg-backup`, ext4 `KYLIN-BACKUP`,
fstab `noauto`; the user's decision, 2026-12-13: back it up). The
installer's `set_backup` puts `backup/current` and `backup/snapshots` there
(and `/etc/.bootinfo` names it by UUID), and kylin's backup tool writes its
backups there. On openKylin only (os-release `ID=openkylin`), when fstab
mounts /backup `noauto`, its device resolved, nothing mounts the file
system and no source has /backup already, dump adds a backup source at
`/backup` with no `from` and the read-only mount a backup makes there
(`src/report/sources.rs` `kylin_backup`: `bko-holt ro-mount
/dev/mapper/kylin--vg-backup /backup`, as ABRoot's init LV has); under
`--only-disk`, only when the backup LV's disks are all named. load
mounts it from fstab for the restore (`noauto` isn't a mount option), so
its files come back on the backup LV. BackShot1: bs1-common's
`check_coverage`, which ran before the dump and stopped on it ("isn't
mounted, so it wouldn't be backed up"), takes openKylin's noauto /backup
when it has no layout yet; once the layout is there, bs1-backup's
openKylin step (at the top level, before `space_in_use`, as ABRoot's and
SteamOS's) runs `kylin_backup_hinted`, which mounts it under `RO_MOUNTS`
as the layout's hint says and stops the run when the layout has none,
then `check_coverage`; `make_tree` calls it again (nothing to do then).
The review of 8bae30be/578e65dc found that the first version called it
inside `space_in_use`, whose `$(...)` took mount_hints' and must's output
for the number, so phase 1 always stopped there (fixed; test_bs1_openkylin.py
runs the room count with hints that print, check_coverage's openKylin arm
and the step).

**Mount points the physical root lacks** (answered 2026-12-13 from the
installer's scripts, kylin-os-installer in the ISO's squashfs,
chopin:/bkoscratch/rebuild-inputs/openkylin3sp1/x/). The physical root
(the root LV, `storage.physical_root` /sysroot, on which load mounts
fstab's tree and BackShot1's tree binds it) is the squashfs's `sysroot/`
rsynced to /target (16copy-basic-filesystem:316): `boot dev etc home
ostree proc root run sys tmp`, no `data`, no `backup`. Then
16copy-basic-filesystem makes `/target/var` (:442), makes `data` in the
deployment only (`[ -d $new_root/data ] || mkdir $new_root/data`, :410,
`$new_root` the rbound deployment), and, when the installer made the
backup LV (`part-backup`), `backup` in both the deployment and the
physical root (`mkdir $new_root/sysroot/backup`, :479, with the root LV
mounted at `$new_root/sysroot`, :458), binding the backup LV there for
`set_backup` and genfstab (whose /backup line comes from that bind).
13mount-target's own `mkdir -p /target/data` and `/target/backup` are
commented out. So the physical root has `backup` and not `data`:
fstab's /data is the deployment's. Without a fix BackShot1's `make_tree`
died at `mount --bind /data $TREE/data` (no mount point in the read-only
bind of /sysroot), and load's `mkdir -p /mnt/bko-target/data` left a
`data` directory in the restored physical root that the source hadn't.
Now:

- dump (openKylin only): `boot.ostree.mount_points_absent`, the backup
  sources' paths right on the physical root (no other source but `/`
  holds them) that /sysroot has no directory at: `["/data"]` on an
  installed system (`/backup` too if its directory were gone);
- load (openKylin only, `src/load/ostree.rs` `absent_mount_points`): the
  mount stage makes the directory, the parent's (the target root's) atime
  and mtime put back, and mounts as before; both steps pass once the boot
  stage has run on the restored tree (`boot.done`, and the target holds
  `ostree/repo/config`), so a mount stage run again then (Go on's open,
  mount, close) leaves no /data behind, while a `boot.done` left from an
  earlier load in the same rescue session (only the restore stage removes
  it) passes nothing on a new, empty target (`ostree_absent_mount_cmds`;
  the mount stays `mount`'s words, run by `sh -c '...; exec "$@"'`, which
  the kernel's filesystem check, kernelfs.rs, sees through
  `Cmd::mount_argv`); the boot stage's last steps, right after its atimes
  are put back, unmount it and `rmdir` it, the parent's times put back as
  the restore set them (a failed put-back fails the stage); the restore
  stage first checks each is mounted (a restore run again after the boot
  stage would put /data's files into the root LV); `status` counts them
  as done once the boot stage ran on the restored tree (the same rule);
  a note in the plan says so. The restored system's `/var/log/bko-holt`
  doesn't show the unmount and `rmdir`: the log is copied there earlier
  in the stage (`log_copy`), and those steps are in the rescue's
  `/run/bko-holt` log only;
- BackShot1 (`ostree_mount_points` in bs1-common, from `make_tree`):
  each listed path made in the running physical root (/sysroot, mounted
  rw on rehearsal twelve's system; the run stops if it can't) before the
  binds, the root's atime and mtime put back, and
  taken away again by `drop_tree` (times put back), as `rawpart_stage`'s
  mount points; the backup's tree then has `data/` as /data's root,
  restored onto the data LV's root. Each one made is recorded in the
  run's `tree-made.tsv` (its path, and its inode and birth time,
  `stat` `%i:%.9W`, which a reboot and a write into it keep) before anything
  is bound on it; `drop_tree` takes its line out once it's gone, and fails
  (said; the run's exit status 1, by the EXIT traps' `drop_tree || exit
  1`) when one stays or its parent's times weren't put back. The next run
  of the same distro (bs1-backup before its dump, bs1-verify before its
  own; only `runs/<distro_name>-<stamp>/tree-made.tsv` is read, so one
  OS's record never stops another's run) removes a recorded leftover that
  is still the directory made, empty and not mounted on, the parent's
  times kept, and says so (`tree_made_leftovers`); one gone is only taken
  off the record. Any other that is still there stays, stays recorded,
  and is said, FAILED, naming the record file and the line to delete by
  hand once the directory is checked (and removed): one not empty or
  mounted on, one that isn't the directory made (another inode or birth
  time, or not a directory), one whose record has no birth time
  (`ino:0.000000000`, an ext4 of 128-byte inodes or no statx: an `rmdir`
  and a `mkdir` may get the inode back, so a stranger would match; never
  removed), and one in 10d2176c's old `%d:%i:%Z` form (dropped, and said,
  if its path is gone). Then bs1-backup stops before its dump (a source
  still carrying a harness's directory isn't backed up: the dump would list
  /data as there, the restore make it again with a new inode and birth
  time, and bs1-verify blame the restore); bs1-verify stops with no RESULT
  (bs1-list: "restored, not verified"), no verdict on the restore, to run
  again once the record is cleared (a /data the restore left is then the
  mount points' check's FAIL). bs1-verify stops (RESULT FAIL) unless the
  restored system's own dump
  lacks the same mount points as the backup's layout
  (`ostree_absent_same`: a /data load left would show nowhere else), and
  counts `drop_tree` as a check before its RESULT.
- HoltTest's vm-mount makes the same missing mount points in a throwaway
  snapshot of the root on both sides (source and restored), so its
  fsmeta of `/` compares like with like, and says which it lacks on a line
  of its own; ht1.sh's verify fails unless the restored side's line is the
  source's (`kylin_lacks_check`; both in `# t2-only: kylin` blocks).

The review of b65a43bc/dc643a2d found: the boot stage unmounted /data
first, before the restore stage's atimes listing was compared, so every
directory on the data LV kept the atime that listing gave it (fsmeta
"atime (dirs)"): the unmount and `rmdir` are now the stage's last steps,
after the atimes are put back. A mount stage run after the boot stage
(Go on after a close, or after a boot stage that failed past its rmdir)
made /data again with the root's mtime bumped: it now passes /data once
the boot stage ran, and keeps the root's times when it makes it. Nothing
compared the restored root's missing mount points with the source's
(bs1-verify's and ht1.sh's checks above), BackShot1's record of what its
tree made was in memory only (`tree-made.tsv`), status's rule had no
test, and conf-hooks.d and `[ -e ]`'s link-following were missing from
the MODULES read.

The review of 2a3c44ba/10d2176c found: a `boot.done` left from an earlier
load in the same rescue session (format never removes it, partition only
under `--json`) made the mount stage pass /data on a new, empty target,
the restore's guard then failing with a misleading message, and status
calling the mount stage done: both now also need the restored tree's
`ostree/repo/config`. BackShot1's record named a directory by `%d:%i:%Z`,
which a reboot (the dm minor) or a write into it changes, and a mismatch
was dropped silently: now inode and birth time, and a mismatch is kept
and fails. bs1-verify's `--boot` branch counted a `drop_tree` that had no
tree to take away (removed). `initramfs_conf_name_taken` reads
`[[:alnum:]]` as the C locale has it; mkinitramfs's greps run in the
system locale (zh_CN.UTF-8 here), which also takes non-ASCII letters: no
package names a conf.d file so.

The review of 806f4922 found: a leftover `tree_made_leftovers` kept
(not empty, or mounted on) let bs1-backup go on, so the dump listed
/data as there and bs1-verify later failed the restore for it; FAILED
lines named no record file; 10d2176c's `%d:%i:%Z` records never
matched; a record with no birth time could match a stranger; and every
distro's runs' records were read. All five are fixed as described above.

**Restore output for other systems** is unchanged: the new dump field is
one more key; the /var rule needs /var to be the physical root's alias; the
`none` rule touches only lines that could never mount before; the
transport rule needs `update_initramfs_ostree` and `MODULES=dep`; the
cipher step only a cipher that isn't AES; the /backup source and
`mount_points_absent` only openKylin; the golden plans pass unchanged.

**Open** (not changed here):

- **kylin's overlays** (`ostree/pkgs/ovl-<deploy>/{etc,usr,var}-ovl/`,
  `*-upper`, `*-lower`, `*-tmpupper`, `*-work`, mounted `uuid=on`) come back
  as files under `/`: whiteouts, `trusted.overlay.*` xattrs and all, byte
  for byte. No `index=` shows in the mount options; if the kernel's default
  were index on, the restored upper roots' `trusted.overlay.origin` would
  name the source's inodes and the mount would fail with ESTALE, as on
  SteamOS (`src/ovlorigin.rs`, which runs only on SteamOS). Likewise
  `metacopy`: an upper file that is a metacopy (its data in a lower,
  `trusted.overlay.metacopy` and `trusted.overlay.redirect`) comes back
  with those xattrs, and reads its data only if the lower it names is
  where the redirect says. HoltTest1's boot of the restored disk settles
  both.

### What HoltTest1 must check

Beyond ht1.sh's usual checks (fsmeta, judge, the restored disk booting
alone through the source's NVRAM entry):

- the container's `luksDump` as the source's: cipher `sm4-xts-plain64`,
  key size, UUID, argon2id's cost; the restore on the rescue under
  `af_alg_restrict` 1 with `sm4_generic` loaded by the kernel's autoload
  (`crypto-sm4`), not by hand (rehearsal four loaded it by hand first);
- the restored disk asks for the passphrase (cryptroot, behind Plymouth)
  and boots the booted deployment (`ostree=` of `ostree-2.conf`), kylin's
  /etc, /usr and /var/lib overlays mounted, no failed unit but the known
  dnsmasq;
- `/data` mounted ext4 from kylin-vg's data LV, `/home` and `/root` bound
  from it, `/var` the root LV's top-level var with the load log in
  `/var/log/bko-holt`;
- kylin-vg's VG and LV UUIDs as the source's; swap on the swap LV
  (`resume=UUID=` in the entry);
- fsmeta over `ostree/pkgs/ovl-*`: whiteouts and `trusted.overlay.*` the
  source's;
- the kernel's overlay defaults on the source and on the restored system,
  `/sys/module/overlay/parameters/index` and `.../metacopy` (`Y`/`N`), in
  the run's record; with either on, that kylin's /etc, /usr and /var/lib
  overlays mount on the restored system (no ESTALE), and that every upper
  file with `trusted.overlay.metacopy` (`getfattr -R -m
  trusted.overlay.metacopy` over `ostree/pkgs/ovl-*`) is readable whole
  through its mounted overlay, its bytes the source's;
- `/backup`: the dump's mount hint for it, the backup's files under it,
  and after the restore the backup LV (UUID and label the source's)
  holding them, compared by fsmeta and judge like any other file system;
- the plan has no MODULES=dep problem (source and target both virtio-blk
  for the guest; both NVMe on the A100) and, before the first wipefs, the
  partition stage's SM4 cipher step, which passes on the rescue under
  `af_alg_restrict` 1.

### HoltTest guest

**The exception (user, 2026-12-13).** An OS branch adds no farm guests
(docs/os-branches.md). As for AlmaLinux ("HoltTest guest" in
docs/design/alma.md), the user allowed one: an `openkylin` guest for
HoltTest1, built on ONE farm host and kept there, not put in the vm-store
(no `vm-store publish`, no other host's copy). It is the installer's system
as `openkylin-bootstrap.sh` leaves it, booted once. Since 2026-12-26 it is
also a regular HoltTest2 source ("In Test2", next); it is still not
published, and only Chopin has it.

**In Test2 (user, 2026-12-26).** After os/openkylin was merged (884c04dd8)
the user asked for openKylin as a regular HoltTest2 guest: the cell
`holt:openkylin`, family Obscure (HoltTest1's 1Obscure). Only this default,
encrypted guest; `openkylin-custom` (below) stays a by-hand HoltTest1 guest.

- **HoltTest2 only.** in-guest.sh has no update path for kylin's ostree, so
  guest/spec.json lists the guest as excluded and GuestTest2 has no cell for
  it. Whether to add one is under discussion with the user.
- **Not published.** The guest is in Chopin's `~/backotter-work/vms/openkylin`
  alone (a 29.7 GB qcow2), so the cell runs on Chopin alone. `vm-store publish`
  needs the user's OK. rebuild-one.sh has no recipe for it: "How it is
  built", below, makes it again.
- **HoltTest1 oky3** (Chopin, 2026-12-13): RESULT PASS, fsmeta 0
  differences (34,357 from the boot stage), dumps 0 differences of 1184
  fields, both deployments booted as the source's; the user approved
  openKylin's restore output 2026-12-21. It took 6057 s (source 142, backup
  2727, rebuild 707, verify 2480) with a disk peak of 28.7 GiB and 3.6 GiB of
  anonymous memory: estimates.tsv's and ram-sizes.tsv's rows (D 32, M 9). D is
  over the big hosts' RAM-disk ceiling (29), so the cell works on
  `/bkoscratch`.
- **What its key covers.** The code for this guest in ht1.sh, vm-mount and
  vm-umount is in `# t2-only: kylin` and `# t2-only: luks-vm` blocks, which
  no plain cell keys, so that a change to them re-keys no other guest. Its
  holt/spec.json entry names those blocks (`only:PATH#NAME[,NAME...]`,
  `keys.only_blocks`), vm-luks-vm and vm-luks-nbd.py: a change to any of
  them makes `holt:openkylin` due, and no other cell. A name with no block
  is an error of check-manifests.py, and a row made then doesn't count. The
  entry also names rescuer-uefi.qcow2, the helper VM's and load's rescuer
  (the BIOS rescuer's kernel isn't known to have SM4), so a host without it
  takes no cell.
- **Held** in holds.json until its first HoltTest2 PASS gives
  holt/tests/corpus its dump. The first run is the owner's, under the farm
  claim: `T2_UNHOLD=openkylin testvm/test2/t2 HoltTest2 openkylin --hosts
  chopin`. Then the corpus dump (corpus README, "Adding a source"), the
  measured peak in ram-sizes.tsv, and the hold's line out.
- **Checks every run must report.** A run that says nothing of a check is a
  PASS like any, so ht1.sh's `ht_always` lists the PASS lines a guest's run
  always has, and a run with no FAIL that lacks one ends as a harness failure.
  openKylin's two are the restored disk's boot through the source's NVRAM
  entry and ostree's restored rollback boot. They are in a `# t2-only: kylin`
  block after `ht_always`, so that they key this cell alone, and hold from the
  first run on. They hold openkylin-custom's by-hand runs too: ht1.sh takes the
  same steps for both, and oky3 and okc1 both reported the two lines.
- **A block renamed by mistake.** check-manifests.py refuses a `# t2-only:`
  name that is no variant's, that no `only:` item names for that file and that
  isn't in its list of by-hand names (`BY_HAND`); test_vm_luks_vm.py counts the
  blocks of each file.
- **Open.** A `+img` run can't work: ht1.sh sets up no helper VM for
  `HT_VARIANT=img`, and runs it in the RAM disk only, where D 32 has no room
  (rescuegrind/img-wide.tsv lists the source as wide, as it does every
  source of its kind).

**How it is built.** `GUEST_OUT=DIR openkylin-bootstrap-qemu.sh TEST_IMG ISO
WORK_DIR [PORT]`, DIR `~/backotter-work/vms/openkylin` on that host. It is
the rehearsal's install (the same `openkylin-bootstrap.sh`, z.sh and
scripts, the same serial checks), with these differences:

- **The disk is virtio-blk** (`TARGET_BUS=virtio`, GUEST_OUT's default;
  NVMe is refused with GUEST_OUT): `/dev/vda`, partitions vda1 to vda3, so
  10partition-efi's mapping is `vda3_crypt` and crypttab says so; serial
  `BKOOKYTEST` on the virtio device, still 96 GiB. The installer sets
  `MODULES=dep`, so an NVMe install's initramfs has no `virtio_blk`, and
  ht1.sh boots every guest on virtio. `openkylin-bootstrap.sh` needed no
  change: it finds the disk by its serial whatever its bus (a virtio disk's
  `TRAN` is empty, not `usb`), and names its partitions and mapping as
  10partition-efi does (`map_name`, `part`).
- **The firmware is vm-run's `--uefi --no-secure-boot`:** `OVMF_CODE_4M.fd`
  on a plain q35 (no SMM), with `OVMF_VARS_4M.fd`'s store, for every boot,
  so grub-install's "openkylin" entry is made in the store ht1.sh boots the
  guest from.
- **The boots:** rescue and the install as in the rehearsal (8 GiB, the
  stick, the disk and the fake mybig512); then `openkylin` with the disk
  alone and the guest's 8 GiB (vm-run's `--memory 8192`: argon2id's 1 GiB
  at the unlock, and UKUI), the passphrase typed, with the rehearsal's
  checks of the installed system (layout, cipher, LVs and labels, mounts,
  crypttab, no installer package, the user, no leak). No bs1-adopt, no
  openkylin-drive or openkylin-nodrive boot: BackShot1 changes the system,
  and HoltTest restores the installer's.

When every check passes and systemd powered the guest off by itself, it
reads the store back (virt-fw-vars, where installed: an entry for
`\EFI\openkylin\grubx64.efi` on a partition, which is ht1.sh's
`GV_ENTRY`). It then makes DIR as `DIR.part` and renames it. It refuses a
DIR or `DIR.part` that exists, or a `TARGET_BUS` other than virtio, before
it makes anything. DIR holds what ht1.sh reads of a guest's folder:

| file | what |
|---|---|
| `openkylin.qcow2` | the installed disk after the clean power-off (`qemu-img convert`; ~30 GiB: the install's transient squashfs copy stays in the LUKS data) |
| `uefi-vars.fd` | the store, with grub-install's "openkylin" entry |
| `vm-run-options` | `--uefi --no-secure-boot --memory 8192` |
| `id_ed25519`, `.pub` | root's login key (`authorized_keys` on DATA, `/data/root/.ssh`; `PermitRootLogin prohibit-password`) |
| `luks-passphrase` | the volume's passphrase, as typed (24 lower-case letters and digits, no final newline) |

ht1.sh types `luks-passphrase` on the keyboard through QEMU's monitor until
SSH answers, and gives it to `vm-mount --key` and to load's `--key-file`.
The guest keeps the host name `okytest` and the rehearsal's fixed host key.

**SM4 on the farm hosts: a helper VM (user, 2026-12-13).** The farm hosts'
kernels have no SM4 (Chopin's 7.2.12+deb13: `CONFIG_CRYPTO_SM4_GENERIC`
not set, no sm4 module), so dm-crypt there can't map `sm4-xts-plain64`, and
the host kernels stay as they are. ht1.sh's host-side opens of the guest's
container are all vm-mount's (the backup's, verify's and the restored
journal's mounts, each `--ro`; the key-file checks run in the guest). For
those, vm-mount opens a volume whose cipher the host lacks in a helper VM
whose kernel has it, and everything after the LUKS step (LVM, the mounts,
the backup, fsmeta) runs on the host as for any guest:

- `testvm/vm-luks-vm needs DEVICE` reads the header (`cryptsetup
  luksDump`, which needs no cipher) and says which data-segment or keyslot
  ciphers the host lacks: a base cipher (`sm4` of `sm4-xts-plain64`) in no
  `name` line of `/proc/crypto` after `modprobe crypto-BASE`.
- `vm-luks-vm open DEVICE KEYFILE ro|rw DIR` boots the run's rescuer
  (`RESCUER_IMG`, rescuer-uefi's Ubuntu 26.04, through a qcow2 overlay in
  DIR, 3 GiB) with DEVICE as a second virtio disk (read-only for ro),
  opens it there with the passphrase (on ssh's stdin), serves the opened
  volume with `vm-luks-nbd.py` (a small standard-library NBD server, run in
  the helper's /run) on a unix socket, forwards that socket to the host
  (`ssh -L`), and attaches it to a free `/dev/nbdN` with `qemu-nbd` under
  vm-mount's nbd lock. `vm-luks-vm close DIR` undoes it (vm-umount's
  `luksvm` state line, after the `nbd` line detached the device).
- vm-mount asks for it only when `VM_LUKS_VM_IMAGE` is set and `needs`
  says a cipher is missing; ht1.sh sets `VM_LUKS_VM_*` (the rescuer image,
  its key, the run's SSH port, `R/luks-vm`) for a run with a LUKS
  passphrase. Every other guest's volumes still open on the host, as
  before: their ciphers are the host's. The helper is up only while one of
  those mounts is, when no other VM of the run's is, so it takes the run's
  port.
- The code sits in `# t2-only: luks-vm` (vm-mount, vm-umount, ht1.sh) and
  `# t2-only: kylin` blocks (below), whose globs match no variant: they
  key no HoltTest cell but `holt:openkylin`, whose entry names them, and
  vm-luks-vm and vm-luks-nbd.py ("In Test2", above). Tests:
  `testvm/test2/tests/test_vm_luks_vm.py`.

**openKylin's tree in vm-mount and its rollback in ht1.sh** (`# t2-only:
kylin` blocks):

- vm-mount reads the default deployment's fstab through kylin's /etc
  overlay (`ostree/pkgs/ovl-CSUM.N/etc-ovl`: etc-tmpupper, etc-upper,
  etc-lower, then the deployment's etc; a whiteout hides the rest:
  `kylin_etc_file`). The installer's fstab is in etc-lower; that order is
  an assumption the first backup checks. The installer also copies that
  fstab to the physical root's `etc/` (its last steps, `/target/etc`),
  which the running system never reads; vm-mount's root search finds that
  one first. So a physical root with `ostree/pkgs/ovl-*/etc-ovl` still goes
  through `mount_ostree`. The physical root's copy is used only when no
  deployment has an fstab in its overlays or etc (said on a line). The
  steps below follow that root, with or without `ostree_dep`. HoltTest1 run
  oky2 (Chopin, 806f4922) failed without this: vm-mount took the physical
  copy, so `ostree_dep` was empty and none of the openKylin steps ran.
  fstab's `/data` then failed ("mount point does not exist"). Checked on
  that run's source overlay (`vm-mount --ro` from a copy on Chopin). The
  physical `etc/fstab` is byte-for-byte the two deployments' etc-lower
  fstab. The default deployment's fstab came from its etc-lower. The tree
  was the root (the snapshot), `/boot`, `/boot/efi`, `/data`, `/backup`,
  and the line said `/data`. vm-umount left no mount, nbd device, dm
  device, copy-on-write file or helper VM, and the overlay's size and
  mtime were unchanged.
- `/home` and `/root` are fstab binds of `/data/home` and `/data/root`.
  vm-mount mounts no bind line for any guest ("skipping /home: /data/home
  is not on this image"), so the tree's `/home` and `/root` are the
  physical root's own empty directories. That matches bko-holt dump's
  backup sources: `/` from /sysroot, and `/data`, which holds `home/` and
  `root/`. The binds are aliases of /data (`alias_of`), not sources, so
  their files are backed up and compared once, under `/data`.
- The verify side is the same: the restored physical root is the backup's
  `/`, with the same `etc/fstab` copy and overlays, and lacks `data/` once
  load's boot stage has taken it away.
- The physical root lacks fstab's `/data` mount point (the installer
  makes `backup/` in it, not `data/`: "Mount points the physical root
  lacks"), which load makes on the target; with `--ro` vm-mount makes it
  (and `/backup`, were it ever missing) in a throwaway dm snapshot of the
  root LV (its copy-on-write file deleted by vm-umount), the root's own
  times put back, then mounts the root read-only again. It says which it
  lacks ("vm-mount: openKylin: the physical root lacks: /data", `-` for
  none), and ht1.sh's verify holds the restored disk's line to the
  source's (`kylin_lacks_check`).
- vm-mount mounts fstab's `noauto` `/backup` (the backup LV) too, since
  bko-holt dump backs it up by its mount hint (the user's decision,
  "bko-holt support").
- The rollback boot (below, "How openKylin's GRUB picks the entry"): ht1.sh's
  `OSTREE_OTHER` for a guest named `openkylin*` writes a one-entry
  `/boot/grub/custom.cfg` for the other deployment and sets `next_entry`
  to its ID; `OSTREE_UNSET` deletes the file and takes `next_entry` out
  again. ostree_source checks `/boot/grub/grubenv`'s sha256 and that
  custom.cfg is gone (`KYLIN_GRUBENV`), before and after.

**How openKylin's GRUB picks the entry** (HoltTest1 run oky1, 2026-12-13,
on Chopin from 10d2176c: "FAIL ostree: the source's rollback boot (3)
booted ad3fdfa7…5b.1, its default ad3fdfa7…5b.1"). Read from the run's
source overlay (`src-0.qcow2`, /boot and the ESP mounted read-only over
`qemu-nbd --read-only` under the nbd lock), the guest's base image and the
ISO's squashfs:

- `\EFI\openkylin\grubx64.efi` (and the removable `BOOTX64.EFI`, the same
  file) has no grub.cfg on the ESP; its embedded prefix is `(,gpt2)/grub`,
  the boot partition's `/grub`. So `$prefix/grubenv` is
  `/boot/grub/grubenv` (`/boot/grub2` doesn't exist: ht1's old sha256 lines
  read "No such file" both times and proved nothing), and
  `${config_directory}` is the same directory.
- `/boot/grub/grub.cfg` links to `../loader/grub.cfg`, ostree's, made by
  grub-mkconfig with Debian's templates plus `06_openkylin_theme`,
  `15_ostree` (`/usr/libexec/libostree/grub2-15_ostree`: `ostree admin
  instutil grub2-generate`, kylin's libostree) and `41_custom`. No
  `blscfg` (Debian's GRUB has none; `/boot/grub2/.grub2-blscfg-supported`
  is absent). `/etc/default/grub` has `GRUB_DEFAULT=0`, `GRUB_TIMEOUT=1`.
  The header loads grubenv when `[ -s $prefix/grubenv ]`, and boots
  `next_entry` once (sets `default` to it, empties it with `save_env`),
  else `default="0"`. The install leaves an empty 1024-byte grubenv
  (sha256 `f6412285…7430`).
- kylin's grub2-generate writes, at column 0 (no indent, even inside the
  submenu): menu entry 0, "openkylin v3.0 community amd64", the default
  deployment (`ostree=/ostree/boot.0/openkylin/CSUM/0`, the `.1`
  deployment); then menu item 1, the submenu "System Restore Mode", with
  "System Restore" (the default deployment plus `restore`) and "Factory
  Restore" (`ostree=…/1`, the pinned `.0` deployment, plus
  `factory-restore`). The rollback deployment has no plain entry.
  Entry IDs are `ostree-N-<boot fs UUID>`: `ostree-0-…` for the default
  entry, the submenu and System Restore alike, `ostree-1-…` for Factory
  Restore.
- `factory-restore` (and `restore`, `backup`, `restore-retain-userdata`,
  `rollback-backup`) are kybackup's modes: the initramfs's
  `init-bottom/systemkybackup` (and `kybackup`) asks y/n on Plymouth in a
  loop and on y restores the system to the factory state, "delete all
  data"; `init-bottom/system-layer` greps the command line for
  `backup|restore|…` too. Booting "Factory Restore" unattended would hang
  at that prompt or, answered, wipe the source.
- The old `OSTREE_OTHER` counted every `menuentry`/`submenu` line at
  column 0 as top-level: the submenu's two entries became 2 and 3, and it
  picked 3, "Factory Restore" (the only entry whose `ostree=` leads to the
  `.0` deployment). GRUB's top level has only items 0 and 1, so
  `default=3` named nothing and GRUB booted entry 0, the default: the FAIL.
  (Luckily: `1>1` would have been the Factory Restore boot.) grubenv after
  the run is the empty block again; the overlay has no custom.cfg.

So no `next_entry` value alone boots the rollback deployment plainly.
`41_custom` sources `${config_directory}/custom.cfg` (else
`$prefix/custom.cfg`) at the end of grub.cfg, and GRUB resolves `default`
by entry ID when the menu runs, after that. The fix (`# t2-only: kylin`
blocks of ht1.sh, keying `holt:openkylin` alone):

- `OSTREE_OTHER` reads grub.cfg's entries at any depth, takes the one
  whose `ostree=` leads to the deployment other than the booted one (a
  plain one if there is one, else the restore one: Factory Restore here),
  drops kybackup's mode words from its `linux` line, refuses if that line
  still has `backup` or `restore` in it, and writes its body as
  `/boot/grub/custom.cfg`, first line `# bko-ht1: …`, entry `menuentry
  "bko-ht1: CHECKSUM.0" --id bko-ht1-rollback`. On oky1's guest that is
  the default entry's body with `ostree=…/1`: same kernel, initrd and
  arguments, no `factory-restore`. Then `grub-editenv /boot/grub/grubenv
  set next_entry=bko-ht1-rollback`. It refuses an existing custom.cfg, an
  empty or missing grubenv (GRUB wouldn't load it), a grubenv that has a
  `next_entry` line already, two other deployments, or none; it deletes
  custom.cfg again if grub-editenv fails.
- GRUB boots it once and empties `next_entry`; `OSTREE_UNSET` (on the
  rollback boot) deletes custom.cfg (only one whose first line is ht1's)
  and `grub-editenv … unset next_entry`, which gives back the install's
  bytes. `KYLIN_GRUBENV` (grubenv's sha256 and whether custom.cfg is
  there) runs before `OSTREE_OTHER` and on the default boot after, and
  ostree_source fails unless the two are the same; its existing check
  that the rollback boot's deployment differs from the default's proves
  the one-time boot. The restored disk's rollback (ostree_verify) runs the
  same `OSTREE_OTHER`, so both sides boot the same entry; its custom.cfg
  stays on the throwaway restored disk (it changes no default).
- Not used: `ostree admin rollback` and `ostree admin set-default`
  (persistent; they rewrite /boot/loader), `grub-reboot` (needs a menu
  entry, which the rollback hasn't), the old `blscfg` fallback (removed:
  Debian's GRUB has no `blscfg`).
- Tests: `KylinGrubOther` in `testvm/test2/tests/test_vm_luks_vm.py`, on a
  grub.cfg shaped as oky1's.

**Boot state.** The source's rollback boot was `degraded` with
`dnsmasq.service` (the stock failure, "Rehearsal ten"): its cause
(systemd-resolved's stub on port 53 before dnsmasq's wildcard bind) is in
the image and in every boot, so the restored disk's boots show the same
line. ht1's comparisons need nothing more: the main check
(`bootstate_same`) and the rollback's and the disk-alone checks want the
restored first line the source's (the main one also takes `running` for
`degraded`) and no failed unit the source lacked. Were dnsmasq ever to
start on a restored rollback boot only, that check (which wants the first
line equal) would fail; not seen, so no allowance added.

**Where.** ram-sizes.tsv's `openkylin` row is D 32 M 9, from oky3's disk
peak, 28.7 GiB (the estimate before it was D 64): over every
host's RAM-disk ceiling, so the run is a disk-mode one on `/bkoscratch`
(`HT_RAM=0` under `cmp-run.sh --reserve 0 9`), which only the big hosts do
(`holt_disk_mode`); MEM for the 8 GiB guest, as gnomeos51's. The guest is
built where HoltTest1 will run it. The inputs are on Chopin:
`/bkoscratch/rebuild-inputs/openkylin3sp1/` (the ISO;
openkylin-bootstrap.sh checks its sha256) and
`/bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img` (the
rehearsal's rescue, whose kernel has SM4); on another host copy both to
the same paths first. From Bigfoot, in this worktree:

```
H=$(testvm/pick-host --reserve 0 10 --class big --needs rescuer-uefi) &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/openkylin-wt/ &&
  ssh "$H" 'test ! -e ~/backotter-work/vms/openkylin && mkdir -p /bkoscratch/openkylin-wt/guest &&
    cd ~/backotter-work && WEAR_TAG=openkylin:guest setsid -f ./cmp-run.sh --reserve 0 10 \
      env GUEST_OUT=/home/m/backotter-work/vms/openkylin DISK_DIR=/bkoscratch/openkylin-wt/guest \
      /home/m/backotter-work/openkylin-wt/testvm/realworld/openkylin-bootstrap-qemu.sh \
      /bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img \
      /bkoscratch/rebuild-inputs/openkylin3sp1/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso \
      /bkoscratch/openkylin-wt/guest/w >/bkoscratch/openkylin-wt/guest-build.log 2>&1 </dev/null'
```

- `--reserve 0 10`: QEMU's 8 GiB in memory; nothing in the RAM disk: the
  96 GiB disk (~30 GiB written), the 24 GiB fake mybig512 (~15 GiB) and the
  work dir on `/bkoscratch`. cmp-run.sh runs from `~/backotter-work`, so
  every path is absolute, and the script's variables go through `env`.
- It ends with `PASS` (the folder made), or `FAILED:` and the checks. On a
  PASS remove `/bkoscratch/openkylin-wt/guest`; on a failure move it to
  `/bkoscratch/openkylin-wt/fail-guest-N`.
- PORT is the rehearsal's 3016 unless given, so one build or rehearsal per
  host at a time. The install needs a route to openKylin's archive (the
  bootstrap's openssh-server).

**bko-holt.** openKylin's support is on this branch only, so the run needs
this branch's build (`HT_HOLT`):

```
ssh "$H" 'mkdir -p /mnt/bko-ram/openkylin-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:oky1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/openkylin-holt \
    HOLT_SRC=/home/m/backotter-work/openkylin-wt/holt HOLT_OUT=/bkoscratch/openkylin-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/openkylin-wt/holt-logs /home/m/backotter-work/openkylin-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/openkylin-holt'
```

**The run**, all four phases, on the host that has the guest (`HT_PORT` a
free by-hand port from 2690 to 2699, `oky1` the run's name):

```
H=$(testvm/pick-host --reserve 0 9 --guest openkylin --class big --needs rescuer-uefi) &&
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:oky1:openkylin HT_PORT=2695 HT_RAM=0 \
    HT_HOLT=/bkoscratch/openkylin-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 0 9 sudo -E /home/m/backotter-work/openkylin-wt/testvm/holttest1d/ht1.sh openkylin oky1 \
    >/bkoscratch/openkylin-wt/ht1-oky1.log 2>&1 </dev/null'
```

The records end up in `/bkoscratch/holttest1d/oky1/openkylin/`
(`report.txt`, whose last line is `RESULT:`; `logs/fsjudge.txt`;
`logs/judge.txt`; the helper's `luks-vm/*/serial.log` while it runs). Like
any by-hand ht1.sh run it writes a HoltTest1 row to that host's Test2
ledger. HoltTest2's cell is `holt:openkylin` ("In Test2", above).

**What to watch** (written before the first runs; oky3 passed since):

- The helper's kernel: rescuer-uefi's Ubuntu 26.04 kernel must have SM4
  (`crypto-sm4`) and a cryptsetup that opens the keyslot (the stick's 2.8.7
  falls back to dm-crypt when AF_ALG refuses); bko-holt load's luksFormat
  runs on the same rescuer. The helper needs python3. Its failure shows
  as vm-mount's "could not unlock ... in the helper VM", with the
  helper's console tail.
- `/run/ostree-booted` on the guest: ht1.sh's ostree baseline (both
  deployments booted, the rollback by custom.cfg and `next_entry`) runs only if it exists (the
  rehearsal prints whether it does); without it the guest is a plain one.
- kylin's etc overlay order (above), and the `/data` mount point made in
  the snapshot: the backup's fstab and the fsmeta of `/` show them.
- The guest's ~30 GiB qcow2 sits in the host's `~/backotter-work/vms`.

#### The second guest: openkylin-custom (user, 2026-12-20)

**The exception's extension.** The user asked (2026-12-20): "Run HoltTest1
on the custom layout". That extends the exception above to a second
openKylin guest, `openkylin-custom`, on the same terms: built on ONE farm
host (Chopin) at `~/backotter-work/vms/openkylin-custom` and kept there,
never put in the vm-store (no `vm-store publish`, no other host's copy). It
is the custom layout's install ("Custom layout (A100, 2026-12-20)" below,
docs/design/openkylin-custom.md) as `openkylin-bootstrap.sh --layout custom`
leaves it, booted once. The default guest `openkylin` is unchanged.

**How it is built.** `LAYOUT=custom GUEST_OUT=DIR openkylin-bootstrap-qemu.sh
TEST_IMG ISO WORK_DIR [PORT]`. It is rehearsal thirteen's install with the
default guest's GUEST_OUT steps, and these differences from the
`openkylin` guest:

- **The disk:** virtio-blk (`TARGET_BUS=virtio`, as for any GUEST_OUT),
  serial `BKOOKYTEST`, **256 GiB** sparse (the custom rehearsal's size: root
  takes autopart-efi-custom.sh's capped branch, 102400 MiB, as on the A100;
  at 96 GiB it would get the middle range's half). Partitions vda1 to vda7:
  ESP 512 (+1), /boot 2048, root (XFS) 102400, backup about 29127, data
  (btrfs) about 110000, srv 8192, swap to the end (the exact backup, data
  and swap sizes follow MemTotal under the GUEST_OUT firmware; the bootstrap
  checks its own figures). About 30 GiB of it gets written (the squashfs
  copy's freed blocks stay in the qcow2), so a ~30 GiB `openkylin-custom.qcow2`.
- **Nothing typed**: no LUKS volume, so no disk-passphrase is made and the
  folder has **no `luks-passphrase`**: ht1.sh then types nothing (its
  `gpass` is empty), gives vm-mount no `--key` and load no `--key-file`, and
  sets up no vm-luks-vm helper.
- **The checks of the installed system** are the custom rehearsal's
  (`custom_booted`): the seven partitions on vda (GPT names, types, file
  systems, labels), `/sysroot` vda3 xfs and `/` its deployment `.1`, /boot
  vda2, /boot/efi vda1, /data vda5 btrfs with /home and /root from it, vda6
  ext4 at /var/srv (`/srv -> var/srv`), the physical root's `srv` empty,
  /backup not mounted, vda7 the only swap, no dm device or crypttab line,
  xfs.ko in the booted initramfs, plus **virtio_blk in that initramfs**
  (MODULES=dep took the disk's driver, as the default guest's does) or built
  into the kernel. No bs1-adopt, no drive boots.
- **The folder**: `openkylin-custom.qcow2`, `uefi-vars.fd` (grub-install's
  "openkylin" entry, ht1.sh's `GV_ENTRY`), `vm-run-options` (`--uefi
  --no-secure-boot --memory 8192`), `id_ed25519{,.pub}`.

On Chopin, from Bigfoot in this worktree (PORT 3018: not the rehearsal's
3016 nor a by-hand HoltTest port; one build or rehearsal per port):

```
rsync -a --delete --exclude .git --exclude target ./ chopin:backotter-work/openkylin-wt/ &&
  ssh chopin 'test ! -e ~/backotter-work/vms/openkylin-custom && mkdir -p /bkoscratch/openkylin-wt/guest-custom &&
    cd ~/backotter-work && WEAR_TAG=openkylin:guest-custom setsid -f ./cmp-run.sh --reserve 0 10 \
      env LAYOUT=custom GUEST_OUT=/home/m/backotter-work/vms/openkylin-custom DISK_DIR=/bkoscratch/openkylin-wt/guest-custom \
      /home/m/backotter-work/openkylin-wt/testvm/realworld/openkylin-bootstrap-qemu.sh \
      /bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img \
      /bkoscratch/rebuild-inputs/openkylin3sp1/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso \
      /bkoscratch/openkylin-wt/guest-custom/w 3018 >/bkoscratch/openkylin-wt/guest-custom-build.log 2>&1 </dev/null'
```

It ends with `PASS` (the folder made) or `FAILED:` and the checks. On a PASS
remove `/bkoscratch/openkylin-wt/guest-custom`; on a failure move it to
`/bkoscratch/openkylin-wt/fail-guest-custom-N`. The same reservation as the
default guest's: the 256 GiB disk is sparse, ~30 GiB of it written on
/bkoscratch.

**What ht1.sh and vm-mount do for it.** Every openKylin branch of ht1.sh is
a `case $G in openkylin*)` or `[[ $G != openkylin* ]]`, so the custom guest
takes the same steps as the default one, and none of them assumes LUKS or
LVM:

- the ostree baseline and the rollback (`OSTREE_OTHER`, `OSTREE_UNSET`,
  `KYLIN_GRUBENV`): the custom layout's GRUB is the same installer's, with
  /boot on the second partition (`(,gpt2)/grub`, `/boot/grub/grubenv`);
- vm-mount: the XFS vda3 is the root the search finds (no fstab on vda1 or
  vda2); kylin's overlays send it through `mount_ostree` (the default
  deployment's fstab from etc-lower); fstab's `/boot`, `/boot/efi`, `/srv`
  (vda6 at the physical root's `srv`, where bko-holt dump's `/srv` source
  maps and load mounts it) and `/data` (type none: mounted as the btrfs
  blkid finds, its top level) are mounted, the binds skipped, the noauto
  `/backup` mounted by the kylin block; the physical root lacks `/data`
  only (it has the installer's `srv` and `backup`), made with `--ro` in the
  throwaway snapshot of vda3, now mounted with `nouuid` for an XFS (as
  mount_fs mounts every XFS; the default guest's ext4 LV as before);
  `kylin_lacks_check` holds the restored side's line (`/data`) to the
  source's;
- no luks-passphrase: nothing typed, no `--key`, no helper VM.

ram-sizes.tsv's `openkylin-custom` row is D 30 M 9, from okc1's disk peak,
26.4 GiB (3.6 GiB of anonymous memory; the estimate before it was the default
guest's D 64): over every host's RAM-disk ceiling, so a disk-mode run.

**The run** on Chopin (`HT_PORT` 2694, a free by-hand port that differs
from the default guest's 2695; `okc1` the run's name; `HT_HOLT` a bko-holt
built from this branch's head, x86-64 static, as the A100 run's: cargo on
Chopin with `PATH=$HOME/.cargo/bin`, not build-holt.sh's shared bin):

```
ssh chopin 'cd ~/backotter-work && WEAR_TAG=ht1:okc1:openkylin-custom HT_PORT=2694 HT_RAM=0 \
    HT_HOLT=/bkoscratch/openkylin-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 0 9 sudo -E /home/m/backotter-work/openkylin-wt/testvm/holttest1d/ht1.sh openkylin-custom okc1 \
    >/bkoscratch/openkylin-wt/ht1-okc1.log 2>&1 </dev/null'
```

Records in `/bkoscratch/holttest1d/okc1/openkylin-custom/` (`report.txt`,
`logs/backup-mount.log` and `logs/verify-mount.log` with vm-mount's "the
physical root lacks: /data" lines, `logs/fsjudge.txt`, `logs/judge.txt`).

**What to watch** (written before the first run; okc1 passed since):

- the installer's custom scripts (10partition-efi-custom,
  13mount-target-custom) on a virtio disk: rehearsal thirteen and the A100
  were NVMe; the bootstrap's table, fstab and mount checks stop it if they
  name partitions otherwise;
- virtio_blk in the MODULES=dep initramfs (the new check), and the first
  boot from vda;
- whether the install leaves `/boot/grub/grubenv` (OSTREE_OTHER refuses
  none or an empty one) and `/run/ostree-booted`, as on the default layout;
- the XFS features mkfs.xfs gave the root against the host's kernel
  (vm-mount, the snapshot's log replay) and the rescuer's (load's mkfs.xfs);
  `xfs_info /sysroot` is in the build's `openkylin-custom-facts.txt`;
- `/srv`: the backup's tree has vda6 at `srv` (not `var/srv`), and the
  restored disk's fsmeta of both;
- the ~30 GiB qcow2 in Chopin's `~/backotter-work/vms`, beside the default
  guest's.

## Custom layout (A100, 2026-12-20)

Design and details: docs/design/openkylin-custom.md. The user's chosen layout,
made by the installer's own custom-partition mode (`disk-custom=true`), not
encrypted: GPT; ESP vfat; /boot ext4 2048 MiB (`SYSBOOT`); XFS root
(`SYSROOT`, the ostree sysroot); `KYLIN-BACKUP` ext4 (/backup, noauto); /data
btrfs (`DATA`, with /home and /root bound from it); an ext4 partition at /srv;
a swap partition. It is selectable beside the default LUKS2/SM4 + LVM layout,
which is unchanged (`--layout default` is the default).

Implemented (committed on os/openkylin; results below):

- `testvm/realworld/openkylin-bootstrap.sh [--layout default|custom] SERIAL ISO KEYS_DIR HOSTNAME`;
  with `custom`: no LUKS, no SM4/AF_ALG change, no disk passphrase.
- `testvm/realworld/openkylin-bootstrap-qemu.sh`: `LAYOUT=custom` (256 GiB
  sparse disk so root takes the A100-like capped branch; no typed passphrase,
  no drive/nodrive boots; with `GUEST_OUT` the `openkylin-custom` HoltTest
  guest: "HoltTest guest", "The second guest").
- `testvm/test2/tests/test_openkylin_bootstrap.py` (custom cases added).
- holt: `holt/src/scenarios/openkylin_custom.rs` (HoltTest1 scenario).
- BackShot1: openKylin arm of bs1-ostree/bs1-verify, README section, and the
  bs1-all row `bs-openkylin-custom` (`--layout custom`, lane a100).

Rehearse in QEMU (on a KVM host, `cmp-run.sh --reserve 50 10`; needs the
user's go-ahead):

    LAYOUT=custom testvm/realworld/openkylin-bootstrap-qemu.sh TEST_IMG \
        /bkoscratch/rebuild-inputs/openkylin3sp1/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso WORK_DIR [PORT]

Run on the A100 (user's go-ahead for "Run BackShot1 on a100 for openKylin 3.0
SP1" first): put the script, the ISO and the keys on the drive by hand as in
testvm/realworld/backshot1/README.md, "Putting a bootstrap on the drive", then
on the stick as root:

    bash openkylin-bootstrap.sh --layout custom SERIAL ISO KEYS_DIR HOSTNAME

or through bs1-all's row `bs-openkylin-custom`. Then `backshot1 --on a100
wait-host`, `stage TOOLS_DIR`, `adopt`, and the BackShot1 run.

Results (2026-12-20):

- QEMU rehearsal thirteen (Chopin, from 8483b4a4, `LAYOUT=custom`,
  `/bkoscratch/openkylin-wt/reh13`): PASS, 38 checks. Layout on the 256 GiB
  disk: ESP 512, /boot 2048, root 102400 (xfs), backup 29127, data 110447
  (btrfs), srv 8192, swap 9418 MiB. The initramfs has xfs.ko (MODULES=dep);
  /srv is p6 at /var/srv behind the deployment's `srv -> var/srv`; the only
  failed unit is the stock dnsmasq. bs1-adopt twice: no LUKS, nothing to do.
- A100 install: `backshot1 --on a100 bootstrap bs-openkylin-custom
  openkylin-bootstrap.sh --erase-serial S7XMNF0Y787118 --input
  chopin:/bkoscratch/rebuild-inputs/openkylin3sp1/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso
  --ok BKO-OPENKYLIN-INSTALL-OK --limit 150 -- --layout custom {SERIAL}
  {INPUT:...} {KEYS} {HOST}`: BKO-OPENKYLIN-INSTALL-OK, NVRAM Boot0032
  (\EFI\openkylin\grubx64.efi) first. Then `reboot`, `wait-host`
  (openKylin 3.0 booted from Boot0032), `stage` with a bko-holt built from
  8483b4a4 (x86-64, static, Rust 1.94.1) and rustic 0.12.0+backotter.8,
  `adopt` (no LUKS: UNLOCK=none), `preflight`: PREFLIGHT OK. It would back
  up / from /sysroot (xfs), /backup (ext4, read-only mount hint), /boot,
  /boot/efi, /data (btrfs) and /srv from /var/srv (ext4).
- BackShot1 on the A100 (2026-12-20), RUN openkylin-3.0-20261220-183353,
  steps mode: phase1 --detach OK (47.5 GiB, 677,628 files, 7.1 GiB added to
  the REST repository, read-data check passed); to-stick; plan PASS;
  phase2 RESULT PASS; reboot, wait-host (openKylin booted from Boot0032).
  The first verify FAILED one check, the manifest compare: 280 entries,
  all openKylin's own per-boot writes or the live system's writes during
  the backup, none in the restore window, none in mode, owner, xattrs,
  links or flags (kare-copy-config.sh's cups links under
  /var/opt/system, the overlay uppers and work dirs,
  ostree-maintain-daemon's system-ovl.conf, kaiming, root's desktop
  state). A reboot of the restored system rewrote them again. bs1-manifest
  gained openKylin's rules (55840702; the overlay mode from
  system-ovl.conf, 3087e878, after review). Restaged, verify again:
  RESULT PASS (missing 33, added 308, changed 304, none unexpected).
- HoltTest guest `openkylin-custom` built on Chopin (2026-12-20, from
  9efd0e96, `LAYOUT=custom GUEST_OUT=~/backotter-work/vms/openkylin-custom`,
  256 GiB virtio disk, port 3018): PASS; never in the vm-store.
- HoltTest1 okc1 on it (bko-holt 40996e38ef5b, built from 8483b4a4; holt/src
  unchanged since): RESULT PASS. The load refusals and dry run wrote
  nothing; partition, assemble, format, mount, restore, boot and close
  passed; the restored physical root lacks only /data, as the source;
  fsmeta: 0 differences (34,357 from the boot stage); the restored disk
  booted through the source's NVRAM entry; the default deployment (.1) and
  the rollback (.0, through ht1's custom.cfg entry) are the source's; the
  dumps agree (0 differences, 26 ignored, of 1090 fields). Report:
  chopin:/bkoscratch/holttest1d/okc1/openkylin-custom/report.txt; Test2
  ledger row chopin-20261220T214724Z-c4edad32.
- The A100 rollback deployment's boot no longer needs the console
  (2026-12-21): `backshot1 reboot-other` has an openKylin arm,
  `bs1-kylin-other`, ht1.sh's custom.cfg and `next_entry` design with its
  own id `bko-bs1-rollback` and first line `# bko-bs1: `, taken out again
  in the rollback boot (`reboot-other --undo` for one that stopped
  half-way); the way back is a plain `restart`.  `bs1-ostree boot-check`
  on openKylin now takes the words GRUB adds after the BLS entry's options
  (the A100's `quiet splash loglevel=0 ...`, which its exact comparison
  would have failed on, default boot included), checks that `ostree admin
  status` marks the booted deployment, and fails on a leftover of
  reboot-other's (README.md, "openKylin 3.0 SP1").
- The A100 rollback deployment's boot, tried (2026-12-21): `reboot-other`
  armed the rollback (.0) and the A100 booted it to the desktop (the user
  saw it at the console: the screensaver, then hung and unresponsive; the
  user rebooted), but it never answered SSH (no mDNS name either), so the
  driver timed out after 600 s and a person power-cycled it.  Cause,
  checked on the host: kylin keeps an /etc overlay per deployment
  (`/sysroot/ostree/pkgs/ovl-CSUM.N/etc-ovl/{etc-lower,etc-tmpupper,
  etc-upper,etc-work}` over `deploy/CSUM.N/etc`), and the installer's
  chroot, where openkylin-bootstrap.sh's BackShot1 job installs
  openssh-server, the fixed host key, `10-backshot1.conf` and ssh.service's
  enablement, writes only the default deployment's layers:
  `ovl-*.1/etc-ovl/etc-tmpupper` has `ssh/sshd_config.d` and
  `ssh/ssh_host_ed25519_key`; `ovl-*.0` and `deploy/*.0/etc` have neither.
  The restore was faithful: the source's rollback lacked SSH too.
  `reboot-other --undo` cleaned up; `check-boot` on the default then said
  `BOOT: default: PASS`.  Since then `bs1-kylin-other set` refuses, and
  writes no `custom.cfg` and no `next_entry`, where the rollback's /etc
  (the layers of `system-ovl.conf`'s Mode: maintain, etc-tmpupper over
  etc-upper; normal, etc-upper; unknown, both) or /usr lacks the default's
  SSH (the fixed host key, byte for byte; `sshd_config`; every file of
  `sshd_config.d`; the ssh units enabled; fstab's /root and /data lines,
  root's authorized_keys being `/data/root`'s; `sbin/sshd`).  It never
  gives the rollback SSH (restore fidelity).  The rollback of an install
  made so has no SSH, so its boot is checked at the console (the GRUB
  menu at the machine) or skipped.
- Restore output approved by the user (2026-12-21): HoltTest1 okc1 and the
  A100 run above. The gate is met with the custom layout.

## Default layout (LUKS) on the A100 (2026-12-21)

The user asked for BackShot1 on the A100 with the installer's default
layout too (row `bs-openkylin`: LUKS2 sm4-xts-plain64, LVM kylin-vg,
family D), after the custom run, on disk S7XMNF0Y787118.

- `bootstrap bs-openkylin` from the stick: BKO-OPENKYLIN-INSTALL-OK
  (Boot0032). The first boot's passphrase typed at the A100 (the user);
  `adopt` with `UNLOCK=drive` (the key on the stick's `bs1-a100`
  partition); `restart` then booted with nothing typed.
- bko-holt built from the branch head after the 2026-12-21 merge
  (static, on Chopin: /bkoscratch/openkylin-wt/holt-bin-luks); tools
  ~/backotter-work/openkylin-a100-luks/tools.
- `preflight` first STOPPED: bs1-luks records `generator=initramfs-tools`
  for family D on openKylin (af8b550b), and bko-holt's dump says
  `prebuilt`; bs1-backup's `unlock_check` wanted them equal. Fixed in
  c0c3997a: that pairing passes on openKylin's ostree-aware
  update-initramfs with family D only; every other system keeps the exact
  check. Then preflight OK (`UNLOCK=drive`).
- RUN openkylin-3.0-20261221-073253: phase1 OK, plan PASS, phase2 PASS;
  the restored system booted with nothing typed (the drive's key);
  verify PASS (missing 45, added 116, changed 268, xattrs 1; none
  unexpected); `check-boot`: BOOT: default: PASS; `xcheck luks-uuid`
  PASS (one LUKS2 device, its UUID the source's). The rollback has no
  SSH here either (above): not booted.

## Rehearsal (QEMU, on a KVM host)

```
testvm/realworld/openkylin-bootstrap-qemu.sh TEST_IMG \
    /bkoscratch/rebuild-inputs/openkylin3sp1/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso WORK_DIR [PORT]
```

Default port 3016. 8 GiB guest, OVMF with Secure Boot supported but off, a
96 GiB sparse NVMe disk with serial BKOOKYTEST, and a fake mybig512 of 24
GiB (the ISO and the squashfs's copy). 96 GiB because the root LV must hold
the ostree repo (14.2 GiB), the transient 7 GiB squashfs copy, the
deployments and /var: at 96 GiB it gets about 40.9 GiB (the 16 GiB floor
is too small). About 30 GiB of the NVMe image and 15 GiB of the drive get
written: `cmp-run.sh --reserve 50 10`, or `DISK_DIR` on a cool disk.

Four boots (details in the script's header): rescue (the install and the
teardown checks), openkylin (typed; the layout, cipher, LVs, labels,
mounts, crypttab, packages, user, no leak; whether `/run/ostree-booted`
exists; then bs1-adopt twice), openkylin-drive (only with family D:
nothing typed, `UNLOCK=drive`), openkylin-nodrive (typed, `UNLOCK=attended`,
no leak).

## BackShot1

- bs1-adopt needs nothing new: os-release `ID=openkylin`, apt-get, python3,
  avahi-daemon are there, sshd and efibootmgr after the install. No hunk
  in `bs1-*`.
- bs1-luks: the installer's crypttab line (with the `luks` option) under
  family D becomes `nvme0n1p3_crypt PARTUUID=<p3> none
  luks,keyscript=/usr/local/lib/backshot1/unlock-key` (lk_tab_edit; the
  test runs it). bs1-luks gave any system with `/run/ostree-booted`
  family A ("bko-holt load refuses LUKS there"), and the marker exists on
  the booted system, so rehearsal ten got family A, `generator=prebuilt`,
  no volume in the record, crypttab untouched, every boot typed. Since
  2026-12-13 bs1-luks sees kylin's ostree-aware initramfs-tools and gives
  family D ("Family D on openKylin's ostree", in "Rehearsal ten"); other
  ostree systems stay A.
- With family D, bs1-luks's `update-initramfs -u -k all` goes through the
  commit's ostree-aware update-initramfs, which writes under
  `/boot/ostree/openkylin-<bootcsum>/`. bs1-luks's check reads the images
  written since its stamp, which that one is (`lk_current_image`, which
  would find `.kylin-post-actions`' `/boot/initrd.img-<k>` first, is
  mkinitcpio's only). The rehearsal checks the initramfs of the BLS entry
  it booted.
- **Was the blocker for backup and restore**: bko-holt's load refused
  ostree with LUKS and with LVM. Lifted on openKylin, which makes its own
  initramfs under /boot/ostree ("bko-holt support" above); HoltTest1 has
  yet to run it. /backup is `noauto`: bs1-common's check takes it before
  the dump, and bs1-backup's openKylin step mounts it read-only by the
  dump's mount hint before the room count (`kylin_backup_hinted`,
  "bko-holt support"; the user's decision, 2026-12-13). The physical root
  has no /data mount point: the tree makes it for its bind and takes it
  away after (`ostree_mount_points`, "Mount points the physical root
  lacks"). testvm/realworld/backshot1/README.md's "without LUKS or
  LVM" for ostree still holds for Bazzite and Fedora's.

## Open assumptions

- 00umount's `sudo -u openkylin gsettings set ...` runs under z.sh's
  `set -e` with no session bus; in the GUI's run sudo drops the bus too, so
  whatever it does there it does here. The rehearsal will say.
- That the rescue's udev database has every UUID genfstab asks for (as a
  live session's would) by the time 27generate-fstab runs; fstab_ok fails
  if not. Which job started zram0's unit during rehearsal eight's z.sh
  ("Rehearsal eight", above); the runtime mask holds against any of them.
- `genfstab -p -U /sysroot`'s exact bytes (fstab_ok checks each line's
  fields, not the spacing or the comments).
- How kylin's boot stacks `etc-lower` and `etc-upper` (the script's view
  puts `etc-lower` over the deployment's `/etc`).
- GRUB's NVRAM entry name and path (`\EFI\openkylin\grubx64.efi`, from
  grub-install's rule); Secure Boot off, so no shim.
- MODULES=dep built under the rescue's kernel, not the live one: dep reads
  the running system's devices and loaded modules. cryptroot's hook adds
  the sm4 and xts modules by the crypttab cipher either way. The typed boot
  proves it.
- The A100's disk size and RAM (above).
- openKylin's archive is reachable from the rescue (the BackShot1 job's
  apt needs it).

## Rules

- Ask the user before the QEMU rehearsal, and again before touching the
  A100 (many sessions want it).
- Rehearse on a host from `testvm/pick-host`, under `cmp-run.sh --reserve`
  in `/mnt/bko-ram`, from a copy in `~/backotter-work/openkylin-wt`.
