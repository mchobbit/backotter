# openKylin 3.0 SP1: the installer's custom layout on the A100 (design)

Status: 2026-12-20 (os/openkylin). Implemented: the bootstrap's `--layout custom`,
its QEMU rehearsal switch `LAYOUT=custom`, the test file, holt's scenario
(`openkylin_custom.rs`) and the BackShot1 arm (bs1-ostree, bs1-verify, row
`bs-openkylin-custom`); see "Custom layout" in openkylin.md. NOT run yet: the
QEMU rehearsal, HoltTest1 and the A100 install. The sections below are the
design these were written from.
Companion to docs/design/openkylin.md (the default LUKS2/SM4 + LVM layout,
family D, holt's ostree support, the HoltTest guest), whose sections this
cites as "openkylin.md, ...".

The user's request (2026-12-20): bootstrap-install openKylin 3.0 SP1 on the
A100 for BackShot1 with an interesting set of attributes, geometries and file
system formats. The chosen layout, made by the installer's own
custom-partition mode (`disk-custom=true`), not encrypted:

GPT; ESP vfat 512 MiB; /boot ext4 2048 MiB (`SYSBOOT`); root XFS (`SYSROOT`,
the ostree sysroot); `KYLIN-BACKUP` ext4 (/backup, `noauto` as kylin makes
it); /data btrfs (`DATA`; /home and /root bound from it, as in the default
layout); an extra ext4 partition at /srv (an installer "other" partition with
a mount point); a swap partition. It sits beside the default (LUKS) layout,
which keeps working unchanged: `openkylin-bootstrap.sh --layout custom`, the
default `--layout default` being today's behaviour.

Sources read for this: the installer's scripts in the ISO's squashfs
(chopin:/bkoscratch/openkylin-wt/ki-scripts/root/usr/share/kylin-os-installer:
`ky-installer.cfg`, `scripts/{z.sh,utils,autopart-efi.sh,autopart-efi-custom.sh}`,
`scripts/prepare/{00umount,10partition-efi,10partition-efi-custom,13mount-target,13mount-target-custom,15custom-parted-ui,16copy-basic-filesystem}`,
`scripts/in_chroot/{18setup-bootloader,27generate-fstab,genfstab}`), the
squashfs's listing (`unsquashfs -o 45924352 -ll` on the ISO, its ISO 9660
extent, block 22424), rehearsal twelve's records (chopin:/bkoscratch/openkylin-wt/reh12/work),
and this branch's openkylin-bootstrap.sh, openkylin-bootstrap-qemu.sh,
test_openkylin_bootstrap.py, holt/src (load/ostree.rs, report/sources.rs,
report.rs, load/commands.rs, mounts.rs) and testvm/realworld/backshot1.

## 1. The installer's custom mode, as its scripts do it

### 1.1 Which scripts run

With `automatic-installation=1`, UEFI (`archdetect` amd64/efi),
`disk-custom=true` and no `disk-root` key:

| Script | What it does in custom mode |
|---|---|
| prepare/00umount | as today (swapoff -a, `delete_lvm devpath`); `format-disk=true`, so no `parted-num` |
| prepare/10partition | returns (EFI) |
| prepare/10partition-custom | returns (EFI; it is the BIOS twin) |
| prepare/10partition-efi | returns: `disk-custom` true and `disk-root` empty (:15-17) |
| **prepare/10partition-efi-custom** | sources autopart-efi-custom.sh (sizes), `parted mktable gpt`, one `mkpart` per entry of `custom-partitions`, `set 1 esp on`, partprobe |
| prepare/12mkfs-log | progress text |
| prepare/13mount-target | returns (:13, same guard as 10partition-efi) |
| **prepare/13mount-target-custom** | mkfs of each partition, swapon, root on /target, "other" partitions mounted at /target/MOUNT; writes `part-efi`, `part-boot`, `part-root`, `part-backup`, `part-data` (not `part-swap`) |
| prepare/13mount-target-savedata | returns (`data-unformat=false`) |
| prepare/15custom-parted-ui | returns (`automatic-installation` not 0: it is the GUI's manual-partitioning path) |
| prepare/16copy-basic-filesystem | as today, from the `part-*` keys |
| the rest | as today; nothing in in_chroot/ or after/ reads a `custom-*` key |

The command line needs no `automatic` word: z.sh's `do_copy_config` then
takes the GUI's file `/var/log/installer/ky-installer.cfg` (as the default
layout does), and `do_select_disk` does nothing (devpath is set). The
installer's own comment says custom mode excludes encryption, LVM and
data-keeping installs (`encrypty=false`, `lvm=false`, `data-unformat=false`).
`cmdline_ok` stays as it is.

### 1.2 Sizes (autopart-efi-custom.sh)

All MiB, `real_size` = `fdisk -s devpath` / 1024, `kos-end=0` so `free_size`
starts at `real_size`. First loop, over every listed entry:

- efi `default`: 512 (no `parted-efi`); boot `default`: 2048;
- backup `default`: `real/9`, clamped to 16384..102400 (0 with
  `virtual-machine=true`: the bootstrap never writes that key);
- swap `default`: `MemTotal_kB*12/1024/10`, at most 64000, `swapfile=0`;
- any other name with a number: that number; `free-size`: nothing;
- root and data: skipped.

Then root `default`: `free*6/10`; if < 16384, 16384; if > 102400, 102400
(and `free*5/10` when free < 204800); **else `free*5/10`**: in the middle
range this script gives root half, not the 60% autopart-efi.sh gives (a
quirk of the custom script, kept). `free -= root` (exit 1 if negative).
data `default`: what is left. It appends `efi-size=`, `boot-size=`,
`root-size=`, `backup-size=`, `data-size=`, `swap-size=` to
/tmp/ky-installer.cfg, which 10partition-efi-custom reads back for each
`default`.

### 1.3 Geometry (10partition-efi-custom)

`start=kos-start` (1). EFI: `end = end + size + 1`, so the ESP is
**513 MiB, 1 to 514 MiB** (the default layout's is 1 to 513). Then each
entry in list order from the previous end, `size` MiB long; the last entry
of the list (`partitions_num` reaching 0) goes to parted's `100%` instead.
GPT names: `EFI`, `boot`, `SYSROOT`, `backup`, `data`, the other
partition's own name (`srv`), and **`logical`** for the swap (`mkpart
logical linux-swap ...`: on GPT parted takes the first word as the name).
Types by parted's fs word: fat32 then the esp flag (ESP GUID), ext4/xfs/btrfs
Linux filesystem data, linux-swap Linux swap.

### 1.4 File systems (13mount-target-custom, EFI branch)

| Entry | Command | Label |
|---|---|---|
| efi | `mkfs.vfat -n ESP` | `ESP` |
| boot | `mkfs.ext4 -Fq -L SYSBOOT` | `SYSBOOT` |
| root | by fs: `mkfs.xfs -fq -L SYSROOT` (xfs), `mkfs.btrfs -fq`, `mkfs.ext4 -Fq`; fat32 and ntfs get the entry's name | `SYSROOT` |
| backup | **`mkfs.${fs} -Fq -L KYLIN-BACKUP`** | `KYLIN-BACKUP` |
| data | as root's case table | `DATA` |
| swap | `mkswap -L SWAP`, `swapon` | `SWAP` |
| other (`srv`) | as root's table, label = the entry's name | `srv` |

- **mkfs flag mismatch**: backup's line takes `-F` for every fs, which only
  mke2fs accepts (`mkfs.xfs -F` and `mkfs.btrfs -F` are errors), so backup
  can only be ext2/3/4. Ours is ext4. Root, data and the other partitions
  get xfs and btrfs right (`-fq`). The `*)` fallback (`-Fq || -fq`) would
  cover f2fs and the like.
- **Label rules**: an "other" partition's label and GPT name are its entry
  name, so the name must fit the fs's label (ext4 16 bytes, XFS 12, vfat
  11) and, being grepped as `^custom-NAME=`, should be `[a-z0-9]+`. `srv` is.
- The squashfs (unsquashfs listing) has `/usr/sbin/mkfs.xfs`,
  `mkfs.btrfs`, `xfs_admin`, `fsck.xfs`, `fsck.btrfs`; the live kernel has
  `xfs.ko.zst` and `btrfs.ko.zst` as modules (ext4 is built in).
- Line 26 sources **autopart-efi.sh**, whose `disk_custom=true` branch reads
  `disk-efi`... `disk-data` (absent: empty), prints them and returns 0. It
  leaves `efi`, `boot`, `backup_size`, `swap`, `root_size`, `data_size` empty
  in z.sh's shell (run_scripts_dir sources everything in one shell); no
  later script on this path reads them (checked: 16copy reads `part-*`,
  18setup-swapfile returns). Harmless, noted.
- It mounts the root partition on /target, then each other partition with a
  mount point at `/target${mount}`: `mkdir -p /target/srv` makes **`srv` in
  the physical root** (the XFS top level), and p6 is mounted there for the
  rest of the install. data and backup are not mounted here (16copy does).

### 1.5 What becomes of /srv: the installer never puts it in fstab

27generate-fstab writes `genfstab -p -U /sysroot`, i.e. the mounts under the
new root's `/sysroot`, which 16copy-basic-filesystem makes by a fresh `mount
$root_part $new_root/sysroot` (:458) plus binds of /boot, /boot/efi and
/backup on it. That mount is a new mount of the root fs, not of /target, so
/target/srv's submount is not below it, and no other script writes a line
for an "other" partition. **An installer "other" partition with a mount
point is formatted, mounted at the physical root during the install, and
left out of fstab**: the installed system never mounts it.

The squashfs's root has `srv -> var/srv` (ostree's convention); the
deployment is checked out from the same tree, so its `/srv` is almost
certainly that link too (the rehearsal confirms, 3.8). The running /var is
the physical root's top-level `var`, bound by kylin's initramfs.

Decision for the design (the user's "an extra ext4 partition mounted at
/srv"): a BackOtter job, `in_chroot/26zz-bko-srv` (3.5), mounts p6 at the new
root's `/sysroot/srv` (the physical root's `srv`, the directory
13mount-target-custom made) right before 27generate-fstab, so genfstab
itself writes the line, as it writes /boot's and /backup's:

```
# /dev/nvme0n1p6 LABEL=srv
UUID=<p6>   /srv   ext4   rw,relatime   0 0
```

At boot systemd-fstab-generator canonicalizes the mount point through the
link (`chase()`, so `var-srv.mount`), and p6 is mounted at **/var/srv**
(physically the root's `var/srv`, a directory systemd makes). The
physical root then has two empty directories, `srv` (the installer's) and
`var/srv` (systemd's mount point). This is a departure from the installer
and is open question Q1; without it p6 is a file system nothing mounts
(BackShot1's `check_coverage` stops on it: "isn't mounted, so it wouldn't
be backed up").

### 1.6 Everything else without encryption

- 16copy-basic-filesystem: no crypttab copy, no grub.d 05/06 removal (both
  only for `isluks_lvm`/`tpm`); `root=UUID=<p3>` from `lsblk -o UUID` in the
  live root (the rescue's udev database is bound there); data on
  `$new_root/data` (btrfs: top level, no subvolume), /home and /root bound
  from it, `usershare`; /backup on `$new_root/backup` and
  `$new_root/sysroot/backup` (the physical root gets `backup`, not `data`,
  as in the default layout); the deployments `chattr +i` at the end (XFS
  supports the flag).
- 27generate-fstab: genfstab's lines for /, /boot, /boot/efi, /backup (made
  `noauto 0 0`), [/srv], the swap partition (from /proc/swaps,
  `/dev/nvme0n1p7` under live_pivot, `UUID=` by lsblk), then its own
  `UUID=<p5> /data none rw,relatime 0 0` and the two binds. XFS is in
  genfstab's `fsck_types`, so `/` keeps pass 1; the others get 0.
  `do_peony_data` makes /data 555 when it holds only the system dirs.
- 18setup-bootloader: `grub-install` with no arguments, a failure only
  logged (the bootstrap's NVRAM check catches it). GRUB's prefix and the
  kernels are on the ext4 /boot: **GRUB never reads the XFS root** at boot,
  so the XFS features mkfs.xfs picks don't matter to GRUB 2.12. In
  30update-initramfs's update-grub, grub-mkconfig's
  `--target=fs`/`fs_uuid` probes of `/` tolerate failure (`|| echo
  unknown`, `|| true`), should GRUB's XFS driver not know a feature (risk R3).
- 30update-initramfs: MODULES=dep, ostree-aware. dep adds the root fs's
  module (xfs, from `/` in the chroot: the deployment on p3) and the NVMe
  driver. btrfs is not added (only /data is btrfs, mounted after the
  switch). cryptsetup-initramfs finds no crypttab line (a warning at most).
- crypttab: the deployment's own /etc/crypttab (none copied): no line.
- `af_alg_restrict`: never relaxed (no luksFormat).

## 2. The layout on the A100

The A100's Samsung PM9C1a 512 GB (serial S7XMNF0Y787118, 1,000,215,216
sectors of 512, `fdisk -s`/1024 = 488,386 MiB), 16 GB of RAM (a100.conf has
no size; openkylin.md "The layout on the A100" takes MemTotal under the
rescue as 15,900,000 kB; the script reads the real one). Preseed list
`efi;boot;root;backup;data;srv;swap;` (the seed's own order with srv before
swap, so swap stays the `100%` partition), srv 8192 MiB, the rest `default`:

| | MiB (sectors) | GPT name | fs, label | mount |
|---|---|---|---|---|
| p1 | 513: 1-514 (2048-1052671) | EFI (esp) | vfat `ESP` | /boot/efi |
| p2 | 2048: 514-2562 (1052672-5246975) | boot | ext4 `SYSBOOT` | /boot |
| p3 | 102400: 2562-104962 (5246976-214962175) | SYSROOT | xfs `SYSROOT` | / (physical root, /sysroot) |
| p4 | 54265: 104962-159227 (214962176-326096895) | backup | ext4 `KYLIN-BACKUP` | /backup, noauto |
| p5 | 302337: 159227-461564 (326096896-945283071) | data | btrfs `DATA` | /data (type none); /home, /root binds |
| p6 | 8192: 461564-469756 (945283072-962060287) | srv | ext4 `srv` | /srv (-> /var/srv) |
| p7 | 18630: 469756-100% (962060288-1000214527) | logical | swap `SWAP` | swap |

Computed: free 488386 - 512 - 2048 - 54265 (backup) - 8192 - 18632 (swap) =
404737; root `404737*6/10` = 242842, capped 102400 (free >= 204800); data
404737 - 102400 = 302337. Keys appended: `efi-size=512 boot-size=2048
root-size=102400 backup-size=54265 data-size=302337 swap-size=18632`. The
swap partition gets 18630, 2 MiB less than asked (the ESP's extra MiB and
the 1 MiB start), ending where parted's `100%` ends (`table_ok`'s rule:
1000214527 on this disk). Swap moves with MemTotal by 1.2 MiB per MiB, data
the other way.

## 3. BOOTSTRAP: openkylin-bootstrap.sh

All in testvm/realworld/openkylin-bootstrap.sh; `--layout default` must
produce byte-identical behaviour to today (its tests unchanged).

### 3.1 Command line

`openkylin-bootstrap.sh [--layout default|custom] SERIAL ISO KEYS_DIR
HOSTNAME`. Parse one optional leading `--layout WORD` (or `--layout=WORD`),
then exactly four positionals; `LAYOUT=default` otherwise; anything else is
the usage error. USAGE and the header say so. The bs1-all row passes it
literally (rows.json args are free strings), the QEMU script from its
`LAYOUT` environment variable.

### 3.2 Constants (pinned, tested)

```
SRV_MIB=8192
CUSTOM_PARTS='"efi;boot;root;backup;data;srv;swap;"'
CUSTOM_EFI='"fs=fat32;mount=/boot/efi;size=default;"'
CUSTOM_BOOT='"fs=ext4;mount=/boot;size=default;"'
CUSTOM_ROOT='"fs=xfs;mount=/;size=default;"'
CUSTOM_BACKUP='"fs=ext4;mount=/backup;size=default;"'
CUSTOM_DATA='"fs=btrfs;mount=/data;size=default;"'
CUSTOM_SRV='"fs=ext4;mount=/srv;size=8192;"'
CUSTOM_SWAP='"fs=linux-swap;mount=[swap];size=default;"'
```

(Quoted as the seed writes them; get_value strips the quotes with sed.)

### 3.3 Preflight, custom only

- KEYS_DIR needs authorized_keys and the host key pair; **not**
  disk-passphrase (not read, not checked; `KEY` unset). The user's password
  file as today.
- No SM4: skip the `sm4_generic`/`af_alg`/`algif_skcipher` modprobes,
  `kernel_sm4`, both `sm4_use` runs (rescue and live root) and the AF_ALG
  relax around z.sh. Still read and log `af_alg_restrict` and check at the
  end that it is unchanged (cheap proof the custom path never touched it).
- `modprobe xfs btrfs` on the rescue (the checks mount p3 and p5 read-only).
- Live-root tools: add `mkfs.xfs mkfs.btrfs` to the `for t in parted ...`
  list; drop `cryptsetup pvcreate vgcreate lvcreate` from the requirement in
  custom (harmless to keep; keep the list per layout, tested).
- The rest unchanged: disk by serial, no dm device open (z.sh's
  do_os_prober still removes them all), the ISO and squashfs, live root,
  live_pivot, host_swaps_off/back, cmdline_ok.

### 3.4 The GUI's config: gui_cfg and cfg_keys_ok

`gui_cfg` gets the layout as an awk variable. Custom sets (the seed has each
key, so they are replaced in place; none is added):

- `[Encrypty]` `encrypty=false`, `TPMEncrypt=false` (added after the header
  as today); **no `encryptyPWD` written**: the seed's
  `encryptyPWD=@ByteArray(qwer1234)` stays, as the GUI would leave it, and
  11zz-bko-scrub deletes it anyway. The key file argument is not read.
- `[config]` the same as default: `automatic-installation=1`,
  `devpath=/dev/nvme0n1`, `factory-backup=0`, `data-customize-size=false`,
  hostname, username, password (QByteArray from the file), `autologin=0`,
  language `en_US`, timezone `Europe/Paris`.
- `[custompartition]` `disk-custom=true`, `format-disk=true`, `kos-start=1`,
  `kos-end=0`, `custom-partitions=`, `custom-efi=`, `custom-boot=`,
  `custom-root=`, `custom-backup=`, `custom-data=`, `custom-swap=` (all in
  the seed), and `custom-srv=` added after the section's header (the
  `set()`/`inseed` path, as `TPMEncrypt`).

`cfg_keys_ok LAYOUT ...`: custom wants each of those exactly once with that
value; `lvm=false`, `enable-swapfile=false`, `data-device=` (empty),
`data-unformat=false`, `oem-config=false`; `password` a non-empty QByteArray;
`encryptyPWD` either absent or exactly the seed's `@ByteArray(qwer1234)`.
It refuses (they switch the custom scripts onto other paths): any of
`disk-root`, `disk-efi`, `disk-boot`, `disk-backup`, `disk-swap`,
`disk-data` (a non-empty `disk-root` sends 10partition-efi-custom and
13mount-target-custom back and 10partition-efi into autopart's old custom
branch), `parted-efi`, `parted-num`, `parted-boot`, `virtual-machine`, and
`encrypty` other than false. Default mode keeps today's checks (including
`disk-custom=false`).

### 3.5 Jobs

- `prepare/11zz-bko-scrub`: both layouts (in custom it deletes the seed's
  placeholder line); placement check unchanged (`10partition-efi-custom
  11zz-bko-scrub 12mkfs-log`).
- `prepare/20zz-bko-udev`: both (genfstab's UUIDs need it as before).
- `in_chroot/22zz-bko-scrub`: both.
- `in_chroot/98zz-bko-backshot1`: both, unchanged.
- **`in_chroot/26zz-bko-srv`** (custom only; new function `job_srv`), no
  secret, constant text:

```bash
#!/bin/bash
# BackOtter's openkylin-bootstrap.sh (--layout custom), not the installer's:
# kylin-os-installer formats an "other" partition and mounts it at
# /target/MOUNT for the install only; genfstab reads /sysroot, a fresh mount
# of the root partition, so no fstab line ever names it.  The srv partition
# (GPT name srv, ext4 labelled srv) is mounted at the physical root's srv
# (13mount-target-custom's mkdir) below /sysroot, so 27generate-fstab's
# genfstab writes its line as it writes /boot's and /backup's.
bko_dev=$(lsblk -rno PATH,PARTLABEL "$(get_value devpath)" | awk '$2 == "srv" { print $1 }')
[ -n "$bko_dev" ] && [ "$(printf '%s\n' "$bko_dev" | wc -l)" = 1 ]
[ "$(lsblk -dno FSTYPE "$bko_dev")" = ext4 ] && [ "$(lsblk -dno LABEL "$bko_dev")" = srv ]
mountpoint -q /sysroot
[ -d /sysroot/srv ] && ! mountpoint -q /sysroot/srv
mount "$bko_dev" /sysroot/srv
unset bko_dev
```

  Sourced under the installer's `set -e`, so any failed test stops the
  install. lsblk reads PARTLABEL/LABEL/FSTYPE from udev's database (bound by
  20zz-bko-udev; 20setup-chroot mounts sysfs). Placement (custom):
  `21setup-user 22zz-bko-scrub 26zz-bko-srv` and `22zz-bko-scrub
  26zz-bko-srv 27generate-fstab`, replacing default's `21setup-user
  22zz-bko-scrub 27generate-fstab`. The mount lives in z.sh's namespace and
  goes with it (umount_all, stop_procs).

### 3.6 Expected layout: custom_layout_mib

`custom_layout_mib REAL_MIB MEMTOTAL_KB SRV_MIB` prints
`efi boot root backup data srv swap` (the requested sizes) following 1.2
exactly, including the middle-range `free*5/10` and the exits (free < 0
after root; data < 0). A100 at 15,900,000 kB:
`512 2048 102400 54265 302337 8192 18632`. After z.sh the bootstrap compares
the six `*-size=` keys z.sh's copy of the config got
(`$L/tmp/ky-installer.cfg`) with it (`efi-size=512` etc.), and logs them.

### 3.7 The table: table_ok_custom

`table_ok_custom SECTOR_BYTES EFI BOOT ROOT BACKUP DATA SRV` on parted -m's
`unit s print` (stdin): exactly 7 rows; p1 from 1 MiB to `(2+EFI) MiB - 1
sector` (514 MiB), name `EFI`, flags with `esp`; each next row starts where
the previous ended, `BOOT`, `ROOT`, `BACKUP`, `DATA`, `SRV` MiB long, named
`boot`, `SYSROOT`, `backup`, `data`, `srv`; p7 named `logical`, from there
to the same `100%` end `table_ok` computes (`int((disk-2-ents+1)/m)*m-1`).
The fs and flags columns of p2-p7 are not checked (fs types are checked by
blkid below); p1's flags must contain `esp`. Pin the rehearsal's actual table
as a test fixture afterwards, as REH5_TABLE.

### 3.8 Checks after z.sh, custom

In place of the LUKS/LVM checks:

- close_swap as today (p7 is a partition: disk_devs and swaps_on already
  cover partitions).
- table_ok_custom; partition types by `lsblk -rno NAME,PARTTYPE`: p1
  c12a7328-f81f-11d2-ba4b-00a0c93ec93b, p2-p6
  0fc63daf-8483-4772-8e79-3d69d8477de4, p7
  0657fd6d-a4ab-43c4-84e5-0933c84b4f4f.
- No dm device on the disk (`/sys/class/block/<p>/holders` empty for every
  partition) and no crypto_LUKS anywhere on it.
- blkid TYPE and LABEL: p1 vfat ESP, p2 ext4 SYSBOOT, p3 xfs SYSROOT, p4
  ext4 KYLIN-BACKUP, p5 btrfs DATA, p6 ext4 srv, p7 swap SWAP.
- The read-only view (tmpfs at `$C` as today): p3 (`-t xfs -o ro`) at RT,
  p5 (`-t btrfs -o ro`) at data, p2, p1, p4, p6 at `$C/srv`; deployment and
  overlays as today.
- crypttab (through the /etc overlay view): absent or no non-comment line.
- `fstab_ok_custom ROOT BOOT ESP BACKUP SRV SWAP DATA` (UUIDs by the
  rescue's blkid): exactly these lines, nothing else:
  `UUID=<p3> / xfs <any> 0 1`; `/boot ext4`; `/boot/efi vfat`;
  `/backup ext4 noauto 0 0`; `UUID=<p6> /srv ext4 rw,relatime 0 0`;
  `UUID=<p7> none swap defaults`; `UUID=<p5> /data none rw,relatime 0 0`;
  `/data/home /home none defaults,bind`; `/data/root /root none
  defaults,bind`. (XFS's options as findmnt prints them on the rescue's
  kernel are not pinned.)
- The physical root (RT): `srv` a directory (empty: p6 was mounted on it the
  whole install), `backup` a directory, no `data`, `var` present; the
  deployment's `srv` (`readlink $D/srv`) logged, and required to be either
  the link `var/srv` or a directory (Q2 is answered by the log).
- p6's root holds `lost+found` only; p5's root holds `home`, `root`,
  `usershare` (no lost+found on btrfs) and `btrfs subvolume list` (rescue's
  btrfs on the ro mount) shows none; /data's mode logged.
- The booted BLS entry's initramfs (`$C/boot/ostree/openkylin-*/initramfs-*.img`,
  `live lsinitramfs` on a copy in the live root's /tmp, or the rescue's
  `unmkinitramfs`/`cpio` listing) contains `kernel/fs/xfs/xfs.ko*`; without
  it the system can't mount its root (MODULES=dep).
- User, sshd, host key, root's key on DATA (`$C/data/root/.ssh`), ssh and
  avahi enabled, no policy-rc.d: as today.
- Leak check: the secrets file holds the user's password only; same grep
  over RT (minus objects and usr), data, boot, esp, backup, srv.
- NVRAM entry first in BootOrder: as today.
- Facts: `xfs_info` of RT (the rescue's xfsprogs: holt's restore needs it
  there anyway), `btrfs inspect-internal dump-super` features of p5, the
  table, `lsblk -o NAME,SIZE,TYPE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE`.

### 3.9 Teardown and exit

close_disk, cleanup and teardown work unchanged (no VG, no mapping: their
`[[ -e ... ]]` guards skip). `MAP` is still computed (harmless). The final
`af_alg_restrict` check runs in both layouts. Same `BKO-OPENKYLIN-INSTALL-OK`
and exit 3 rule.

### 3.10 Header

Add a paragraph for `--layout custom`: the preseed, the scripts that run
(1.1), the sizes (1.2-1.3), the departure (26zz-bko-srv), what is skipped
(SM4, AF_ALG, the passphrase).

## 4. BOOTSTRAP: openkylin-bootstrap-qemu.sh

- `LAYOUT=custom` (environment; default `default`) passes `--layout custom`
  to the bootstrap on line 419's command.
- Disk: `SIZE=256G` for custom (sparse; about 30 GiB written), so that root
  takes the A100's branch (free >= 204800, root capped at 102400): 8 GiB
  guest, MemTotal about 8,140,000 kB: backup 29127, swap 9539, root 102400,
  data 110326, srv 8192, p7 9536. At 96 GiB root would fall in the middle
  range (half of 61629: 30814) instead; the test pins both.
- `GUEST_OUT` with `LAYOUT=custom`: refused at first (section 7); since the
  user's request of 2026-12-20 it builds the `openkylin-custom` HoltTest guest
  (openkylin.md, "HoltTest guest", "The second guest").
- No disk-passphrase made or staged (the drive's keys/ get the three ssh
  files); no `typer` at the first boot (nothing asks); no
  openkylin-drive/openkylin-nodrive boots (no LUKS family).
- rescue boot: the same teardown checks, with "no mapping of the disk"
  becoming "no dm device on the disk", and af_alg_restrict unchanged with
  the bootstrap's log saying it never relaxed it.
- openkylin boot (disk and drive, from NVRAM, nothing typed), facts as today
  plus `findmnt -R /var`, `readlink /srv`, `systemctl status data.mount
  var-srv.mount srv.mount`, `xfs_info /sysroot`, `btrfs filesystem show
  /data`, `lsinitramfs` of the booted entry's image. Checks:
  - the seven partitions (names, labels, types, PARTTYPE GUIDs as 3.8);
  - `/sysroot` is p3, xfs; `/` is p3 `[/ostree/deploy/openkylin/deploy/<c>.1]`;
  - /boot p2 ext4, /boot/efi p1 vfat, `/data` p5 btrfs (FSROOT `/`),
    /home and /root `p5[/home]`, `p5[/root]`;
  - p6 mounted, ext4, at `/var/srv` with `/srv -> var/srv` (or at /srv if
    the deployment has a directory there: either is accepted, the other
    mismatch fails), and the physical root's `srv` empty;
  - /backup not mounted, p4 ext4 KYLIN-BACKUP;
  - p7 the only swap in use;
  - no dm device, no crypttab line, no cryptsetup mapping;
  - xfs in the booted initramfs;
  - boot finished, no failed unit but KNOWN_FAILED's;
  - user, sshd, avahi, no installer package, os-release: as today;
  - bs1-adopt passes and says "no LUKS volume ... nothing to do", no
    `/etc/backshot1/luks-unlock` record; a second bs1-adopt changes nothing.
- Header: a `LAYOUT=custom` paragraph.
- Optional, not in this script (Q5): a full BackShot1 cycle in QEMU with
  bs1-qemu.py, which attaches its guest as NVMe; MODULES=dep then needs the
  install made on NVMe (this script's default bus), so a scratch guest
  folder written under WORK_DIR (not GUEST_OUT's virtio farm guest).

## 5. BOOTSTRAP: test_openkylin_bootstrap.py

New and changed classes (FUNCTIONS gets `custom_layout_mib`,
`table_ok_custom`, `fstab_ok_custom`, `job_srv`; CONSTANTS the new pins):

- Arguments: `--layout custom` and `--layout=custom` reach "run it as root";
  `--layout bogus`, `--layout` with nothing after it, and five positionals
  without the option are the usage error; no option is default.
- Pins: the eight `CUSTOM_*`/`SRV_MIB` values exactly as 3.2.
- CustomLayout: A100 (488386, 15900000, 8192) gives `512 2048 102400 54265
  302337 8192 18632`; the 256 GiB rehearsal (262144, 8140000) gives root
  102400, data 110326; 96 GiB (98304, 8140000) gives root 30814, data 30815
  (the middle-range half); the floor (free*6/10 < 16384 gives 16384);
  free < 204800 with 60% over 102400 gives half; too small a disk fails;
  every case sums to REAL - (EFI's 1 + 1 MiB) when laid out.
- TableCustom: parted -m rows built like `Table.rows` for the A100 and the
  rehearsal disks (512 and 4096-byte sectors), accepted; each wrong start,
  end (one sector off, 1 MiB off), name (`swap` for `logical`, `ROOT`), a
  missing esp flag, 6 or 8 rows, the default layout's 3-row table: refused.
- ConfigCustom: gui_cfg on SEED (extended with the seed's [custompartition]
  keys) gives each key once with its value, `custom-srv` added, the seed's
  `encryptyPWD` untouched, comments kept, the key file never read (pass a
  path that doesn't exist); cfg_keys_ok accepts it and refuses: `disk-root=`
  present, `data-device=/dev/sdb`, `kos-end=1024`, `custom-srv` missing,
  `fs=ext4` root, `encrypty=true`, `parted-num=3`, `virtual-machine=true`,
  `encryptyPWD` other than the seed's; default mode still refuses
  `disk-custom=true`.
- FstabCustom: the 9-line fstab (with genfstab's header and `#` comments)
  passes; refused: no /srv line, /srv by device path, an empty `UUID=`, a
  second swap (zram0 pri=100), swap by path, /backup without noauto, `/`
  with pass 0, `/` typed ext4, /data typed btrfs (the installer writes
  none), a missing bind.
- JobSrv: run `job_srv`'s text under `set -e` with stub `get_value`,
  `lsblk`, `mountpoint`, `mount` on PATH in a temp tree: one partition
  named srv, ext4, label srv: mounts it at /sysroot/srv; none, two, label
  `data`, fs xfs, /sysroot/srv already mounted, no /sysroot/srv: fails before
  mounting. Placement: `job_placed` accepts the custom in_chroot order and
  the default order still passes for default.
- Scripts/static: in custom mode the script never calls `af_alg_relax`,
  `sm4_use` or reads `disk-passphrase` (grep the custom branches, as the
  AfAlg class does for its windows).
- QEMU (GuestOut / a new RehearsalCustom): `LAYOUT=custom GUEST_OUT=...` is
  refused before anything is made; the custom size is 256G; the bootstrap
  command line carries `--layout custom` only when `LAYOUT=custom`.

Run once: `python3 -m pytest -q testvm/test2/tests/test_openkylin_bootstrap.py`.

## 6. HOLT: bko-holt on the custom layout

### 6.1 What already holds (read in the code)

- `load/ostree.rs` `ostree_problems`: LUKS and LVM are refused only when
  present; this layout has neither, so none of openKylin's LUKS/LVM gates
  (`ith`, `ostree_luks_problems`, the cipher probe) applies. Left: the UEFI
  check (passes), `/` and `/boot` in fstab (both), composefs (note), no
  bootupd (note), the MODULES=dep transport rule (`update_initramfs_ostree`
  and `modules == "dep"`: NVMe to NVMe on the A100 passes), and
  `absent_mount_points` (/data).
- `report/sources.rs` `backup_sources` on ostree matches each mount to its
  fstab entry by device (and `subvol=` for btrfs) and takes fstab's path:
  `/` from /sysroot (XFS p3, root `/`), /boot, /boot/efi, **/srv from
  /var/srv** (p6 matches fstab's /srv by device: the same mechanism as
  Kinoite's /home from /var/home), **/data from /data** (btrfs, top level:
  the `(None, None)` arm wants the mount's `subvol=` to be the top level,
  which `subvol=/` is). /home and /root are aliases (`mounts::alias_of`:
  btrfs mounts with FSROOT /home and `subvol=/` are directories, not
  subvolume roots) and so not sources. The deployment `/`, /usr, /etc,
  /var, /var/lib are aliases or overlays as on the default layout.
- `kylin_backup`: fstab's noauto /backup resolved to p4 gives the hint
  `bko-holt ro-mount /dev/nvme0n1p4 /backup` (partition or LV alike).
- `mount_points_absent` (report.rs): `/data` (the physical root lacks it);
  not `/srv` (the installer's `srv` is there) nor `/backup`.
- `running_var_in_physical_root`: /var is an alias of /sysroot on p3's
  devno: the boot stage's log goes to the physical `var/log/bko-holt`.
- `fstab_none_type` (load/commands.rs): `/data none` without bind is
  mounted for the restore as the fs the dump found on p5: btrfs.
- XFS and btrfs non-root handling exists: probe/xfs.rs, probe/btrfs.rs,
  `mkfs.xfs` with the source's features named on and off (rmapbt, reflink,
  inobtcount, bigtime, nrext64, exchange, parent, metadir:
  load/commands.rs ~6361-6421), btrfs mkfs and subvolume lists.
- The boot stage on ostree remakes nothing (no chroot, initramfs or GRUB):
  the restored /boot's initramfs (with xfs.ko) and GRUB on ext4 come back
  byte for byte.

So no gate needs lifting. The work is proving it with a scenario, and
fixing what the scenario shows.

### 6.2 Scenario: openKylin custom (holt/src/scenarios/openkylin_custom.rs)

A new module (registered in scenarios.rs), reusing openkylin.rs's helpers
where they are `pub(crate)` (or moved to a shared spot): the A100's custom
install after bs1-adopt (which changes nothing here), in small:

- GPT on nvme0n1 (512-byte sectors): p1 `EFI` (ESP GUID, fat32 `ESP`), p2
  `boot` (ext4 `SYSBOOT`), p3 `SYSROOT` (`xfs::sample::image("SYSROOT")`
  with a set UUID), p4 `backup` (ext4 `KYLIN-BACKUP`), p5 `data`
  (`btrfs::sample::image("DATA", ...)`), p6 `srv` (ext4 `srv`), p7
  `logical` (swap GUID, `misc::sample::swap` labelled `SWAP`).
- mountinfo: `/` p3 `/ostree/deploy/openkylin/deploy/<c>.1` xfs; /usr ro +
  kylin's overlay; `/sysroot` p3 `/`; `/var` p3 `/var`; /var/lib and /etc
  overlays; `/data` p5 `/` btrfs `subvolid=5,subvol=/`; `/home` p5
  `/home`, `/root` p5 `/root` (same options); `/boot` p2; `/boot/efi` p1;
  `/var/srv` p6 `/` ext4.
- `/proc/swaps`: `/dev/nvme0n1p7 partition`.
- `/etc/fstab`: 2.'s genfstab text (UUIDs of the samples), no crypttab
  (absent or comments only).
- The physical root: repo config, both deployments, ovl dirs, `var/log`,
  `var/lib`, `var/srv` (dir), `backup` (dir), `srv` (dir), `boot`; no
  `data`; the deployment's `srv -> var/srv` link.
- os-release, ostree-release, /run/ostree-booted, kylin's update-initramfs
  text, `MODULES=dep`, dpkg status (with xfsprogs, btrfs-progs), BLS
  entries, loader.0, ESP files, NVRAM as openkylin.rs.

Tests (each its own `#[test]`):

1. dump: no warnings (in particular no `unmatched_fstab` warning for /srv);
   `physical_root` /sysroot; backup_sources exactly `/` (from /sysroot,
   xfs), `/backup` (from null, hint `bko-holt ro-mount /dev/nvme0n1p4
   /backup`), `/boot`, `/boot/efi`, `/data` (from /data, btrfs, subvol
   top), `/srv` (**from /var/srv**, ext4, p6); `mount_points_absent ==
   ["/data"]`; `update_initramfs_ostree` true; no crypttab entries; the
   swap's device p7.
2. plan onto nvme1n1 (NVMe): no problems; notes: absent /data, `/data` type
   none mounted as btrfs, composefs and bootupd notes; nothing about LUKS,
   LVM or a cipher probe; the partition stage writes 7 partitions with the
   source's starts, sizes, type GUIDs, PARTUUIDs and names (incl.
   `logical`); mkfs: vfat with p1's volume ID, ext4 SYSBOOT/KYLIN-BACKUP/srv
   with their UUIDs, `mkfs.xfs` with p3's UUID, label and feature words,
   `mkfs.btrfs` with p5's UUID and label, mkswap with p7's UUID and label.
3. mount stage: p3 at the target, p2 at /boot, p1 at /boot/efi, p4 at
   /backup, **p6 at `<target>/srv`** (fstab's path in the physical root),
   **not** `<target>/var/srv`; `/data` made (parent's times kept) and p5
   mounted `-t btrfs`; the restore's guard and the boot stage's unmount and
   rmdir of /data as for the default layout.
4. The restore maps source `/srv` to `<target>/srv` (p6's mount), so p6's
   files land on p6; `/` restores both empty directories `srv` and
   `var/srv` into the XFS.
5. Transport: onto virtio-blk refused (MODULES=dep), as the default layout's
   test.
6. The default layout's scenario and every golden plan unchanged (run the
   whole suite).

### 6.3 Code that may need changing (only if a test fails)

- If `/srv` comes out as a source at `/var/srv` (path) instead of `/srv`,
  the device match in `backup_sources` is the place (report/sources.rs);
  restoring /var/srv's files into the root's `var/srv` while load mounts p6
  at `/srv` would lose them from p6: a restore-fidelity bug, so this is the
  test that matters most.
- If `fstab_none_type` passes an option btrfs refuses, or the btrfs mkfs
  from a top-level-only dump differs from the source's features.
- Anything that assumes openKylin's physical root is on a device-mapper
  device or ext4 (grep found nothing outside scenarios and the
  kylin_backup unit tests, which name kylin--vg paths only as data).

No other source change is planned. Restore output for every other system
stays as it is (the scenario is new data); a change found by 6.3 that
alters restore output needs the user's approval and a judge comparison
(CLAUDE.md).

### 6.4 README and docs

holt/README.md, the openKylin line of the supported list: "openKylin 3.0
(3.0 SP1 checked: kylin's ostree with its own overlays, on LVM inside an SM4
LUKS2 container, or on plain GPT partitions from its installer's custom
mode: XFS physical root, btrfs /data, ext4 /srv and noauto /backup;
docs/design/openkylin.md, openkylin-custom.md)". Tests: `testvm/holt-warm
test linux-og-okyc` once.

## 7. The HoltTest guest question

Not needed for the gate: the branch's HoltTest1 (oky3) already passed on the
default layout, and any testbed's BackShot1 counts for the hardware gate
(user, 2026-12-14). The custom layout's restore path is generic holt (plain
partitions, XFS, btrfs, ext4), covered by the scenario (6.2) and BackShot1
on the A100. A guest of this layout would be a second openKylin farm guest,
beyond the user's 2026-12-13 exception (one guest, one host), and would need
vm-mount/ht1 work for plain partitions with XFS physical root and the
missing /data (its `kylin` blocks assume the default layout). Recommendation:
none; ask the user if they want one (Q6).

Answered (user, 2026-12-20): "Run HoltTest1 on the custom layout". The
`openkylin-custom` guest (`LAYOUT=custom GUEST_OUT=...`, virtio, 256 GiB) and
what vm-mount and ht1.sh needed for it are in openkylin.md, "HoltTest guest",
"The second guest": ht1.sh's `openkylin*` branches already fit it, and
vm-mount's kylin block mounts the XFS root's snapshot with `nouuid`.

## 8. BS1: BackShot1 on the custom layout

### 8.1 What already holds

- bs1-adopt: no LUKS volume on the disk, so `luks_adopt` says "nothing to
  do"; no family, no record (`unlock_check` gives none).
- `check_coverage` (bs1-common): p1-p3, p5, p6 are mounted (p6 at /var/srv,
  by its SOURCE), p7 is swap (not in REAL_FS), p4 is openKylin's noauto
  /backup: `kylin_backup_dev` evaluates fstab's `UUID=` (`findmnt -s -e`) to
  /dev/nvme0n1p4, a partition as well as an LV.
- `kylin_backup_hinted`, `mount_hints`: the hint names p4; ext4 ro-mount.
- `ostree_mount_points`: /data made in the running /sysroot (XFS, rw), and
  its record's id `%i:%.9W` has a birth time on XFS v5 (better than the
  ext4 128-byte-inode case).
- The tree (make_tree): `from` bound on TREE/path: /srv from /var/srv onto
  TREE/srv (the installer's directory, present); /data on the made mount
  point; /home and /root are aliases.
- bs1-ostree `uncovered_subvolumes` and `space` now see one btrfs file
  system (/data, top level, no subvolumes): no problem, and its usage is
  recorded and compared within 5%.
- bs1-verify's btrfs subvolume compare (none on either side), the
  mount-point checks (`ostree_absent_same`, `drop_tree`), manifest.

### 8.2 Gap that blocks any openKylin run (both layouts): bs1-ostree is Fedora's

BackShot1 has not yet run a backup on openKylin (only rehearsal twelve's
install, boots and bs1-adopt). Its ostree path assumes Fedora's tools:

- `bs1-ostree preflight` runs `rpm-ostree status --json`: openKylin has no
  rpm-ostree, so `out()` raises MissingTool, preflight exits 2 ("couldn't
  tell") and bs1-backup dies at `ostree_preflight` (phase 1, before the dump
  and again after it).
- `bs1-ostree record` needs `getenforce` (SELinux; likely absent on
  openKylin), `grub2-editenv /boot/grub2/grubenv` (Debian's is
  `grub-editenv /boot/grub/grubenv`), `rpm-ostree`: MissingTool, exit 2.
- bs1-verify's ostree block: "rpm-ostree's deployments are the baseline's",
  "`/` is a composefs overlay" (openKylin's / is the deployment's bind of
  the physical root), "rpm-ostree status works", "bootupctl status says At
  latest version" and "bootupd-state.json is the baseline's" (no bootupd;
  the record has `-`, which `at_latest` doesn't accept).
- `bs1-ostree boot-check` (`check-boot`) compares `root_fs` against
  composefs, and rpm-ostree.

Design (an openKylin arm, keyed on os-release `ID=openkylin` with
`/run/ostree-booted`, as `kylin_backup_dev` is):

- bs1-ostree: `is_openkylin()`; on openKylin `rpm-ostree` and `getenforce`
  are optional tools (their record lines `-`, or left out); `preflight`
  reads `ostree admin status` instead: no `(staged)` deployment, the first
  listed deployment is the booted (`*`) one (nothing pending), plus
  `uncovered_subvolumes`; `record`'s grubenv from `grub-editenv
  /boot/grub/grubenv list` when `/boot/grub/grubenv` exists, else Fedora's;
  `boot_check`'s root check on openKylin: `/`'s FSTYPE the baseline's
  physical root type and its FSROOT the booted deployment
  (`/ostree/deploy/openkylin/deploy/<c>.N`), not composefs.
- bs1-verify: in the `is_ostree` block, the rpm-ostree, composefs,
  `rpm-ostree status`, `bootupctl` and `bootupd-state` checks only off
  openKylin; `ostree fsck`, `ostree admin status`, deployments, BLS
  entries, loader, cmdline, links, lsattr (the deployments' `+i`: this is
  where the XFS restore of the immutable flag is checked), space, grubenv
  boot_counter stay.
- bs1-common `UPDATERS`: openKylin's updater units, once known from the
  rehearsal (`systemctl list-timers`, `list-unit-files '*update*'`; Q4), so
  hold_updates stops them during the run.
- testvm/ostree_paths.py: check it reads openKylin's BLS layout
  (`/boot/loader -> loader.0`, `ostree=/ostree/boot.0/openkylin/<bootcsum>/N`);
  a test with openkylin.rs's tree's entries (no change expected).
- Tests: test_bs1_ostree.py, openKylin cases for preflight (no rpm-ostree;
  staged; pending; clean), record (no getenforce, Debian grubenv), boot_check
  (xfs and ext4 roots, wrong deployment); test_bs1_openkylin.py's
  CallSites for the bs1-verify guards.

### 8.3 Custom-layout specifics

- test_bs1_openkylin.py: KylinBackup and Coverage cases with /backup on a
  partition (`UUID=` evaluating to /dev/nvme0n1p4) and an ext4 p6 mounted
  at /var/srv counted as mounted; MountPoints on a tree whose `srv` exists
  and `data` doesn't (only /data made).
- bs1-all/rows.json: a new row `bs-openkylin-custom` beside `bs-openkylin`:
  os "openKylin 3.0 SP1", stack "kylin-os-installer 0.2.2 replay, custom
  mode (disk-custom): GPT, 513M ESP, 2G ext4 /boot, XFS root with the ostree
  sysroot, ext4 noauto /backup, btrfs /data, ext4 /srv, swap partition;
  GRUB; no encryption", script `openkylin-bootstrap.sh`, args `["--layout",
  "custom", "{SERIAL}", "{INPUT:openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso}",
  "{KEYS}", "{HOST}"]`, the same input and `ok`, `limit_min` 90, lane
  a100, `attended` false, `unlock` "none", `extra_checks` ["check-boot"],
  mode "steps" (cycle refuses ostree), halves I, R, B, `first_boot_typed`
  false, the same `waiting` text, notes pointing here.
- README.md (backshot1): the openKylin lines: both layouts, the row, the
  openKylin arm of bs1-ostree.
- vm-mount/ht1: no change for BackShot1; for the HoltTest guest see section 7.

Tests: `python3 -m pytest -q testvm/test2/tests/test_bs1_openkylin.py
testvm/test2/tests/test_bs1_ostree.py testvm/test2/tests/test_ostree_paths.py`
and testvm/test2/tests/test_bs1_all.py (it reads rows.json), once.

## 9. Risks

- **R1 /data with fstab type `none` on btrfs.** Rehearsal twelve's ext4
  /data mounted at boot, but by what is not known (libmount with `-t none`
  fails on the rescue; kylin's initramfs scripts `systemkybackup`/`kybackup`
  mount /data in some paths). If the initramfs mounts it, btrfs.ko isn't in
  a MODULES=dep image and /data fails. The rehearsal's `systemctl status
  data.mount` and the boot's findmnt settle it. If it fails, the installer's
  own result doesn't boot cleanly with btrfs /data: ask the user (change the
  data fs, or add btrfs to the initramfs by a bko job: a departure).
- **R2 /srv's departure** (1.5). Without it p6 is unmounted and BackShot1
  stops; with it fstab has a line the installer wouldn't write.
- **R3 XFS features vs GRUB.** mkfs.xfs (the live root's xfsprogs, run under
  the rescue's 7.3 kernel, which may turn on kernel-dependent defaults such
  as exchange and parent) can make a root GRUB 2.12 can't read. GRUB never
  reads it at boot (separate /boot), and grub-mkconfig's fs probes of `/`
  tolerate failure, so at worst update-grub logs an error. The kernel
  openKylin boots (7.0) supports everything up to 6.13's metadir. holt
  restores with the same feature words. The facts log xfs_info.
- **R4 xfs in the initramfs** (MODULES=dep detects `/` from the chroot's
  mount table; the default layout's image had xfs only through BackShot1's
  family D hook). Checked by the bootstrap (3.8) and the rehearsal.
- **R5 the `/srv` source mapping in holt** (6.3, test 1 and 3).
- **R6 the immutable deployments on XFS**: the restore must put `+i` back
  after filling them; bs1-verify's lsattr record compares it.
- **R7 bs1-ostree's Fedora assumptions** block every openKylin BackShot1 run
  until 8.2 is done.
- **R8 the 26zz job's lsblk**: PARTLABEL and LABEL come from udev's
  database; p6's mkfs ran minutes earlier (the squashfs copy and ostree
  deploys in between), so its change event is long processed. A stale
  database fails the job loudly (set -e), not silently.
- **R9 the A100's MemTotal** moves swap and data (estimate 15,900,000 kB);
  the script reads the real one, so only this document's table is an
  estimate.
- **R10 disk space in QEMU**: a 256 GiB sparse image writes about 30 GiB;
  rehearsals need `cmp-run.sh --reserve-ssd 50 10` on Chopin and old rehN
  images deleted (openkylin-status memory).

## 10. Open questions

- Q1: /srv: keep the 26zz-bko-srv job (fstab line by genfstab, mounted at
  /var/srv through the deployment's link), or leave the installer's result
  (p6 unmounted; BackShot1 would then need to back up an unmounted
  partition, which it refuses today)? The design assumes the job.
- Q2: is the deployment's `/srv` the link `var/srv` (as the squashfs's
  root) or a directory? The bootstrap and rehearsal log it; both designs
  work, the checks accept either.
- Q3: who mounts /data at boot (systemd with type none, or kylin's
  initramfs)? Decides R1.
- Q4: openKylin's update services and timers, for bs1-common's UPDATERS.
- Q5: run a full BackShot1 cycle in QEMU (bs1-qemu.py on an NVMe scratch
  guest) before the A100, or go from the install rehearsal straight to the
  A100?
- Q6: a HoltTest guest of the custom layout (a second openKylin guest,
  beyond the 2026-12-13 exception)? Recommendation: no.
- Q7: other "interesting" knobs the installer's custom mode offers and this
  design leaves at the seed's: `kos-end` (unallocated space at the end of
  the disk), `kos-start` > 1, a `free-size` data partition. Not used.

## 11. Work split

Three disjoint file sets; each can be implemented and tested alone (BS1's
8.2 does not depend on the others; BOOTSTRAP's rows.json entry is in BS1).

- **BOOTSTRAP**: testvm/realworld/openkylin-bootstrap.sh (3.1-3.10),
  testvm/realworld/openkylin-bootstrap-qemu.sh (4),
  testvm/test2/tests/test_openkylin_bootstrap.py (5).
- **HOLT**: holt/src/scenarios/openkylin_custom.rs and scenarios.rs (6.2),
  any fix 6.3 needs in holt/src, holt/README.md (6.4).
- **BS1**: testvm/realworld/backshot1/{bs1-ostree,bs1-verify,bs1-common,README.md,bs1-all/rows.json}
  (8.2, 8.3), testvm/ostree_paths.py if 8.2's test shows a need,
  testvm/test2/tests/{test_bs1_ostree.py,test_bs1_openkylin.py,test_ostree_paths.py,test_bs1_all.py}.

Rules for all three: work in ~/git/backotter-os-openkylin on os/openkylin;
commit under /tmp/bko-commit.lock with explicit pathspecs; no farm runs,
QEMU rehearsals or A100 use (the rehearsal and the A100 need the user's
go-ahead; ask before the A100); restore fidelity first.
