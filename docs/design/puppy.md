# Puppy Linux TrixiePup64 Wayland 2606 (BackShot1)

2026-12-11. `testvm/realworld/puppy-bootstrap.sh` installs Puppy Linux
TrixiePup64 Wayland 2606 (build 261203, woof-CE recipe
`woof-distro/x86_64/debian/dpupt64wayland`) on a UEFI laptop (Intel N100,
internal NVMe, Secure Boot off) from the rescue stick. It leaves the frugal
install that Puppy's own FrugalPup makes with its defaults, plus a save
folder made ahead so the first boot is PUPMODE 12 with nothing asked.
`puppy-bootstrap-qemu.sh` rehearses it in QEMU. Unit tests are in
`testvm/test2/tests/test_puppy_bootstrap.py`. The rehearsal passed on
Chopin on 2026-12-11 (third run, all four boots, 38 checks; logs in Chopin's
`~/backotter-work/puppy-wt/rehearse3`). The first run found that Puppy's TCP
wrappers refused sshd (9d95947a); the second, that the rehearsal parsed
BackShot1's Python scripts with bash (58e39698). On the A100 (2026-12-12,
driven from Bigfoot) the bootstrap ended BKO-PUPPY-INSTALL-OK and BackShot1
passed: run puppy-2606-20261212-132806, a hands-free cycle, 0 unexpected
differences on re-verify after 1d273590 (bs1-all.md row 41). The real run
found the churn rules (58296547, 1d273590), Linux-controller gaps in
find-rescue (4a05ec96) and Python bytecode written on the target (8b5881c5).

The overlay metadata (item 3 below) was then tested on the A100 (2026-12-12,
run puppy-2606-20261212-185410, PASS, 0 unexpected): on a fresh bootstrap the
live system got 6 whiteouts, an opaque directory, a copy-up with a changed
owner, setuid/setgid/sticky modes, odd owners, a hard link, a FIFO and a
`user.*` xattr, all through the merged `/`. A listing of the save folder's
upper before the backup and after the restore matched entry for entry (type,
mode, owner, rdev, link target, every xattr) outside a boot's own churn. Note:
even an untouched save layer carries many `trusted.overlay.*` xattrs (`origin`,
`impure`, `opaque`, `uuid`, `protattr`), so row 41's first run kept those too;
it had no whiteouts.

## Release and verification

- `TrixiePup64-Wayland-2606-261203.iso`, 1,077,936,128 bytes, from
  SourceForge `pb-gh-releases/files/TrixiePup64Wayland_release/`.
- SHA512 `491a4bc9…bf9ca7`, as published in `SHA512checksums.txt` in the
  same folder. The script checks it. Puppy publishes no signature, so the
  checksum file's own host is the only anchor.
- The script also checks the ISO's `DISTRO_SPECS` (`dpupt64w`, `2606`), that
  the ISO's root holds exactly the six sfs files it knows, and the SHA256s of
  FrugalPup's shim and GRUB before it writes them to the ESP.

## Layout

FrugalPup partitions nothing, so the table is ours, in the shape its docs
ask for (a FAT32 boot partition first):

| Partition | Start | Size | Format | Holds |
|---|---|---|---|---|
| p1 | 1 MiB | 512 MiB | FAT32 (`mkfs.fat -F32`), no label | the ESP |
| p2 | after p1 | the rest | ext4, no label, `-O ^orphan_file` | `/trixiepup64w` |

- **No orphan_file.** The initrd's e2fsck is 1.46.2. It refuses a file
  system with orphan_file (the rescue's mke2fs 1.47 makes one by default),
  and `pfix=fsckp` runs it on every boot.
- **No labels.** FrugalPup then names p2 by its UUID, in both `pdrv=` and
  SAVESPEC.
- **`/trixiepup64w`** holds what dopupdir copies (`vmlinuz`, `initrd.gz`,
  `ucode.cpio` and every `*.sfs` at the ISO's root, compared byte for byte),
  then FrugalPup's doAUTO files: `AUTOSAVE` and `SAVESPEC` (`SS_ID` the
  UUID, `SS_DIR` the directory).
- **The save folder** is `dpupt64wsave/{upper,work}`. The initrd's
  `find_save_file` takes a folder with that name. `pmedia=atahd` on a
  non-removable disk gives PUPMODE 12: the upper layer is written live, and
  nothing is asked at boot or shutdown. The script refuses a removable disk,
  which would give PUPMODE 13.
- **The ESP** is dobootpart's layout for a fixed disk with efibootmgr:
  - `grub2-efi-font.tar.xz` at the root: `boot/grub/grub.cfg`
    (`source /grub.cfg`), the font, grubenv.
  - `grub2-efi-bin.tar.xz` in `EFI/Puppy`: shim `bootx64.efi`, GRUB
    `grubx64.efi`, MokManager.
  - `/grub.cfg`: `cfg-top-uefi.txt`, bootentry's "fs" entry, `cfg-bios.txt`,
    `cfg-bot.txt`. The entry is
    `linux /trixiepup64w/vmlinuz pmedia=atahd pdrv=<UUID> psubdir=/trixiepup64w pfix=fsck,fsckp,trim TZ=GMT0`
    and `initrd ${ucode_rd} /trixiepup64w/initrd.gz ${local_rd}`.
  - The NVRAM entry "Puppy Linux - Grub2" for `\EFI\Puppy\bootx64.efi`. Old
    "Puppy Linux" entries are removed first, as dobootpart does.
- **The GRUB config path, checked.** The tarball's GRUB has the embedded
  config `normal (memdisk)/grub.cfg`. That memdisk config sources
  `$prefix/grub.cfg` (prefix `/boot/grub` on the ESP), else
  `$cmdpath/grub.cfg` (`EFI/Puppy/grub.cfg`, also `source /grub.cfg`). The
  script greps the binary for these strings. The ISO's own `grubx64.efi` has
  a different memdisk and is not used.

Where this is not FrugalPup:

- `EFI/boot/` also gets shim, GRUB and MokManager. FrugalPup writes the
  removable path only on removable disks. With it, the laptop boots even if
  the firmware drops the NVRAM entry.
- `TZ=GMT0` is what FrugalPup writes from a fresh live session (Etc/GMT-0),
  not the rescue's zone.
- The install directory name, `/trixiepup64w`, is ours (FrugalPup asks).

## SSH for BackShot1

The script assembles Puppy's root on the rescue the way the initrd stacks it:

- The lower layers are the target's own sfs copies, top down: adrv, bdrv,
  puppy, kbuild, fdrv, zdrv.
- The upper layer is the save folder's `upper`, mounted with `redirect_dir`,
  `index` and `metacopy` off.
- It is chrooted into with its own tmpfs `/dev` (null, zero, full, random,
  urandom, tty), never the host's. `/run`, `/tmp`, apt's lists and cache
  and man-db's index are tmpfs, so they never reach the save layer.
  `/etc/resolv.conf` is a read-only bind of a copy of the rescue's.

Into it:

1. **Packages.** Puppy's apt (Debian trixie, every package held) installs
   `openssh-server`, `avahi-daemon` and `fdisk` (for `sfdisk`), without
   recommends. They are pinned to the image's `openssh-client`,
   `libavahi-common3` and `util-linux` versions (today 1:10.0p1-7+deb13u4,
   0.8-16 and 2.41.5-0+deb13u1, all current in the archive).
   - If the archive has moved on, the script installs the archive's versions
     with `--allow-change-held-packages`, after a simulation that removes
     nothing.
   - The new packages are then held, as Puppy holds all of its packages.
   - apt runs with a `-c` config that clears 00puppy's and
     command-not-found's Post-Invoke hooks and apt-file's Contents indexes.
     `policy-rc.d` stops the postinsts from starting anything.
2. **sshd.** Root logs in by key only, with no passwords
   (`sshd_config.d/10-backshot1.conf`; root's stock password is public).
   It uses the fixed host key, plus `ssh-keygen -A`. `sshd -t` and
   `sshd -T` are checked in the chroot.
   - `sshd: ALL` is added to `/etc/hosts.allow`. Debian's sshd checks TCP
     wrappers, and Puppy's `hosts.deny` (`ALL: ALL`) with `hosts.allow`
     (`ALL: LOCAL`) refused every network client (the first rehearsal).
     Puppy's lines and `hosts.deny` are kept.
3. **The start script.** Puppy runs busybox init: `rc.services` starts every
   executable `/etc/init.d/*` in glob order, one at a time, skipping any
   script that names `dbus-daemon`. The script writes
   `/etc/init.d/rc.firewall-backshot1`, which sorts right after
   `rc.firewall` (whose INPUT policy is DROP). It:
   - inserts ACCEPT rules for tcp 22 and udp 5353 (iptables and ip6tables,
     the same legacy binaries `rc.firewall` uses), and re-adds them every
     30 s;
   - starts sshd (`/run/sshd` made) and `avahi-daemon -D`;
   - first drops its watcher's and avahi's pid files once per boot (keyed by
     the kernel's `boot_id`, kept in `/run/backshot1.boot`): Puppy's `/run`
     and `/var/run` are plain directories in the save layer, not a tmpfs,
     and rc.sysinit removes only `/var/run/*.pid`, so after a power cut, a
     forced off or a restored live backup a stale pid could name another
     live process, and `kill -0` (and `avahi-daemon --check`) would skip
     the watcher or avahi. sshd's pid file needs nothing:
     `start-stop-daemon --exec` checks the binary.

   Debian's own `/etc/init.d/ssh` and `avahi-daemon` are made
   non-executable.
4. **Host name.** `/etc/hostname` HOSTNAME (rc.sysinit randomises only
   `puppypc`, so that name is refused), and `/etc/hosts` as the image's with
   HOSTNAME in place of puppypc. avahi publishes `HOSTNAME.local`.
5. **No first-boot wizards.** `/var/local/delayedrun_firstboot_flag` skips
   quicksetup and welcome1stboot.

Afterwards, `work/` is left empty. The upper layer's device nodes are
checked to be 0:0 whiteouts only, and it must have nothing in `/dev`,
`/proc`, `/run`, `/tmp` or apt's lists.

## Rehearsal (QEMU, on a KVM host)

`puppy-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]` (port 2998) uses the
NVMe serial BKOPUPTEST, the host name puptest, a fake mybig512, and OVMF's
Secure Boot build with an empty store. It boots four times:

1. **rescue:** runs the bootstrap, then checks the teardown and the NVRAM
   entry.
2. **puppy:** from NVRAM, nothing typed. Checks:
   - SSH answers with the fixed host key;
   - BootCurrent is `\EFI\Puppy\bootx64.efi`;
   - PUPMODE 12 and the save folder, `/` on the overlay;
   - the host name;
   - sshd and avahi are running, the two rules are open, and the policy is
     still DROP;
   - `sshd -T`;
   - `hosts.allow` has `sshd: ALL`, and `hosts.deny` is still `ALL: ALL`;
   - the util-linux tools;
   - the packages are held;
   - a marker is written, then the guest powers off with Puppy's own
     `poweroff`.
3. **puppy-drive:** with the drive attached. Checks that the marker
   survived, that Puppy mounts mybig512's XFS, that BackShot1's scripts
   stage on it, that Puppy's python3 runs (bs1-manifest needs it), and that
   each staged script parses in what its first line names: python3
   (`ast.parse`, no `.pyc` written) for the python3 scripts and
   `ostree_paths.py`, `sh -n` for `#!/bin/sh` (`bash -n` for bs1-adopt,
   which re-execs itself in bash), `bash -n` for `#!/bin/bash` and the
   sourced bs1-common and bs1-luks; any other `#!` fails.
4. **puppy-fallback:** with a fresh variable store. Checks that the
   removable path boots it.

## Real run (the laptop)

Put `puppy-bootstrap.sh` and the ISO in `backshot1/puppy/` on mybig512, next
to `backshot1/keys/`. Boot the laptop from the rescue stick, with the wired
network up, then run as root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/puppy/puppy-bootstrap.sh <NVMe serial> \
    /mnt/bs1-backup/backshot1/puppy/TrixiePup64-Wayland-2606-261203.iso \
    /mnt/bs1-backup/backshot1/keys <host>
```

It ends with `BKO-PUPPY-INSTALL-OK`. BackShot1 reaches the machine as
`BS1_HOST` (default `a100.local`, the testbed's name), so pass the matching host name.

## What bko-holt and BackShot1 needed (built, not yet run on a real Puppy)

Items 1 to 6 are built in bko-holt (2026-12-11, unit and scenario tests
only; nothing has run on a Puppy disk yet): `holt/src/puppy.rs` (dump:
PUPSTATE live, the frugal directory offline, boot.puppy, the two roots as
backup sources) and `holt/src/load/puppy.rs` (the mounts, `--new-uuids`
refused, `work/` restored empty, the boot stage's check and NVRAM entry,
whose old "Puppy Linux" entries `efi-dedupe --label` deletes). PUPMODE 13
is refused live: nothing on disk says when Puppy last saved. The stick's
`source open` refuses a frugal install (`puppy_frugal`) and points at
`dump --disk`: there is no root to chroot the dump into. Items 7 and 8
are built in BackShot1 (2026-12-12, unit tests only,
`testvm/test2/tests/test_bs1_puppy.py` and `test_bs1_manifest.py`'s
`PuppyChurn`); see the status under each.

Review fixes (2026-12-11):

- A live dump makes no directory and no mount. Puppy's `/run`, so
  `/run/bko-holt`, is a directory of the save layer, not a tmpfs. The dump
  reads the ESP with its own FAT reader and the ext4 where Puppy has it. If
  the ext4 isn't at `/initrd/mnt/dev_save`, it refuses rather than mount it.
  `--keep-luks-header` needs `--luks-header-dir` there.
- An ext4 that is another system's installed root (`/etc/fstab` and an
  os-release, as `source open` tells a root) is refused even if it holds a
  frugal directory, live and offline (`installed_root`).
- `dump --disk` keeps every ESP's `esp_image`. Only the ESP of the disk
  `puppy::offline` identifies as Puppy loses it, since that ESP is in the
  tree as files.

User decisions (2026-12-12):

- No `EFI/Puppy/bootx64.efi` (FrugalPup's shim) on the ESP is refused at
  dump, live and `dump --disk` (`no_shim`; it was a warning), and load
  refuses a dump whose `esp.shim` isn't true.
- Restore keeps removing every other "Puppy Linux" NVRAM entry, as
  FrugalPup's dobootpart does (`efi-dedupe --label`; no code change).

1. **Detection and support.** bko-holt refuses Puppy today:
   - it has no SUPPORTED row (`osrel.rs`);
   - os-release says `ID=debian` from bdrv (only the puppy sfs says
     `ID=puppy_dpupt64w`), so detection must come first, by
     `/etc/rc.d/PUPSTATE` live or by `vmlinuz` + `initrd.gz` + `puppy_*.sfs`
     offline.
2. **A Puppy backup model** (`puppy.rs` + `load/puppy.rs`, as for Tiny Hat):
   - back up the ESP and the ext4 partition as files;
   - no chroot, grub-install or initramfs at restore;
   - keep the partition table, both UUIDs, the FAT volume id and the
     partition types (refuse `--new-uuids`: `pdrv=`, SAVESPEC and `search
     --fs-uuid` name the UUID);
   - recreate the NVRAM entry.
3. **The save layer's overlay metadata, kept exactly:** 0:0 whiteout
   devices, `trusted.overlay.*` xattrs (opaque, and any origin/uuid), modes
   and owners. `work/` is restored empty. Verified on the A100 2026-12-12
   (run puppy-2606-20261212-185410).
4. **The live `/`.** bko-holt reads the live `/` as an overlay. `mounts.rs`
   skips it as pseudo, and the ESP isn't mounted, so both drop out. It
   should back up `/initrd/mnt/dev_save` (the ext4) and the ESP instead,
   never the merged `/`.
5. **No fstab.** `/etc/fstab` is empty: load's need for `/` in fstab, the
   offline `--disk` reader and the stick's `source open` (which wants
   `etc/fstab`) all need a Puppy branch.
6. **PUPMODE.** Refuse PUPMODE 13 (or 5) unless just saved. PUPMODE 12 is
   always consistent on disk.
7. **BackShot1 scripts:**
   - `is_puppy` (PUPSTATE);
   - mounts off the save layer: `TREE` (`/run/bs1-src`) and `RO_MOUNTS`
     (`/run/bs1-ro`, where the ESP's hint path `/run/puppy/esp` lands) are
     under Puppy's persistent `/run`. Mount a private tmpfs there first and
     remove it after, or they end up in the save folder and its backup;
   - skip the root-on-disk checks (`bs1-backup`, `bs1-verify`,
     `bs1-common`);
   - coverage from the layout, with the ESP mounted;
   - a package-list branch (dpkg plus PPM's
     `/var/packages/woof-installed-packages`);
   - an adopt branch that installs nothing and only checks;
   - `bs1-common`'s systemd test: Puppy has `systemctl` but runs busybox
     init.

   Status (built, 2026-12-12):
   - `is_puppy` is PUPSTATE's presence. `puppy_mode` reads PUPMODE
     without sourcing the file.
   - `root_mount` on Puppy is `/initrd/mnt/dev_save`. The root-on-disk
     checks in `bs1-backup` and `bs1-verify` then check the save partition
     instead of being skipped.
   - `puppy_scratch` mounts a private tmpfs (`bs1-scratch`, mode 755) at
     `TREE` and at `RO_MOUNTS`. The mount points live inside it:
     - the binds' `initrd/mnt/dev_save`;
     - the ESP's hint, mounted read-only at `RO_MOUNTS/run/puppy/esp` and
       bound at `TREE/run/puppy/esp` (holt's `ESP_AT`);
     - the preflight's header directory.

     `drop_tree` unmounts both and removes the two empty mount-point
     directories. Only those two stay in the upper, and only while a run
     lasts.
   - The tree and the coverage check come from the layout
     (`internal_mounts`). Phase 1 mounts the ESP before `check_coverage`.
   - `package_list` gives dpkg's lines, then woof's.
   - `system_settled` waits until no process has `rc.sysinit` or
     `rc.services` as an argument, then reports `rc.services-finished`.
   - `failed_units` and `hold_snapshotters` skip `systemctl`.
   - `bs1-verify` expects the restore log at `/initrd/mnt/dev_save/bko-holt`.
   - `bs1-restore` subtracts the diff's removals under the save folder's
     `work/`.
   - `bs1-adopt` changes nothing on Puppy. `puppy_check` checks:
     - PUPMODE 12, the save partition, the host name and the keys;
     - `sshd -t` and `sshd -T`, TCP wrappers, the start script, and
       Debian's two scripts off;
     - that sshd and avahi run, the iptables rules, the tools, and
       bko-holt.

     It names each failure and stops.
   - Every python3 BackShot1 runs writes no bytecode (`PYTHONDONTWRITEBYTECODE`
     or `-B`, test_bs1_nopyc.py): the sfs stdlib has no `__pycache__`, so a
     run wrote 24 `.pyc` into the save layer (Thinkpad, 2026-12-12) and the
     next verify counted them; BackShot1 must not change what it checks.
8. **Churn rules for bs1-manifest:**
   - `fsckme.flg` on the save partition (each boot; removed at clean
     shutdown);
   - `/etc/machine-id` and `/var/lib/dbus/machine-id` (dbus-uuidgen each
     boot);
   - `upper/tmp` (removed each boot), `upper/initrd/` (rc.update),
     `/var/run` pid files and sockets (persistent in Puppy), avahi's and
     sshd's runtime files;
   - the 30 s firewall watcher's pid file and `/run/backshot1.boot`.

   Status (built, 2026-12-12):
   - A Puppy baseline is one with a save folder's `upper` directory under
     `initrd/mnt/dev_save` (`puppy_uppers`).
   - The upper is matched as `/` for the generic lists (`puppy_logical`).
   - `puppy_rules` add, by real paths with the prefixes escaped:
     - `fsckme.flg`, in the partition's root and in the install's
       directory;
     - in the upper: the two machine-ids, `tmp` and `tmp/*`, `initrd` and
       `initrd/*`, `run/*.pid`, `run/*/pid`, `var/run/*.pid`,
       `var/run/*/pid` and `run/backshot1.boot`;
     - the save folder's `work/*`.
   - Added by the restore: `initrd/mnt/dev_save/bko-holt` and what is in
     it; changed too, as every restore rewrites `load.log` (`puppy-2606-20261212-132806`); gone is still a loss.
   - Everything else is compared with no exception: the sfs files, the
     kernel, initrd, SAVESPEC and the ESP.
   - No socket rule is needed: the manifest leaves sockets out.

   After the first real run (Thinkpad, 2026-12-12,
   `puppy-2606-20261212-123716`: the restore was right; verify's only FAIL
   was this list), the upper also gets:
   - all of `run/*` (`PUPPY_RUN`): udev's database, connman, cups,
     pipewire and the `/run/dbus` link persist in Puppy's save layer and
     change at each boot. Puppy only: elsewhere `/run` is a tmpfs no
     manifest holds, and Guix and PCLinuxOS keep their own rules. The
     upper's `var/run` keeps only the pid-file rules.
   - `PUPPY_BOOT`: `etc/rc.d/PUPSTATE`, `etc/rc.d/BOOTCONFIG` (the
     initrd's init), `etc/issue`, `etc/mousedevice`,
     `etc/modprobe.d/blacklist.conf`, `mnt/home` (rc.sysinit), `etc/clock`
     (rc.country), `etc/DISTRO_SPECS` and gdk-pixbuf's `loaders.cache`
     (rc.update, each boot), by the 2606 ISO's scripts; and, as observed,
     `etc/keymap`, `dev/null` (a regular file in the upper),
     `root/.Xauthority` and the drive icons
     `root/Desktop/particon-*.desktop`.

## Open and unverified points

The QEMU rehearsal (2026-12-11, PASS) settled these, in QEMU only:

- shim with Secure Boot off loads GRUB without an SBAT complaint, from
  `EFI/Puppy` (NVRAM) and from `EFI/BOOT` (empty variable store).
- The chroot's openssh-server and avahi-daemon postinsts succeed (avahi
  gets uid 103, gid 109).
- The rescue kernel mounts the zstd squashfs, and its overlay xattrs don't
  stop Puppy's overlay.
- connman brings DHCP up unattended, PAM lets root's SSH session in, and
  Puppy's kernel mounts mybig512's XFS.
- First boot's `rc.update` is harmless; the labwc desktop autostarts on
  tty1 and nothing waits on it.
- Puppy ships python3 3.13, which bs1-manifest needs.

Still open (the laptop, or BackShot1 on Puppy):

- **Boot chain.**
  - FrugalPup's `signBinary` step (absent on a live session) is skipped.
- **Packages in the chroot.**
  - 00puppy's `auto-setup-spot` hook, which is busybox-ash with process
    substitution, is bypassed rather than understood.
  - The archive versions may drift; the fallback upgrades held partners.
- **Runtime.**
  - Wired DHCP on the laptop's own NIC (connman did it in QEMU).
  - `rc.firewall` is assumed not to be reloaded later in a way that beats
    the watcher.
- **BackShot1 on Puppy** (7e80f3c7's open points): whether the boot is
  over once no rc.sysinit or rc.services process is left; per-boot files
  the churn rules don't cover yet; the two empty mount points under `/run`
  that are in the save layer while a run lasts.
