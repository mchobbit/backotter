# EasyOS on the Thinkpad (bootstrap + BackShot1)

Status 2026-12-11: image downloaded and inspected on Bigfoot (`og1/20261208`);
it can be bootstrapped with nothing typed (below). Scripts not written yet
(the first writer stopped at a usage limit with nothing saved); the holt
plan below is approved.

Status 2026-12-12 (os/easyos; an earlier state merged into main as
d5df174a at the user's word): **BackShot1 PASSes on the A100** (run
`easyos-7.5.3-20261212-192338`, driven from Bigfoot; re-verify 0 unexpected
differences after 628f920f). Before it: the QEMU rehearsal, bko-holt's
support (reviewed twice), HoltTest1 `easyos` (eo3, judge result approved by
the user) and a full BackShot1 cycle in QEMU all PASS. Open for the user:
whether load should reset EasyOS's running flags `.fsckme.flg` and
`.XLOADED` (restore output; below), and merging os/easyos into main.
The user decided on 2026-12-12 ("Do it"): load resets them for a dump of
a running EasyOS (deviation 11, below); HoltTest1 (eo4) and BackShot1 are
to be run again with that bko-holt.

Status 2026-12-12, later (os/easyos, on Puppy's BackShot1 support): the
BackShot1 scripts are written and unit-tested ("BackShot1 scripts as
built", below); not yet rehearsed in QEMU, not run on the A100.

Download, 2026-12-11: easyos.org answers scripted requests (curl) with a
JavaScript "request is being verified" page, not the file, so the vendor's
7.5.7 cannot be fetched unattended. The mirrors lag: distro.ibiblio.org and
ftp.nluug.nl (`easyos/amd64/releases/excalibur/2026/`) stop at 7.5.3. At the
user's word the image used is the mirror's 7.5.3:
`https://distro.ibiblio.org/easyos/amd64/releases/excalibur/2026/7.5.3/easy-7.5.3-amd64.img`,
1234173952 bytes, MD5 `4fb7b41543dae1f317dad404c17c38a2` (the mirror's
md5sum.txt, checked), SHA-256
`08b06fc3b289923a82bdf3e0bdbe9cef0ef611b520ddecc62d9b85440bc373b4`.
Kept on Bigfoot in `~/backotter-work/easyos-dl/`. Moving to 7.5.7 later means
a new pin and a new look at the skeleton numbers below.

## The image (7.5.3, inspected 2026-12-11)
- MBR (label-id 0x122b88eb). p1 sectors 2048+96256 (47 MiB), type ef, boot
  flag, FAT16 label `EASYOS1` UUID 7F0F-41C8: `limine.conf`,
  `limine-bios.sys`, `EFI/BOOT/BOOTX64.EFI` and `BOOTIA32.EFI` (Limine).
  p2 sectors 98304+2310144 (1128 MiB), type 83, ext4 label `easyos2`, UUID
  0be90b8b-f199-4087-a35e-8c30e52b6bf4, features include `encrypt` and
  `metadata_csum` (no orphan_file). p2 holds only `easyos/{vmlinuz,initrd,easy.sfs}`.
- limine.conf: `timeout: 0`, one entry, `kernel_path: boot(2):/easyos/vmlinuz`,
  cmdline `rw intel_iommu=igfx_off wkg_uuid=<p2 UUID> wkg_dir=easyos/`.
  No NVRAM entry is needed: the removable path boots.
- initrd: plain cpio, BusyBox `/init` plus `inc/*`. Kernel 7.2.12.
  - First boot (no `easyos/.session`): `inc/03first-boot-kb-pw` makes
    `containers releases files sfs .session .tempwork data`, asks keyboard
    and password (`read -t 300` each), copies `/skeleton/{containers,releases,files,sfs}`,
    writes `sfs/settings/initrd/CONFIG` (`KEYMAP=`, `ALLOW_ASK_PW=`,
    `KB_HW_PROFILE=`) and `keymap.<profile>`, makes `.session/session1/root`
    (700) and `.session/tempwork`. With a password it sets fscrypt policies.
  - Language: asked unless `easyos/.qlang` exists (`inc/02read-wkg`).
  - Later boots (`inc/04next-boot-kb-pw`): asks keyboard only if
    `keymap.<NEW_KB_HW_PROFILE>` is missing; asks a password only if
    `releases` has an fscrypt policy; else a menu that boots on its own after
    15 s.
  - `inc/05first-boot-extra`: if `.session/session1/etc/shadow` has no root
    line, asks a root password (`read -t 300`); also makes a GnuPG key pair
    in `/root/.gnupg` (no prompt).
  - Grows p2 to the disk's end on boot only while p2 is still the skeleton
    (start 98304, 1128 MiB): `inc/01resize-wkg`, fdisk + resize2fs.
  - Root: overlay, lower `easy.sfs`, upper `easyos/.session/session1`,
    work `.session/tempwork` (redirect_dir, metacopy, index off). With
    `EOS_TOP_LEVEL_ZRAM=1` (the build default) the upper is zram and
    shutdown asks whether to save; `easyos/.zramtl.flg` containing `0`
    overrides it: changes go straight to `.session/session1`, nothing asked.
- easy.sfs (zstd squashfs, 1.07 GiB): `/etc/os-release` says **Devuan 6
  (excalibur)**, `ID=devuan`; EasyOS is known by `/etc/DISTRO_SPECS`
  (`DISTRO_NAME_NORMAL='EasyOS'`, `DISTRO_VERSION=7.5.3`). Present: OpenSSH
  `sshd` with `/etc/init.d/sshd` (mode 644: off by default, as are
  dropbear and dbus; `rc.services` runs executable init.d scripts), bash,
  python3, rsync, efibootmgr, sfdisk, ssh-keygen, `xfs.ko`, `/usr/sbin/init`.

## Verdict
- **Install by bootstrap: possible, nothing typed.** `dd` the image, then
  write offline what the first boot would: `.qlang`, the working folders
  and skeleton copies, CONFIG and `keymap.<profile>`, root in
  `.session/session1/etc/shadow`, `.zramtl.flg` = 0. No fscrypt policy, so
  no password prompt; the boot menu times out by itself. sshd is in the
  image; it only needs enabling, a key and a config in the session layer.
- **BackShot1: not today.** The BackShot1 scripts and bko-holt both refuse this
  layout. It needs new code in `holt/src`, which changes restore output and so
  needs the user's approval and an fsmeta/judge comparison.

## Vendor facts
| Fact | Source |
|---|---|
| Current release 7.5.7, 2026-12-02, Excalibur series (Devuan packages) | bkhome.org/news/tag_easy.html |
| `easy-7.5.7-amd64.img`, about 1.14 GiB | easyos.org/releases/7.5.7/ |
| MD5 `8188978cbe14ae327f69d70617ec2cfd`; no SHA-256 or signature published | easyos.org/releases/7.5.7/md5sum.txt |
| Install: `dd` to the whole drive; the first boot grows the ext4 partition | easyos.org/install/how-to-install-easyos-on-a-new-ssd.html |
| Limine on a small FAT partition; kernel cmdline `wkg_uuid=... wkg_dir=easyos` | easyos.org/install/how-to-install-easyos-on-your-hard-drive.html |
| Root is overlayfs over `easy.sfs`; by default changes live in RAM and are saved to `easyos/.session` on "save" or at shutdown | bkhome.org/news/202510/redesign-of-init-script-in-initrd.html, easyos.org/tech/how-easy-works.html |
| First boot asks keyboard layout and a password (ENTER or timeout: `woofwoof`); answers go to `easyos/sfs/settings/initrd/CONFIG`, format unseen | the same init post; bkhome.org/news/202602/default-password-for-root-is-woofwoof.html |
| Folder encryption (ext4 fscrypt) is optional; with a password set, every boot asks for it | easyos.org/tech/how-easy-works-part-2.html (2023) |
| BusyBox init; users root and zeus | bkhome.org/news/202601/sysvinit-core-and-initscripts-incompatible-with-easyos.html |

Still open: wired DHCP and firewall defaults; the keyboard hardware profile
string on the A100 (an unknown one means a keyboard prompt, `read -t 300`,
which times out); `ask-language`'s behaviour without `.qlang`.

## What it needs

### Bootstrap (`testvm/realworld/easyos-bootstrap.sh`)
1. Target disk by serial only, with kubuntu-bootstrap.sh's safety checks.
2. Pin the image by a SHA-256 recorded at first download (MD5 is all the vendor
   gives), then `dd` it.
3. Answer the first boot in advance (CONFIG file, `.session`), or find that it
   needs the console once. No folder encryption.
4. Seed into the persistent layer: SSH server, its start hook, root's
   `authorized_keys`, the fixed host key, hostname, wired DHCP.
5. Check: Limine at `EFI/BOOT/BOOTX64.EFI`, `wkg_uuid=` matches the ext4
   partition.

### SSH
Root, key only, replacing the `woofwoof` default. OpenSSH if the image or its
package manager has it, otherwise seeded offline. Saving at shutdown must work
unprompted, or BackShot1's reboots lose state or hang.

### Mounting a drive (found in the rehearsal, 2026-12-12)
EasyOS's `mount` is a script over BusyBox 1.36.1's. Without `-t`, BusyBox tries
only the types already in `/proc/filesystems`. XFS is a module (`xfs.ko`, alias
`fs-xfs`) that isn't loaded at boot, so `mount LABEL=mybig512 DIR` failed in
the rehearsal. LABEL= itself resolves (BusyBox's volume_id knows XFS).

Mount the drive like this: `modprobe xfs`, then find the device with
util-linux's `blkid -c /dev/null -o device -t LABEL=...`, then
`mount -t xfs DEV DIR`. Don't rely on `/dev/disk/by-label`: the stock
`/usr/lib/udev/rules.d/60-persistent-storage.rules` is renamed `...HIDE`
(a copy sits in `udevEOS/`, unchecked).

`backshot1`'s DRIVE line runs `modprobe -q xfs` first. It passed the
rehearsal, but there the drive is a plain XFS. On the A100 (2026-12-12) the
drive is a hybrid Ubuntu ISO, with mybig512's XFS on its fourth partition.
There an untyped `mount LABEL=mybig512` mounted that partition as iso9660,
read-only, with the ISO's files. adopt then failed with "No such file or
directory".

Since then the Linux lane's DRIVE line mounts with `mount -t xfs LABEL=`.
Every staged step also checks, after DRIVE, that the drive holds
`backshot1/`, and names the file system if not. `stage` skips that check,
since it makes the directory. bs1-qemu.py mounts its ext4 drive with
`-t ext4`, and the rehearsal's mount on the rescue uses `-t xfs`.

### The stick's serial (found on the A100, 2026-12-12)
The same renamed rules leave udev with no `ID_SERIAL*` for USB disks, so
lsblk's SERIAL is empty for both the stick and the drive, and the SCSI
device's own `serial` attribute fails with ENXIO. bs1-to-stick then matched
no stick against bs1.conf's STICK_SERIAL ("serial none") and stopped.

bs1-to-stick now matches through bs1-common's `disk_serial`. It takes
lsblk's SERIAL when there is one, as before. Otherwise it reads the iSerial
the way udev's usb_id makes ID_SERIAL_SHORT for a usb-storage disk: the
`serial` attribute of the USB device the disk hangs from, which is the
nearest ancestor of `/sys/block/DISK/device` with `idVendor` and
`idProduct`. As in usb_id, a control byte, a byte above 0x7f or a comma
means no serial; outer spaces are trimmed, inner runs become `_`, and any
other byte outside `[0-9A-Za-z#+.:=@_-]` becomes `_`. So the value equals
what lsblk shows on distros whose udev does set it (FC27186B4E209 for the
A100's stick).

### Plan for BackShot1 and bko-holt (2026-12-11; approved by the user 2026-12-12)
Modelled on Puppy's support (holt/src/puppy.rs, load/puppy.rs, bs1-common
`is_puppy`), which is the same family (Kauler's init, `DISTRO_SPECS`,
`PUPSTATE`, overlay over sfs files on ext4), with Tiny Hat's MBR/FAT handling
where Puppy's GPT differs.

Danger today: easy.sfs carries `/etc/rc.d/PUPSTATE`, so holt's
`puppy::live_os` and bs1-common's `is_puppy` would take EasyOS for Puppy,
and without that, os-release (`ID=devuan`, `VERSION_ID=6`) would make it
Devuan 6, a supported OS whose restore (fstab, initramfs, GRUB) would be
wrong here. The first change is to tell EasyOS apart before both.

bko-holt (`holt/src`; changes restore output, so approval plus an
fsmeta/judge comparison):
1. `easyos.rs`: detection live (`DISTRO_SPECS` `DISTRO_NAME_NORMAL='EasyOS'`
   plus the kernel cmdline `wkg_uuid=`/`wkg_dir=`) and offline (a partition
   whose `easyos/` has `vmlinuz`, `initrd`, `easy.sfs`), checked before
   `puppy::live_os` and os-release; an os-release made from `DISTRO_SPECS`
   (`ID=easyos`, version 7.5.3) and an osrel row; `boot.easyos` in the
   layout (wkg UUID and dir, Limine files, sfs size and SHA-256).
2. Live dump only when the upper is on disk: `.zramtl.flg` = 0 and the
   overlay's upper is `.session/session1` (as Puppy accepts PUPMODE 12 only);
   zram mode refused live with the reason, offline (`--disk`) allowed.
   Refuse any fscrypt policy (`releases`, `files`, `.session`, `containers`):
   encrypted names and contents cannot be restored exactly. Lockdown
   (`.lockdown.flg`) refused.
3. Backup tree: the two partitions, never the merged `/`: the ext4 where
   EasyOS keeps it (`/mnt/<wkg dev>`, found by `wkg_uuid`) and the FAT, which
   nothing mounts, read-only under `/run/easyos/esp` (Puppy's pattern). The
   upper's whiteouts and `trusted.overlay.*` xattrs kept as files and
   attributes.
4. `load/easyos.rs`: MBR as the dump has it (types, boot flag, starts; only
   the ext4 may change size); keep the ext4 UUID (Limine's `wkg_uuid=`) and
   label, its features including `encrypt`, and the FAT volume id and label;
   refuse `--new-uuids`. `.session/tempwork` restored empty (overlay
   scratch). Boot stage regenerates nothing (no fstab, initramfs, loader
   install or NVRAM entry: Limine boots from the removable path) and checks
   the restored kernel, initrd, easy.sfs, limine.conf and BOOTX64.EFI against
   the dump. Log beside `easyos/`, never in the upper.
5. A scenarios module and an offline test cell (from a QEMU install made by
   easyos-bootstrap-qemu.sh), and the fsmeta/judge comparison.

BackShot1 scripts (testvm/realworld/backshot1):
- bs1-common: `is_easyos` before `is_puppy` (and `is_puppy` false on
  EasyOS); root_mount and coverage of the two partitions; `system_settled`
  and failed-unit checks for BusyBox init; package list from EasyOS's
  `/root/.packages`.
- bs1-backup: preflight accepts the overlay root as Puppy's does; mounts
  the FAT read-only; refuses zram mode with holt's reason.
- bs1-adopt: an EasyOS branch (init.d mode bits via rc.services), not the
  silent sysv fallback.
- bs1-manifest: map `.session/session1` paths to the running ones (as
  SteamOS and Puppy); EasyOS churn list (GnuPG, `sfs/settings/initrd/`,
  `.tempwork`, `releases/`).
- bs1-restore and bs1-verify: accept this root; `.session/tempwork` empty
  after load, as Puppy's `work/`.

### bko-holt support as built (os/easyos, 2026-12-12)
`holt/src/easyos.rs` (detection, boot.easyos), `holt/src/load/easyos.rs`
(mount, restore globs, boot stage), the `("easyos", "7", "EasyOS 7.5")`
row in `osrel.rs`, `scenarios/easyos.rs`; hooks beside Puppy's in `lib.rs`,
`report.rs`, `bugreport.rs`, `luksheader.rs`, `source/open.rs`
(`easyos_wkg`), `other/offline.rs`, `other/mod.rs` and load's
`commands.rs`, `snapcore.rs` (boot areas), `status.rs`, `unrecognised.rs`,
`reformat.rs`.  `puppy::live_os` and `puppy::live` say no on EasyOS.

Facts read off the image's own initrd (`inc/07new-version`,
`inc/09mnt-easy-sfs`, `inc/layer0`-`layer3`, `inc/15prepare-switch`) and
easy.sfs (`/etc/rc.d/rc.sysinit`), 2026-12-12, that the plan didn't have:
- The first boot moves `easyos/easy.sfs` to
  `easyos/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs` (with
  `releases/easy-7.5.3/{vmlinuz,initrd,easy.sfs ->}` copies), and every
  later boot deletes an `easyos/easy.sfs` it finds.  An installed EasyOS
  has no `easyos/easy.sfs`.
- The initrd rewrites `/etc/rc.d/PUPSTATE`: `PUPMODE=6`, `EOSMODE` (bit 0
  sfs in RAM, bit 1 session in zram), `WKG_UUID`, `WKG_DEV`, `WKG_DIR`,
  `EOS_TOP_LEVEL_ZRAM`, `BOOT_LOCK` (lockdown).
- In zram mode (`layer2`/`layer3`) `.session/session1` is a lower layer
  and the upper is `/easy_rw/mainrw`.
- `/run` is a plain directory of the session (rc.sysinit mounts no tmpfs
  there): a live dump makes no directory or mount under it.
- The MBR's code is Limine's BIOS stage 1 ("LIMINE"), and sectors 1-60
  hold its stage 2: the image boots by BIOS as well as by UEFI.

Deviations from the plan, each with its reason:
1. Offline detection: not "easyos/ has vmlinuz, initrd, easy.sfs" (no
   booted install has easy.sfs there) but the FAT's limine.conf
   (`wkg_uuid=`, `wkg_dir=`) naming an ext4 whose working directory has
   `vmlinuz`, `initrd` and either `easy.sfs` (never booted) or `sfs/` and
   `releases/`.  The release, and so the sfs's path, comes from the
   initrd's `etc/DISTRO_SPECS` (a plain newc cpio in 7.5.3, read in Rust);
   live from `/etc/DISTRO_SPECS`.  The boot stage checks that sfs (size and
   SHA-256), wherever the dump found it.
2. Live detection by `DISTRO_NAME_NORMAL='EasyOS'` alone; the cmdline's
   `wkg_uuid=` is then required, and its absence refused (`cmdline`), so an
   EasyOS booted otherwise is refused as EasyOS, never read as Puppy or
   Devuan.  PUPSTATE's `EOS_TOP_LEVEL_ZRAM`/`EOSMODE` bit 1, `BOOT_LOCK`,
   and the overlay's `upperdir=` (must be
   `/mnt/<dev>/<wkg_dir>/.session/session1`) are checked besides
   `.zramtl.flg`.
3. Added: boot.easyos.boot_areas (the MBR's 440 bytes of code and the gap
   up to sector 2048, base64 with SHA-256s, Tiny Hat's reader) and the
   boot stage's `bko-holt boot-areas` writing them back byte for byte.
   The plan refuses areas that it wouldn't write (code over 440 bytes, a
   gap not at sector 1 in whole sectors, or one that reaches the FAT).
   Without it the restored disk would lose the BIOS boot the source had
   (restore fidelity).  The disk id and the table stay the partition
   stage's (the MBR label-id, types and boot flag are kept by it).
4. The kernel and initrd are checked by size and SHA-256 too, and the FAT's
   limine.conf and BOOTX64.EFI by SHA-256 (the plan said "checks ...
   against the dump").
5. The osrel row matches the major (`7`) as every row does; `easyos.rs`
   refuses a DISTRO_VERSION outside 7.5.x and warns (`version`) on one
   other than 7.5.3.
6. fscrypt: told by the inode flag FS_ENCRYPT_FL (FS_IOC_GETFLAGS) on
   every directory of the working partition (the backup is all of it),
   not only on EasyOS's `releases`, `files`, `.session`, `containers`:
   easy.sfs ships fscryptctl and the ext4 has `encrypt`, so a policy can
   be anywhere (review, 2026-12-12).  Flags or entries that can't be read
   are refused as well (unknown is not "no").  A directory that is deleted
   or moved while the walk runs (a live EasyOS writes its session there) is
   passed over, so one moved to where the walk has been already isn't seen;
   the partition itself going away is refused.  The walk stays on the
   partition's file system and follows no symlink.  A name that isn't
   UTF-8 is no reason to refuse; a message shows it with U+FFFD.
   The cmdline is split as the kernel splits it (double quotes removed per
   value); an empty `wkg_uuid=` counts as none.  An unsafe `wkg_dir`
   (cmdline or limine.conf) is refused before anything under it is read.
7. Geometry at load: the FAT keeps its start and size, the working
   partition its start; only it may change size (`--fit`).  A restored
   partition of another size is not grown by EasyOS (`inc/01resize-wkg`
   grows only the image's 1128 MiB p2), said in a note.
8. The tree's path for the working partition is `/mnt/<kernel name as
   dumped>` (live `/mnt/nvme0n1p2`; offline the rescue's name for it).
   Nothing in EasyOS reads that path; load mounts it there.
9a. lost+found (HoltTest1 eo1's fsmeta, 2026-12-12): the image's ext4 has
   none at its root, and load's mke2fs makes one.  The dump records
   `wkg.root_lost_found`; where it is false, load's mount stage removes,
   right after mounting the working partition and before the restore
   (which then sets the root's mtime), a lost+found that is exactly
   mke2fs's: a directory, not a link, 0:0, mode 0700, empty.  Anything
   else there is left and said; a dump without the key (older) changes
   nothing.  Only once after this load's own format stage made the ext4:
   that stage's last command leaves a mark in RUN_DIR
   (`easyos-mkfs-lost-found`) and the removal consumes it, so a mount stage
   run again on a resume (or after a reboot) never removes the restored
   one (review, 2026-12-12).
9. `source open` refuses an EasyOS working partition (`easyos_wkg`) and
   points at `dump --disk`, as it does Puppy's.
10. BackShot1 scripts: written once Puppy's BackShot1 support
    (7e80f3c7 and the rest, from og1/20261211) was in this branch, on
    its framework ("BackShot1 scripts as built", below).
11. The running flags (restore output; the user's decision, 2026-12-12,
   "Do it"): a live snapshot always holds the working directory's
   `.fsckme.flg` (rc.sysinit writes `DEV,ext4,` at each boot, rc.shutdown
   removes it) and, while X runs, `.XLOADED` `true` (xwin writes `false`,
   5 bytes, no newline, in place when X exits cleanly). Restored as they
   were, the restored first boot is one after an improper shutdown (the
   initrd's init runs `e2fsck -p -f`, whose pass 3 makes a lost+found the
   source's ext4 hasn't) and the first X start waits on a 30-second "X
   exited uncleanly" dialog. For a dump of a running EasyOS
   (`boot.easyos.live`), load's boot stage, after the restore's check and
   Limine's boot areas (so a failure of this step leaves a disk that
   boots) and just before the log copy, puts them back as a clean
   shutdown and X's clean exit leave them (`load/easyos.rs` `flags_cmd`):
   - `.fsckme.flg`, a regular file holding rc.sysinit's bytes exactly
     (`DEV,ext4,`, DEV of `[A-Za-z0-9_-]`): removed. One holding `REQUEST`
     (the shutdown menu's "reboot with a file system check", which
     rc.shutdown keeps too) is kept; one holding anything else is left,
     and said. rc.shutdown's other keep, the kernel's fsck warnings of
     that boot, can't be known and is moot on a new ext4. judge.py states
     the same rule, DEV being the working partition's name.
   - `.XLOADED`, a regular file of exactly `true`, written `false` in place
     (`printf %s false >`), as xwin does: the same inode, mode, owner and
     xattrs. "As a clean shutdown leaves it" is really "as X's clean exit
     leaves it": HoltTest1's guest, shut down from the console, keeps
     `true` through a clean shutdown.
   - Times: `.XLOADED`'s atime and mtime and the working directory's (the
     removal would change its mtime) are put back with `touch -r` (ns)
     from copies taken first; their ctimes change (unavoidable). Nothing
     in EasyOS reads either flag's times (xwin `cat`s `.XLOADED`, the
     initrd tests `.fsckme.flg` with `-s`), so keeping them makes the bytes
     the only change and the restore reproducible (a clean exit would have
     given the exit's time, which isn't known). Everything else stays as
     the backup has it. Before each change the step also writes the
     original times into load.log (`stat`: "easyos: running flags: before
     the reset, PATH had atime ..., mtime ..."): the saved copies are in
     `RUN_DIR`, a tmpfs, so a reboot of the rescue in the middle of the
     step loses them, and the times then stay the change's; the log says
     what they were.
   - The working directory is the dump's `wkg_dir` resolved (`cd -P`) and
     must stay under the working partition's mount point, resolved: a
     restored link on the way that leads out of it (`a -> /abs` with a
     `wkg_dir` of `a/easyos`), or a working directory that is itself a
     link, stops the step with a message and nothing done.
   - Anything else (a link, other bytes, no flag) is left. A flag the step
     can't read fails it (exit 1). An offline dump (the source shut down
     or crashed) restores both as they are: an offline `.fsckme.flg` is an
     unclean shutdown's, and EasyOS should check its file system then.
   - `boot.easyos.live` describes the dump, not the snapshot: in
     production the layout is taken with the snapshot of the running
     system; HoltTest1 pairs a live dump with a snapshot of the disk after
     the guest shut down (no `.fsckme.flg`, `.XLOADED` `true`), so there
     only `.XLOADED` changes.
   - Resume: the times are saved in `RUN_DIR` (`easyos-wkgdir-times`;
     `.XLOADED`'s first as `easyos-xloaded-times.new`, promoted to
     `easyos-xloaded-times` only once its bytes were read as `true`)
     before each change and removed after the times are back. A boot stage
     run again finds the flags already reset (nothing done, nothing said),
     puts back times a stop in between left, writes `false` only over
     `true`, `false` or nothing (a stop between the truncation and the
     write), and otherwise leaves `.XLOADED` with its own times and drops
     the save. The format and restore stages remove the saves
     (`easyos_flags_clear`; the restore's after the archiver, before the
     atimes are listed), and so does the boot stage of another restore, so
     no save of another load in the same rescue boot, nor of an earlier
     restore, is used.
   - Said: a plan note and the step's comment in `--plan-only` ("EasyOS:
     dumped running, so the restored working directory's running flags are
     reset as a clean shutdown leaves them: ..."); the step prints
     `easyos: running flag easyos/.fsckme.flg removed, ...` and `easyos:
     running flag easyos/.XLOADED true written false, ...` into load.log
     (BackShot1's bs1-restore and bs1-verify read those lines in the
     restored `/mnt/NAME/bko-holt/load.log`). That copy holds this rescue
     boot's log only: a load resumed after a reboot of the rescue, whose
     reset ran before the reboot, has no such line there, and bs1 then
     counts the two flags (and takes e2fsck's lost+found) as for an older
     bko-holt: a harness-only false FAIL, never a wrong PASS.
   - Checks: HoltTest1's `judge.py fs --easyos-dump` (ht1.sh passes the
     source's dump) expects exactly those two changes for a live dump and
     requires them (`easyos_flags`: `.fsckme.flg` of `DEV,ext4,` missing,
     `.XLOADED` `true` now `false`, its times kept; the working
     directory's mtime held to the source's). HoltTest1 eo4 (bko-holt
     453fef8af7c1) PASSed with it: fsmeta 0 differences, 9 boot-stage
     items with `.XLOADED`; dumps 0 differences.
   - Review (2026-12-12, after eo4): the `.new` save, the restore stage's
     clear, the resolved working directory, the times in load.log, the
     step after the boot areas, rc.sysinit's bytes only, and a read error
     failing the step.

Still open for the gate: adversarial review of the holt/src changes; an
offline test cell from a QEMU install (easyos-bootstrap-qemu.sh) for
HoltTest; the fsmeta/judge comparison of restore output (the user's
approval); the BackShot1 scripts' QEMU rehearsals (item 10, below); the
A100 run.

## BackShot1 scripts as built (os/easyos, 2026-12-12)

**A100 run (PASS 2026-12-12, from Bigfoot, os/easyos):** bootstrap from the
rescue stick ended BKO-EASYOS-INSTALL-OK (internal disk S7XMNF0Y787118);
the firmware's BootOrder reaches the stick before the disk, so a one-time
BootNext entry "EasyOS (BKO bootstrap)" (HD(1,MBR,...)\EFI\BOOT\BOOTX64.EFI,
not in BootOrder) booted it; EasyOS answered SSH at 192.168.68.53 (the same
lease as the rescue) about 80 s later with nothing asked. Conf
`~/backotter-work/easyos-a100/thinkpad-easyos.conf` (STICK_SERIAL
FC27186B4E209: the drive also holds a BACKOTTER partition). adopt,
preflight, phase1 (1.1G) PASS; `cycle RUN 1 --erase-serial S7XMNF0Y787118`:
to-stick, plan, phase2, reboot, wait-host PASS; verify then re-verify, PASS
with 0 unexpected (missing 1, added 21, changed 1021, xattrs 1). The real
run found: BusyBox mounting the hybrid-ISO drive's XFS partition as iso9660
(f514209e), no USB serials from lsblk on EasyOS (ab6f2d4d), the
per-hardware copies (2117013e) and what the desktop's start writes
(628f920f). Logs: Bigfoot `~/backotter-work/easyos-a100/`. The A100 is
left running the restored EasyOS.

**A100 cycle with the running-flag reset (PASS 2026-12-12, 21:31):** bko-holt
from 6af7035e (`holt-bin-flags2`, sha256 6085d491…; HoltTest1 eo5 PASS, 0
differences), the same backup `easyos-7.5.3-20261212-192338`: plan, phase2,
reboot, verify PASS; load's log says the snapshot's `.fsckme.flg` was removed
and `.XLOADED` written false, the restored first boot ran no e2fsck, and the
working partition's root has no lost+found, as the source's; compare 0
unexpected (missing 1, added 20, changed 1019). Log: Bigfoot
`~/backotter-work/easyos-a100/cycle3.log`.

**bs1-qemu PASS (2026-12-12, czerny, os/easyos 1c195290, port 3170,
`--reserve 8 6`):** run `easyos-7.5.3-20261212-135211`, repo 1.1G, one
restore, PASS; compare: missing 0, added 3, changed 773, none unexpected.
Earlier runs stopped on the avahi check (no avahi in EasyOS, fixed in
99267a9f) and on bs1-verify (e2fsck's lost+found at the restored first boot
and seven per-boot rewrites plus xwin.log, accepted in 1c195290). Logs:
czerny:/bkoscratch/easyos-wt/bs1qemu-{1,2,3-pass}/.
On Puppy's framework (`is_puppy`'s branches: the layout's tree, the
private-tmpfs scratch, the overlay root), modelled on its commits 7e80f3c7,
58296547, 8b5881c5, 1d273590, 4a05ec96.

- bs1-common: `is_easyos` as bko-holt's live check, by DISTRO_SPECS's
  `DISTRO_NAME_NORMAL='EasyOS'`; `is_puppy` is false on EasyOS (easy.sfs
  carries PUPSTATE). `easyos_wkg_at`: `/mnt/<kernel name>` of the
  partition `wkg_uuid=` names (blkid, a full probe), else PUPSTATE's
  WKG_DEV; never assumed (deviation 8). `root_mount` is it.
  `easyos_session_check`: dump's live rule (`.zramtl.flg` 0,
  EOS_TOP_LEVEL_ZRAM 0, EOSMODE bit 1 clear, `/`'s overlay upper the
  working directory's `.session/session1`), in dump's words.
  `easyos_layout`: boot.easyos's `wkg_at`, `wkg_dir`, `root_lost_found`.
  The tree is the layout's (the ext4 at `/mnt/NAME`, the FAT at
  `/run/easyos/esp` by its mount hint), TREE and RO_MOUNTS on
  `puppy_scratch`'s private tmpfs (EasyOS's /run is in the session);
  `make_tree` checks the layout's working partition is in it.
  `system_settled` waits for rc.sysinit and rc.services (the
  rc.services_ipc helpers never end and don't count); no failed units;
  packages: dpkg's and `/root/.packages`' woof, devx and user lists;
  distro name `easyos-7.5.3`.
- bs1-backup: refuses zram mode at once (`easyos_session_check`); the
  overlay root is not checked for coverage; phase 1 mounts the FAT
  read-only on the private tmpfs, then `check_coverage`; `--preflight`
  says the tree and checks coverage with the dump's hints.
- bs1-adopt: an EasyOS branch before Puppy's, installing nothing.
  `init_system` says `rc.services` (never sysv); `start_service` under it
  sets the init script's mode bits and restarts it. `easyos_adopt` puts
  back only what isn't so (the drive's keys in root's authorized_keys,
  the fixed host key, `sshd-backshot1`'s mode bits; sshd restarted only
  then); `easyos_check` checks easyos-bootstrap.sh's setup and names what
  isn't so (session on disk, wkg mounted, host name, keys, sshd -t/-T,
  hosts.allow, the start script on and the image's `/etc/init.d/sshd`
  off, sshd running, the tools, the drive's bko-holt). No mDNS, no
  firewall, no LUKS step.
- bs1-manifest: the session's upper (`mnt/NAME/easyos/.session/session1`,
  with `run/easyos/esp` in the baseline) is matched as /, through Puppy's
  mapping. The boot's churn, traced in 7.5.3's initrd and rc scripts (no
  real run yet; the first will add what these missed, as Puppy's did): in
  the upper, PUPSTATE, the `files` link, rc.sysinit's links and copies
  (etc/mtab, var/service, mnt/wkg, var/lib/flatpak, var/cache,
  usr/sbin/init, usr/bin/login, usr/sbin/getty, usr/bin/df,
  NetworkManager.conf, PuppyPin, modprobe.d/blacklist.conf, udev's
  hwdb.bin, etc/pam.d, etc/pam.conf), rc.country's keymap, codepage and
  clock, the machine-ids, .Xauthority, tmp, all of run/; in the working
  directory `.fsckme.flg`, `.easyos-bootcnt`, `sfs/settings/initrd/*`
  (CONFIG, dmesg.early, keymap.*), rc.sysinit's `.syslogd.log*` and
  timeout logs, `.session/tempwork/*`, `.tempwork/*`. Added or changed
  only: `mnt/NAME/bko-holt`, `root/.gnupg`, `releases/`.
- From the second bs1-qemu run (czerny, 2026-12-12; adopt, backup,
  restore and the restored boot passed, bs1-verify failed two checks):
  - lost+found at the restored working partition's root, after its first
    boot. Cause, from the initrd: a live snapshot always holds
    `easyos/.fsckme.flg` (rc.sysinit writes it at each boot, rc.shutdown
    removes it), load restores it, and init (line 318) then takes the
    restored first boot for one after an improper shutdown:
    `/sbin/fscheck` runs `e2fsck -p -f`, whose pass 3 makes the missing
    lost+found ("/lost+found not found.  CREATED.", shown with a local
    ext4: 0700, root's, one block, where mke2fs's has 16 KiB). HoltTest1
    compared the disk before booting it, so it never saw this. The source
    gets one too after any unclean shutdown. bs1-verify now takes a
    lost+found only when the layout says the snapshot had the flag
    (`fsckme_flg`) and it is e2fsck's (empty, 0700, 0:0, one block),
    and says the file system's last check and mount count; bs1-manifest
    allows the directory alone, added, only when the baseline has the
    flag. Not changed then (restore output, the user's call): load could
    leave the running flag out, so that the restored first boot runs no
    fsck and the partition stays without lost+found, as the source's.
    The user decided so on 2026-12-12 (deviation 11): bs1-verify now
    expects no lost+found where load's log says it removed the flag
    (`easyos_flag_reset`), and takes e2fsck's only for a restore whose log
    doesn't (an older bko-holt, or a kept REQUEST flag). bs1-manifest,
    which sees only the two manifests, still allows the directory.
  - Written again at each boot with the same bytes and new times, in the
    upper (bs1-manifest's EASYOS_REMADE): the initrd's 15prepare-switch
    copies hwclock, dialog, sg_vpd and capsh from the initrd (`cp -a
    --remove-destination`); rc.sysinit writes etc/issue and
    usr/local/bin/defaultconnect; 11hardware-profiling writes
    etc/modprobe.d/ModprobeHardwareProfile (the PCI ids of the video and
    audio devices). X's start rewrites `sfs/settings/xwin.log`
    (EASYOS_IN_WD).
  - The per-hardware copies (the first A100 cycle, 2026-12-12, verify
    with ab6f2d4d: 4 added and 2 changed outside the lists). The source
    was booted once on the A100 and backed up; the restored system's boot
    was its second on that hardware.
    - 11hardware-profiling (initrd) writes ModprobeHardwareProfile, then at
      each boot rm -rf's `etc/modprobe.d.<video+audio ids>` (here
      `8086:54c8+8086:46d1+`) and copies `etc/modprobe.d` to it (BusyBox
      `cp -a`: mtimes to the second). That copy is made before rc.sysinit
      writes blacklist.conf (from MODULESCONFIG's SKIPLIST), so the first
      boot's copy lacked it and the restored boot's has the restored one.
    - init.d/10alsa (rc.services) writes `etc/asound.profile`
      (`SND_HW_PROFILE='0+pci+8086:54c8'`) at each boot. On the same
      hardware as the last boot it copies `etc/asound.state`,
      `etc/asound.conf`, `etc/pulse/default.pa` to `NAME.<SND profile>`
      and `root/.config/pulse` to `pulse.<SND profile>`. On a first boot or
      other hardware it takes its "hardware changed" branch instead: no
      copies, and the live files reset or restored from that profile's
      copies. mscw (the sound card wizard) also writes them when the user
      runs it.
    - So these copies are derived: each holds the bytes of a live file
      that is itself compared, and a restore to the same machine loses
      nothing through them. bs1-manifest now takes `etc/asound.profile` as
      REMADE (the same bytes on the same machine), and a copy
      (`etc/{asound.conf,asound.state,pulse/default.pa}.N+pci|usb+VVVV:DDDD`,
      `etc/modprobe.d.(VVVV:DDDD+)+/NAME`) as added or changed only when it
      has its source's bytes, mode and owner in the baseline or the
      restored tree (`easyos_copy_ok`). A copy with other bytes, an extra
      file in the profile directory, or a copy gone is still counted.
      `root/.config/pulse.*` was already covered by `root/.config/*`.
    - The A100's manifests (RUN easyos-7.5.3-20261212-192338) compare
      clean with this (0 unexpected).
  - What X's start writes (the A100's second verify with 2117013e, ~9 min
    after the restored boot, X up since the first: 13 changed outside the
    lists). 11 of the 13 had the same bytes (from the two manifests):
    - The same bytes, new times (EASYOS_REMADE):
      - `/root/Startup/osmo_tray` runs `sed -i` on `root/.osmo/config.xml`
        (enable_systray) at each desktop start, and osmo makes an empty
        `root/.osmo/lock`. config.xml holds the organizer's preferences, so
        other bytes are counted.
      - quicksetup rewrites its lists: `usr/share/i18n/dialog_table_x`, and
        `quickset-keyboard-list`, `quickset-xrandr-list` and
        `quicksetup-timezone-table-x` in `var/local`. Each is written,
        then `sed -i`'d to the current choice. delayedrun runs quicksetup
        (the first-run wizard) at each X start until
        `var/local/delayedrun_firstboot_flag` exists. The source never
        finished it, so it is open again on the restored desktop. Other
        choices would be other bytes, and those are counted.
    - Per start, allowed changed (EASYOS_ADDED; still a loss if gone):
      - `root/.dbus/session-bus/*`: the session bus's address, new at each
        start (here 463 to 462 bytes).
      - `root/.usb-drive-log-probedisk` and `-probepart`: the USB drives
        that probedisk and probepart saw.
      - `var/local/pup_event_frontend_scrn_x` and `_y`: .xinitrc's screen
        size, which follows the display.
    - The working directory's `.XLOADED` (EASYOS_IN_WD) is xwin's running
      flag:
      - xwin writes `true` when X starts, and `false` when X exits cleanly.
      - A start that finds `true` shows a 30-second "X seems to have exited
        uncleanly" dialog. The flag is removed when the dialog ends and
        written again.
      - A live snapshot always holds `true`, so the restored first X start
        waits on that dialog (the first verify, ~1 min after the boot,
        came before X).
      - As with `.fsckme.flg`, bko-holt load could reset it; that is a
        change to restore output, so it needs the user's approval. Done
        after the user's decision of 2026-12-12 (deviation 11: `true`
        written `false` for a dump of a running EasyOS). It stays in
        EASYOS_IN_WD: X's start writes `true` again.
    - `root/Choices/ROX-Filer/PuppyPinBACKUP`: `.xinitrc` copies PuppyPin
      to it at each X start (`cp -a -f`). Here it changed from the
      source's older copy (0644, 1492 bytes) to the baseline's PuppyPin
      (0664, 2337 bytes). It is taken only as a copy (`EASYOS_COPY`): with
      PuppyPin's bytes, mode and owner, in the baseline or the restored
      tree. Otherwise it is counted.
    - Both A100 compares (the first and second verify's manifests) are 0
      unexpected with this.
- bs1-restore: the diff's removals under the layout's
  `<wkg_at>/<wkg_dir>/.session/tempwork/` aren't differences; a
  `lost+found` at the restored working partition's root where
  `root_lost_found` is false stops it (load's mount stage should have
  removed it, 9a). The running flags' reset (deviation 11): the diff's
  `- <wd>/.fsckme.flg` and `M <wd>/.XLOADED` aren't differences, each only
  where the restored load.log says load did it (`easyos_flag_said`).
- bs1-verify: load's log at `/mnt/NAME/bko-holt`; no `lost+found` there
  when the source had none (with the flag reset, as load's log says, none
  even after the first boot; e2fsck's only for a restore whose log
  doesn't say so); the tree from the restored system's own dump.
- bs1-qemu.py: the access-time probe on an overlay is also looked for
  under its upper (EasyOS's `/var/tmp` is in the session). On EasyOS
  (`EASYOS_PROBE`) it checks no avahi-daemon, at the source or the
  restored boot, and says the system is reached by its address; the
  restored boot's disk is found through the working partition
  (`EASYOS_ROOT`), / being an overlay. Its first run on czerny
  (2026-12-12) passed bs1-adopt and stopped at "avahi-daemon is running".
- easyos-bootstrap-qemu.sh: its drive stage also mounts the drive with the
  backshot1 driver's own DRIVE line (`modprobe -q xfs`, BusyBox's
  `mount LABEL=`).
- Tests: testvm/test2/tests/test_bs1_easyos.py and test_bs1_manifest.py's
  EasyosChurn.

Rehearsals to run before the A100 (1 PASSed on czerny 2026-12-12 with
8de3201d, the DRIVE line included; 2 stopped at the avahi check, fixed
since), each from an rsync of
this branch to `~/backotter-work/easyos-wt` on czerny (the guest and the
EasyOS bko-holt are there only):

1. The bootstrap rehearsal again (the staged scripts parse; the DRIVE
   line), about 10-15 min, as "QEMU rehearsal" above:
   `cmp-run.sh --reserve 5 10`, `WEAR_TAG=easyos:rehearse`,
   `DISK_DIR=/bkoscratch/easyos-wt`.
2. The full BackShot1 cycle on the `easyos` guest (backup, rescue
   restore, verify; adopt first), about 20-30 min, as the README's
   bs1-qemu.py runs: TOOLS_DIR with the EasyOS bko-holt
   (`/bkoscratch/easyos-wt/holt-bin/bko-holt`, bba54f10d687) and the
   host's `bko-bin/linux/rustic-bko`; the guest's 32 GiB disk holds about
   3 GiB (HoltTest1 ran in `--reserve 6 6`), so `cmp-run.sh --reserve 8 6`,
   `WEAR_TAG=bs1:easyos`, a port of its own (czerny's range 3100-3199).

Open for the A100 run: the keyboard profile (a USB keyboard present only
for the rescue costs one 300 s wait at the first boot); the address
(no mDNS: `BS1_HOST=<IP>`; the rescue's DHCP lease and EasyOS's may
differ, so a reservation for the A100's MAC helps); the DRIVE line until
rehearsal 1 passes; the churn list until a real run; nothing holds sleep
(no logind; a desktop power manager could suspend).

## QEMU rehearsal (PASS 2026-12-12)
On czerny (pick-host), under `cmp-run.sh --reserve 5 10` in /mnt/bko-ram,
from `~/backotter-work/easyos-wt` (os/easyos at 5c90a0f5), with the rescue
test image `backotter-live-linux-dev.20261212.cf9c247-amd64.img`:

```
cd /mnt/bko-ram && WEAR_TAG=easyos:rehearse DISK_DIR=/bkoscratch/easyos-wt \
  ~/backotter-work/cmp-run.sh --reserve 5 10 ~/backotter-work/easyos-wt/testvm/realworld/easyos-bootstrap-qemu.sh \
  ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261212.cf9c247-amd64.img \
  ~/backotter-work/easyos-dl/easy-7.5.3-amd64.img /mnt/bko-ram/easyos-wt
```

PASS, 45 checks over four boots. Bootstrap 7 s. First boot, nothing typed:
SSH with the fixed host key 56 s after power-on (each prompt of the initrd
waits at least 240 s, so none waited; screenshots show only the 15 s menu);
the removable path booted; p2 grown to the disk's end; upper on disk, no
zram; NetworkManager's DHCP with no GUI; no firewall; X running; EasyOS's
own poweroff asked nothing. Second boot with the drive: the marker kept, the
XFS drive mounts (`modprobe xfs` first: "Mounting a drive"), python3 runs,
BackShot1's scripts parse. Fallback boot from a fresh variable store: SSH in
50 s, the marker kept.

Earlier runs, logs in czerny:/bkoscratch/easyos-wt/: fail1-nocpio (the
rescue has no cpio: the initrd is now read by a python3 newc reader),
fail2-checks and fail3-xfs (two wrong checks, then the mount). pass4 has
this run's logs; `internal.qcow2` there is the installed disk, kept for the
offline HoltTest cell.

Not proven here: the keyboard profile on the A100 (a USB keyboard present
only for the rescue costs one 300 s wait at the first boot); mDNS (no avahi
in the image: BackShot1 reaches EasyOS by IP).

## HoltTest1 (PASS 2026-12-12; judge result approved by the user)
Guest `easyos` in czerny's cache only (`~/backotter-work/vms/easyos/`, made
by `testvm/make-easyos.sh` from the rehearsal's installed disk, re-keyed
offline; never in the vm-store), NVMe, UEFI, 4 GiB.

```
cd ~/backotter-work && WEAR_TAG=easyos:ht1 HT_PORT=2693 HT_HOLT_BIN=/bkoscratch/easyos-wt/holt-bin \
  ./cmp-run.sh --reserve 6 6 sudo -E ~/backotter-work/easyos-wt/testvm/holttest1d/ht1.sh easyos eoN
```

- eo1 (bko-holt 099b1e379969): FAIL, one fsmeta DIFF, an extra
  `lost+found` at the working ext4's root (the vendor's ext4 has none,
  mke2fs makes one). Fixed in 1869383e (deviation 9a), guarded against a
  resumed load in 7ef1b103 after review.
- eo2 (1ceedafbfdc7): PASS. eo3 (bba54f10d687, the final binary): PASS,
  the same result: the restored disk boots by itself, SSH 46 s after
  power-on, nothing asked, as the source on every EasyOS key (whiteout and
  opaque dir included); MBR code and sectors 1-2047, kernel, initrd, sfs,
  limine.conf, BOOTX64.EFI, both file systems' ids, labels and features
  (`encrypt`) the source's; fsmeta 0 differences over 1261 held paths, 8
  boot-stage items excused (two sockets; `.session/tempwork` emptied; load's
  log in `/mnt/<dev>/bko-holt` and the root's entry for it; one hard-linked
  whiteout, `session1/usr/share/doc/HOWTO-bash-parameter-expansion.htm`,
  restored as its own inode: the archivers relink regular files only, a
  limit shared by every OS); dumps 0 differences, 7 ignored of 564.
  The user approved this result on 2026-12-12.

Run dirs: czerny:/bkoscratch/holttest1d/eo{1,2,3}/easyos.
