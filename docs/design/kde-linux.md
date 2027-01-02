# KDE Linux support (sysupdate, erofs `/usr` files, UKIs)

2026-11-27. Asked for by the user: prepare support for KDE Linux, KDE's own
immutable distribution: a read-only OS image, systemd-sysupdate with up to
four versions side by side, unified kernel images (UKIs) and systemd-boot.
It is written the way Vanilla OS (docs/design/vanillaos.md, ABRoot A/B
roots) and Bazzite (docs/design/bazzite.md, ostree) were, and borrows
PikaOS's (docs/design/pikaos.md) LUKS guest and bootstrap-from-the-stick
pattern. GNOME OS (docs/design/gnome-os.md, a sibling spec written the same
week) shares most of the new machinery; "Shared lines" says what is built
once. **Approved by the user 2026-11-27, every recommendation (the last section).**
Status 2026-12-03: K1 done ("What K1 found", at the end), K2 and K3 in
main, and the two dump bugs K1 found in K2 fixed and proven on the guest; K4
built and proven on the guest ("What K4 found"), K5 ("What K5 found"); K6 built
and passing on two hosts ("What K6 found"). K7-K10 approved 2026-12-03 and paused
until 2026-12-07; K11 waits for the user.
Status 2026-12-12: K7 run and passing, both guests on two hosts, and
restic-bko's compare on `kdelinux-luks` run ("What K7 found"); K8 done the same
day ("What K8 did"): `kdelinux` is a HoltTest2 source and a GuestTest2 guest.
Status 2026-12-13: K10 built, and its QEMU rehearsal with `--luks` passes
("What K10 found").
Status 2026-12-14: K11 done: BackShot1 PASS on the A100 ("What K11 found").
The user approved HoltTest1's restore comparison (K7, fsmeta/judge) the same
day: the gate in docs/os-branches.md is met.

**Conventions.** est. marks an estimate. Every KDE Linux fact carries where
it comes from:

- **[seen]**: read from the real image on Chopin on 2026-11-27,
  `kde-linux_202611270255.iso` (8,227,284,992 bytes, SHA-256
  `f3e253ae84c141aa6b2f07129b34d41b3715a17be3ba66254f0060d5b9332baa`,
  matching upstream's signed `SHA256SUMS`), loop-mounted read-only, never
  booted. The ISO and both `SHA256SUMS` files (with their `.gpg`) are kept
  in `chopin:/bkoscratch/rebuild-inputs/kdelinux/`.
- **[src]**: the `kde-linux/kde-linux` repository at master **645a4bd9**
  (2026-11-27), https://invent.kde.org/kde-linux/kde-linux, with a path in
  it; also `kde-linux/etc-mstack` and `kde-linux/kde-linux-sysupdated`.
  Where the image and the source were both read, they agree.
- **[doc]**: a page under https://linux.kde.org/docs/ (install,
  install-vm, background, updates, boot-failure-recovery, snapshots,
  override-usr, more-software), read 2026-11-27.
- *check*: not seen anywhere, assumed or inferred; settled on the first
  guest (K1) before the code that depends on it.

When the sources disagree, the image wins, then the code, then the docs.
Some docs are known to be stale against RootFSv3 and etc-mstack, so the
spec is not to be "corrected" from them: background says "/home is a Btrfs
subvolume" and that "Btrfs snapshots of /etc are generated automatically",
and boot-failure-recovery's `/etc` rollback (`mv /etc /etc.broken; btrfs
subvolume snapshot /.etc.* /etc`) predates etc-mstack. In v3 `@system/home`
is a plain directory ([src] `subvol/main.py:255-259`; `rootfs-transition:27-36`
migrates a subvolume home away as v2-to-v3).
Code references to this repo are to local `main` at d450b2d. Nothing in the
repo was changed for this spec.

## Summary

- **KDE Linux is Alpha** ("KDE Linux is Alpha software", [doc] the home
  page), built daily, and upstream keeps only the **4 newest daily
  builds** plus any protected versions ([src] `upload-vacuum-v3/main.go:215-237`;
  `testing/` held 202611240254 to 202611270255 on 2026-11-27,
  [seen] the bucket listing). A build we test must be mirrored by us, or it
  is gone in four days. Decision 2 asks for the second version now.
- **It is not A/B partitions.** One btrfs partition (GPT type root-x86-64,
  optionally LUKS2) holds `@system` (mounted as `/`) and, at the btrfs top
  level, up to four **erofs image files** `kde-linux_<VER>.erofs`, one per
  version, each ~7.9 GB. The ESP holds one UKI per version in `EFI/Linux`.
  The initrd mounts the erofs file (file-backed: no loop device) whose version is baked into its own
  UKI as `/usr`. `/etc` is an overlay ("etc-mstack") whose upper is a btrfs
  subvolume per version. No fstab, no crypttab, no `root=`.
- **The backup is the btrfs top level plus the ESP.** The running system
  already mounts the top level at `/system` ([seen] the mount generator),
  so every image file, every `/etc` layer and `@system` with its nested
  subvolumes is under one real mount. The erofs `/usr` and the `/etc`
  overlay are views, dropped as aliases.
- **The boot stage regenerates nothing.** The UKIs (kernel, initrd and
  command line in one PE file), systemd-boot and `loader.conf` come back
  byte for byte with the ESP. The stage checks that every UKI's version has
  its image file, makes the NVRAM entry, and writes its log. No chroot: the
  restored tree has no `/usr` until the initrd mounts one.
- **Everything is found by GPT type, not UUID.** The GPT is restored exactly
  today (types, PARTUUIDs, names, attribute bits), so discovery keeps
  working.
- **Two guests,** `kdelinux` and `kdelinux-luks`, installed by our own
  script that replays the Calamares installer's steps, run from the
  **rescue stick image** in QEMU. The same script installs the A100 from
  the real stick for **BackShot1**, with a new drive-unlock **family U**
  (the drive's key passed by a UKI command-line addon).
- ~9.3 d (est.) with the LUKS guest and BackShot1; ~8.55 d if GNOME OS
  lands the shared sysupdate pieces first.

## Why

- **The fourth immutable design.** ostree has one root and a repository.
  ABRoot has two whole root filesystems. GNOME OS has two `/usr` block
  images on partitions. KDE Linux keeps its versions as **files** on the
  writable filesystem. No guest tests a system whose `/usr` is the mount of
  an image file.
- **A version is a matched pair.** UKI `kde-linux_V*.efi` on the ESP and
  `/system/kde-linux_V.erofs` on btrfs. A restore that loses either half,
  or renames one, leaves a menu entry that cannot boot: on v3 a missing
  image file fails the initrd's `sysusr-usr.mount` (`What=/sysroot/system/kde-linux_${IMAGE_VERSION}.erofs`,
  required by `initrd-usr-fs.target`, [src] `kde-linux-mount-generator`;
  *check* on K1 whether that drops to the emergency shell or reboots).
  (`rootfs-transition`'s "does not exist on root partition" reboot is the
  v1/v2 migration path only; on v3 it exits at line 41 before that test.)
- **Nested btrfs subvolumes nobody mounts.** Each `/etc` layer, `@system`
  itself, `@system/etc`, `@system/.etc.<epoch>` (etc-mstack's migration
  snapshot), every `/home/<user>` and its snapper snapshots are
  subvolumes, none of them a mount point except `@system` and the top
  level. Tools that follow fstab or the mount table miss them.
- **Nothing can be rebuilt.** The initrd is inside the UKI; there is no
  package manager (pacman is deleted, [seen]); `sudo` is a shim for `run0`.
  Every tool BackShot1 needs must already be in the image.
- **KDE's own distribution.** neon's spec (docs/design/kde-neon.md) names
  KDE Linux as out of scope there, "nearer Bazzite's". This is that spec.

## What KDE Linux is (as far as bko cares)

| | KDE Linux `testing`, build 202611270255 | Nearest supported system |
|---|---|---|
| Status | Alpha since Akademy 2025 [doc background]; "85% of the way" to Beta (https://blogs.kde.org/2026/11/01/october-2026-in-kde-linux/). Daily builds, the last 4 kept [seen]. A parallel `testing-buildstream` edition on the FreeDesktop SDK base (~8.96 GB) is experimental; whether it replaces the Arch base is undecided (https://invent.kde.org/kde-linux/kde-linux/-/work_items/727) | Aeon (rolling, immutable) |
| os-release | `NAME="KDE Linux"`, `ID=kde-linux`, no `ID_LIKE`, `VERSION_ID=202611270255`, `IMAGE_ID=kde-linux`, `IMAGE_VERSION=202611270255`, `VARIANT_ID=testing`, `KDE_LINUX_SYSUPDATE_ENDPOINT=sysupdate/v2`, `DEFAULT_HOSTNAME="$-????"` [seen] the UKI's `.osrel`, equal to `/usr/lib/os-release` | AerynOS (rolling, `*`) |
| ISO | One file, both an El Torito ISO and a GPT disk (`systemd-repart --el-torito=true`). p1 `esp` 280M vfat (the live UKI only), p2 `KDELinuxLive` type root-x86-64 with GPT attribute bit 59 (growfs), an erofs **byte-identical to the update's `kde-linux_V_root-x86-64.erofs`** (both SHA-256 `ef8ad47d...`), p3 `KDELinuxLiveExt` erofs, the live sysext with Calamares 3.4.3 [seen] `sfdisk -d`, `blkid`, `sha256sum` | none |
| Signature | `SHA256SUMS.gpg`, EdDSA, key `15AB3EE61CE450CFED1407BF4121B5F4EAEB53CA` "KDE Linux <linux@kde.org>"; `gpgv` with the image's own `/usr/lib/systemd/import-pubring.pgp` says Good signature [seen]. That check is circular: the key comes from the image it checks (open question 3) | |
| Hardware | UEFI only, x86-64 only, ≥2 GB RAM, ≥50 GB disk, "a whole disk"; **Secure Boot must be off** ("until KDE Linux supports it", issue #3 open) [doc install]; a shim is in the image, unused [seen] (*check* its path on K1) | PikaOS (SB off) |
| Disk | GPT: ESP label `ESP`, recommended 4098M, minimum 1024M; one partition named `KDELinux`, type **root-x86-64** (`4f68bce3-e8cd-4db1-96e7-fbcaf984b709`), btrfs, the rest of the disk, minimum 20G. No swap partition (zram only) [seen] `partition.conf`. The installer's `subvol` module forces the type GUID with `sfdisk --part-type`, onto the LUKS partition when encrypted [seen] `subvol/main.py` | |
| btrfs top level | Mounted at **`/system`** (`subvol=/`, `rw,nodev,suid,exec,compress=zstd:-4`, mode 0700, unit `sysroot-system.mount`). Holds `kde-linux_<VER>.erofs` (1 to 4 regular files, read-only by sysupdate), `kde-linux_<VER>.erofs.caibx` (desync indexes), subvolume `@system`, the directory `etc.mstack.v/`, and maybe `@kde-linux_debug_<VER>` [seen] `kde-linux-mount-generator`, "RootFSv3" since 2026-08-09 [src] e41e0676 | none |
| `@system` | `/`, by `rootflags=subvol=@system` on the UKI's command line. `/var`, `/root`, `/opt/local` are plain directories in it. `@system/etc` is a subvolume (the installer's `/etc`; after the first boot a hidden pre-migration copy, kept). The first etc-mstack migration also makes **`@system/.etc.<epoch>`**, a read-write btrfs snapshot of it (one per migration) [src] `etc-mstack` `main.rs:9-12,309-330`. `@system/home` is a directory, each `/home/<user>` a **subvolume** (`BTRFS_SUBVOLUME_HOME=yes`) with snapper's `.snapshots` inside [seen] generator, `subvol/main.py`; [src] `/etc/default/useradd` | CachyOS, Tumbleweed (snapper) |
| `/usr` | `/system/kde-linux_${IMAGE_VERSION}.erofs` mounted file-backed (no loop device, the source `/sysroot/system/...`; measured on K1) `ro,X-mount.subdir=usr` at `/sysusr/usr`, then bound onto `/sysroot/usr`. **IMAGE_VERSION comes from the initrd's own os-release**, so each UKI boots exactly one image file. No dm-verity, no `usrhash=`, no fs-verity: integrity is checked only at download [seen] generator | none |
| `/etc` | Overlay ("etc-mstack", landed 2026-11-16 [src] bad1b621): lower `etc.mstack.v/etc_<VER>.mstack/layer@0`, a symlink to `/sysusr/usr/share/factory/etc`; upper `.../rw/data`; work `.../rw/work`; options `redirect_dir=nofollow,uuid=on,metacopy=off,userxattr,index=off` [seen] generator. Each `etc_<VER>.mstack` is a btrfs subvolume snapshotted forward from its origin version, recorded in `etc.mstack.v/origin-for_<VER>.os-release` by a sysupdate notify hook. The first migration from a plain `/etc` snapshots it to `@system/.etc.<epoch>` and copies the differing files into the new mstack, keeping the originals [src] `etc-mstack` | Vanilla's `/etc` overlay (but `user.overlay.*`, not `trusted.overlay.*`) |
| Quotas | btrfs **simple quotas**, `btrfs quota enable --simple /system`, run by `kde-linux-btrfs.service` each boot and by the installer [seen] | none |
| Boot | systemd-boot 262.1 (`EFI/BOOT/BOOTX64.EFI` = `EFI/systemd/systemd-bootx64.efi`), `loader.conf` `timeout 7`, **Type #2 only** (no `loader/entries/*.conf`). The installer's `shellprocess@uki` (`dontChroot: false`) runs `cp -rfv /usr/share/factory/boot/* /boot/` then `bootctl install` in the target's chroot (NVRAM entry, `loader/random-seed`). ESP mounted at **`/boot`** by gpt-auto (no fstab), through `boot.automount` with an idle timeout (gpt-auto's way; *check* on K1) [seen] factory tree, `shellprocess@uki.conf` | Aeon (systemd-boot), but no sdbootutil |
| UKI | `EFI/Linux/kde-linux_<VER>.efi`, ~253 MB: systemd-stub 262.1, kernel `7.2.11-arch1-1`, mkinitcpio initrd (`HOOKS=(base systemd modconf kms keyboard block sd-encrypt filesystems fsck systemd-extension plymouth microcode sd-shutdown)`, no `autodetect`). Command line: `rw rootflags=subvol=@system,compress=zstd:-4,lazytime lsm=... quiet splash plymouth.ignore-serial-consoles loglevel=3` and more, **no `root=`, no `console=`** [seen] `objdump`, `.cmdline`, `.uname`, `.sdmagic`, the initrd's `etc/mkinitcpio.conf`. A 3 KB `erofs.addon.efi` is published per version as a "Mock artifact for upgrades", for older systems, but no transfer installs it; per-UKI addons appear only through the developer helper `addons.sh` (debug, bootchart) [src] `rebuild-efi:79-81`, `build.sh:151,240-241`, `addons.sh:7-29`, the three `.transfer` files. The factory boot tree carries an empty `EFI/Linux/kde-linux_V.efi.extra.d` (mode 0700, named without the counter, which is the one name systemd-stub reads, measured on K1; [src] `build.sh:145`), restored with the ESP | ZFSBootMenu's UKI (`read_uki`) |
| Boot counting | The installer's UKI is `kde-linux_V+3.efi`; sysupdate installs `+2-0` (`TriesLeft=2 TriesDone=0`) [seen] `60-esp.transfer`. A good boot is blessed by `kde-linux-bless-boot.service`, triggered by its `.path` unit on **either** `/run/kde-linux-bless-userspace` or `/run/user/*/kde-linux-bless-session`. The first is touched by `kde-linux-bless-userspace.service`, statically required by `systemd-bless-boot.service`, with `Requires=boot-complete.target display-manager.service user.slice`: so a boot is blessed once the display manager (plasmalogin) is up, no session needed. `auto-hide-bootloader hide` runs as the bless unit's `ExecStopPost` (`Conflicts=shutdown.target`), so `LoaderConfigTimeout` 0 is set **at the first clean shutdown**, and only if the bless succeeded and no other OS entry exists [src] `kde-linux-bless-*` units, `usr/lib/bless-userspace`, `usr/lib/auto-hide-bootloader`. *Check* that plasmalogin starts (and so blesses) on a headless guest under `multi-user.target` | Aeon (`+L-D.conf`) |
| Initrd | systemd, `systemd-gpt-auto-generator` (finds the root partition **on the disk the loader booted from**), `systemd-cryptsetup-generator` with tpm2 and fido2 token plugins, `kde-linux-mount-generator`, btrfs, erofs, overlay, loop, dm-crypt, nvme; empty `etc/fstab`, no crypttab [seen] | AerynOS (family B) |
| LUKS | Calamares' "Encrypt system" box, LUKS2 (`--sector-size 4096 --key-size 512 --hash sha512`, issue #503). Passphrase only: no TPM2, FIDO2 or recovery key enrolled; no `systemd-cryptenroll` anywhere in the repo [src]. Unlocked by gpt-auto at a Plymouth prompt (seen on K5). The prompt's keymap is the UKI's, so a non-US layout may fail (https://invent.kde.org/kde-linux/kde-linux/-/issues/303) | AerynOS |
| Updates | systemd-sysupdate, three transfers in `/usr/lib/sysupdate.d/`: the erofs file and its `.caibx` to `/system`, the UKI to `PathRelativeTo=boot` `/EFI/Linux`; `InstancesMax=4`, `ProtectVersion=%A`, GPG on [seen]. `kde-linux-sysupdated.socket` (enabled) is a local proxy that rebuilds the new erofs from chunks already on disk. **No timer**: updates are manual, by Discover or `updatectl update` (issue #375) [seen] presets end `disable *`. Rollback: pick an older UKI at the menu (hold Space) [doc boot-failure-recovery]. On 2026-10-29 an infrastructure change (the S3 storage move) broke delta updates for installs from before 26 October ("Protocol Error"); the doc's workaround is `systemctl stop kde-linux-sysupdated.socket`, then `updatectl vacuum && updatectl update` [doc updates] | uupd/abroot, but nothing automatic |
| Install | Calamares 3.4.3, exec sequence `partition, mount, subvol, machineid, displaymanager, hwclock, shellprocess@uki, umount`; **no users, fstab or bootloader module**. The user is made at first boot by **plasma-setup**; the installer leaves `/var/lib/kde-linux/installed-with-plasma-setup`. [seen] `settings.conf`. "Erase disk" is "the most reliable option"; others "may work" but are known to fail [doc install]. No unattended mode found [src] | |
| Access | root locked (`passwd --lock root`); pkexec removed, `/usr/bin/sudo` a symlink to the non-SUID `run0-sudo-shim` [src] `mkosi.finalize.d/40-core.sh.chroot:43-70`; `run0` and polkit; users get `wheel` and zsh. **sshd is in the image but not enabled**; avahi-daemon enabled, nss-mdns wired; NetworkManager [seen] presets, `/usr/bin/sshd` | GNOME OS (run0) |
| Software | Flatpak (seeded from `/usr/share/factory/var`), distrobox, toolbx, podman, docker, incus, systemd-sysext (`~/kde/usr`, [doc override-usr]); Homebrew and Nix documented. Present: btrfs, cryptsetup, snapper, rsync, python3, bootctl. Absent: pacman, zfs [seen]. efibootmgr, ukify and the addon stub: *check* | |

**A fresh install has one version.** Calamares' `subvol` copies the live
p2 erofs byte for byte to `kde-linux_${IMAGE_VERSION}.erofs` ([src]
`subvol/main.py` `_copy_image`, 262-292). The UKI comes separately:
`shellprocess@uki` copies the erofs's own `usr/share/factory/boot` tree,
whose UKI was named `kde-linux_V+3.efi` at build time ([src] `build.sh:60,186`),
not the ISO's live ESP (whose UKI has no counter). The other three "slots" are
empty until the first `updatectl update`. A dump of such a system is
faithful with one version; the guests are given a second (below).

## What works today, and what breaks

**`bko-holt dump`:**

- `osrel.rs` `SUPPORTED` (`holt/src/osrel.rs:~165-327`) has no
  `kde-linux` row, and `ID_LIKE` is ignored (`check_supported`,
  osrel.rs:350): dump refuses KDE Linux. That is the safe default.
- **`/usr` breaks the layout.** It is a file-backed erofs with no block device
  (K1; this spec first took it for a loop mount), and
  `PSEUDO` (`holt/src/mounts.rs:72-104`) has `overlay` and `squashfs` but
  not `erofs`. Dump would list it as a layout mount, and load would refuse
  it ("erofs isn't a filesystem bko-holt load can make",
  `load/commands.rs:4264-4270`). Its image file is only in the mount's
  source, as the initrd's path, `/sysroot/system/kde-linux_V.erofs`.
- **The `/etc` overlay** is dropped as pseudo, which is right: its upper is
  under `/system`.
- **The top level at `/system` and `@system` at `/`** are both real btrfs
  mounts of the same filesystem. The nested subvolumes (each mstack,
  `@system/etc`, `@system/.etc.<epoch>`, each home, each snapshot) are
  listed by the btrfs probe like any subvolume (*check* on K1's dump). But
  the generic `backup_sources` (`holt/src/report/sources.rs:60-71`) emits
  `@system` at `/`, while this spec's `/` is `/system`; two mounts on one
  path are settled by "the later one wins", and `alias_of`
  (`mounts.rs:130-146`) drops neither, both being subvolume roots. K2
  replaces the generic entries on KDE Linux (below).
- **The ESP at `/boot`** is mounted by gpt-auto through `boot.automount`
  with an idle timeout. While mounted it is in the mount table and
  `esp_inventory` (`holt/src/boot.rs:311-346`) lists its files; once the
  timeout expires the table shows only `autofs` at `/boot`, which is in
  `PSEUDO` (`mounts.rs:72-104`), and nothing in holt/src touches `/boot` to
  trigger it (only `parttable.rs` mentions "automount", as a GPT bit), so
  `esp_inventory` and `backup_sources` would miss the ESP.
  `systemd_boot_json` (`boot.rs:443-520`) reads `loader.conf` and Type #1
  entries only: the UKIs are listed but not understood. `read_uki`
  (`holt/src/zfsbootmenu.rs:163-182`, the struct at 100-110) reads
  `.osrel`, `.cmdline`, the kernel version (from `.linux`'s bzImage
  header; there is no `.uname` field) and `.sdmagic`, but returns None for
  any PE without both `.linux` and `.initrd`, so it cannot read a
  command-line addon.
- **No ZFSBootMenu mix-up:** `zbm_why` (zfsbootmenu.rs:252-279) needs a
  ZFS boot environment for a UKI without `root=`.
- **Packages:** `/var/lib/pacman/local` is absent (the db is deleted),
  so the package list is empty, which is true. The loader is still found
  by `LoaderInfo` (`boot.rs:1288`).
- **Initramfs:** `initramfs_json` (`boot.rs:1028-1079`) picks the
  generator from the package list (`has_package`), which is empty here, so
  it reports none; it must say `prebuilt` (in the UKI). (bs1-luks's
  `lk_generator`, below, does go by command presence.)

**`bko-holt load`:**

- **Mount stage:** fstab-driven (`btrfs_plans`); there is no fstab. It
  needs a layout-driven tree, as ABRoot's `part-future` and `boot/init`.
- **Gate:** `restored_marker` (`holt/src/other/mod.rs:328-345`) defaults
  to `etc/fstab`, and `status.rs:382` tests `etc/fstab` and
  `etc/os-release`. Neither is at the top of the restored tree.
- **Boot stage:** the generic stage (`boot_stage`,
  `load/commands.rs:6079-6094`) chroots into the target, which has no
  usable `/usr` (an empty mount point), so every chroot fails. The
  `("systemd-boot", true)` arm (commands.rs:6521-6531) would run
  `bootctl install --no-variables` over the image's own systemd-boot.
- **GPT works as is:** `writetable.rs` and `parttable.rs:557-596` keep
  type GUIDs, PARTUUIDs, names and attribute bits 59/60/62/63, so
  gpt-auto finds the restored root and ESP.
- **LUKS:** the generic path makes a new header with `luksFormat`, the
  source's UUID and label. With a passphrase-only volume that loses
  nothing. It already passes the probed sector size and key size
  (`load/commands.rs:2310,2347,2350`; `probe/luks.rs:125,147`).
  There is no crypttab, so whatever in load expects one for the volume's
  name (`root`, gpt-auto's) needs a layout-driven path.
- **NVRAM:** `efi_entries` (commands.rs:8034) makes `Linux Boot Manager`
  `\EFI\systemd\systemd-bootx64.efi`. Right as is.
- **EFI variables** are recorded (`efi.rs:436-456`) but not restored:
  `LoaderConfigTimeout` (the hidden menu) and `LoaderSystemToken` are lost,
  both harmless (below). So is `LoaderEntryDefault`, which is not: if the
  user ran `bootctl set-default` (or a GUI did), the restored machine boots
  the newest version, not the recorded default (below).

**rustic-bko and restic-bko:**

- The erofs files are **regular files** of ~7.9 GB, read-only
  (`ReadOnly=yes` in the transfer: *check* whether that is a mode or the
  btrfs `+i`/read-only property). Content is exact either way.
- The `/etc` uppers use **`userxattr`**: whiteouts are char 0:0 and the
  overlay's marks are `user.overlay.*` xattrs, not `trusted.*`. Vanilla's
  V6 showed both archivers keep `trusted.overlay.*` and whiteouts; `user.*`
  is the easier namespace. *Check* in K6.
- **Nested subvolumes** have their own `st_dev`. A backup that stays on
  one filesystem by `st_dev` stops at each one. *Check* what bko's backup
  of `/system` does with them, and that load makes each as a subvolume
  before it fills it (load already makes every subvolume in the layout,
  `load/commands.rs:5891`).
- **Dedup between versions:** consecutive dailies share most chunks
  (sysupdated's delta depends on it), but the erofs is zstd-compressed in
  64K pclusters. *Check* how much rustic's content-defined chunks find.

**Guest tools, SticTest1, HoltTest1, BackShot1:** none knows erofs files,
Type #2 UKIs, sysupdate or a btrfs top level as the tree; `bs1-adopt`
would try `pacman -Sy` on a read-only `/usr`; `bs1-luks`'s `lk_generator`
(208-222) would pick mkinitcpio and "remake" an initrd nothing boots.

## The design

### One tree convention: the btrfs top level

Every tool that backs up or mounts a KDE Linux system builds the same tree:

| Path in the tree | What | Found by |
|---|---|---|
| `/` | the btrfs **top level** (subvolid 5), raw | the mount at `/system` (running); the root-x86-64 partition (offline) |
| `/@system/boot` | the ESP | the vfat mount at `/boot` (running); the ESP partition type on the same disk (offline) |

So `/@system/etc` is the installer's `/etc` subvolume, `/etc.mstack.v/`
holds the real `/etc` layers, `/@system/usr` is an empty mount point, and
`/kde-linux_V.erofs` is each image. Restoring this tree restores exactly
what the next boot composes. Nothing is read through the overlay or the
erofs mount. The running `/` (`@system`) is not a second source: it is
inside the top level.

**Who builds it.** As for ostree and ABRoot: on the running source, `dump`
writes `storage.backup_sources` with those two entries (`/system` is
mounted, so `from` is a string, no mount hint needed). On a disk, load and
vm-mount derive the same tree from the layout. A corpus test ties the two.

**Subvolumes inside the tree.** Every nested subvolume is in the layout
(path, read-only flag, parent, `generation` for snapshot order); load makes
them in path order before it restores files into them, and makes snapper's
read-only snapshots through the existing snapshot sharing
(`load/shared.rs`), as CachyOS and Tumbleweed do (Decision 6).

**Simple quotas** need a fix in load's existing path, not a new line. Load
already passes the source's `simple_quota` feature to mkfs as `-O squota`
(`load/commands.rs:3560`; the probe, `report/btrfs.rs:156`), but
`btrfs_quota()` then runs a plain `btrfs quota enable` (about 4707), which
turns on full qgroups, and with shared snapshots (Decision 6) that enable
is deferred past the restore (`if quota && plan.shared.is_empty()`,
4681-4684), when simple quotas would never count the extents already
written. K3 makes `btrfs_quota` squota-aware: when the source has
`simple_quota`, rely on `mkfs -O squota` alone, never run a full `quota
enable`, never defer anything past the restore, and still replay
higher-level qgroups and limits if any. A unit test covers it.

### Detection

KDE Linux is recognised by markers, not os-release alone:
`/usr/lib/sysupdate.d/50-root-x86-64-erofs.transfer` with
`MatchPattern=kde-linux_@v.erofs`, and `/usr` the erofs of the
image file `<top>/kde-linux_<IMAGE_VERSION>.erofs`: file-backed (the mount's
source, with the initrd's `/sysroot` taken off), or by a loop device's
`backing_file`. Then
`boot.sysupdate` is written, with a `kdelinux` part. Version 1 supports
**RootFSv3 with etc-mstack** only: a top level holding `@system` and
`etc.mstack.v/`. Older layouts (`@kde-linux_<V>` subvolumes,
`@etc-overlay`, `@home`; migrated by `btrfs-migrator` at boot) are
refused, as is any `VARIANT_ID` other than `testing` (Decision 1).

`SUPPORTED` gets `("kde-linux", "*", "KDE Linux")`, rolling like
`aerynos`. The marker check is what makes it safe: a layout we haven't
seen is refused by name, not loaded by guess.

### `dump`

- **`boot.sysupdate`**, a new section in `holt/src/sysupdate.rs`, built
  once with GNOME OS (Shared lines): the transfer files (source pattern,
  target path, `InstancesMax`, `ProtectVersion`, `TriesLeft`), the booted
  version (`IMAGE_VERSION`), and per version found on disk:
  - the UKI: file name, counter (`+L` or `+L-D` or none), size, SHA-256,
    `read_uki`'s `.osrel` `IMAGE_VERSION`, `.cmdline`, kernel version,
    stub;
  - any per-UKI addons in the UKI's `.extra.d/` (the empty dir included),
    named without the boot counter, the only one systemd-stub reads, and
    global ones in `loader/addons/` (name, size, SHA-256, `.cmdline`,
    `.sdmagic`), read by a small new PE-section reader, since `read_uki`
    refuses a PE without `.linux` and `.initrd`;
  - the `kdelinux` part: the image file's name, size and read-only state,
    the `.caibx` file, `etc_V.mstack` present, `origin-for_V.os-release`
    present and its origin, each `@system/.etc.<epoch>`, the debug
    subvolume if any.
  Hashing four 8 GB files at dump time costs minutes; dump records sizes
  and leaves the hashes to the manifest and HoltTest1's judge (*check* the
  time on K1).
- `half_versions`: a UKI with no image file, an image file with no UKI.
  A dump with one is warned about; load refuses it unless the half is
  not the booted version (an update was interrupted: a note, kept as is).
- `efi.rs`'s variables as today, plus `LoaderConfigTimeout`,
  `LoaderEntryOneShot`, `LoaderSystemToken` present or not
  (`LoaderEntryDefault` is already read, `efi.rs:454`).
- **The ESP automount:** on a gpt-auto system dump stats `/boot/` (and
  `/efi/`) before it reads mountinfo, so an expired `boot.automount` is
  mounted again, and warns if `/boot` is still `autofs`. K2's fake tree
  has an autofs-only `/boot` case.
- **mounts:** an erofs of an image file inside a recorded filesystem (by a
  loop device, or file-backed) is a view, not a layout mount (also for
  `/sysusr/usr`); any other loop mount of such a file is an alias of it. The debug sysext bind at `/var/lib/extensions/debug`
  is a bind, dropped as today.
- **`storage.backup_sources`:** the two entries above, with a `note` that
  `/` of the tree is `/system`. On KDE Linux they **replace** the generic
  entries (`report.rs:1269`) rather than join them as ABRoot's do
  (`report.rs:1322-1333`, which only adds paths not already there): a
  test checks `/` comes from `/system` and no `@system` entry exists.
- **initramfs:** `generator: prebuilt`, `in: uki`, for each UKI; the arm
  keys on `boot.sysupdate`/UKI presence, not on `/usr/lib/kernel/*.initrd`.
- **The loader:** systemd-boot via `LoaderInfo`, with `type2: true` and
  the UKI list; the presence of `boot.sysupdate.kdelinux` is what makes
  load take the KDE Linux path.
- **`redact.rs`:** `KDELinux`, `ESP`, `KDELinuxLive` labels and the host
  pattern `kde-linux` are generic words; `DEFAULT_HOSTNAME`'s `$-????`
  makes host names like `kde-linux-a1b2` (*check*), redacted as hosts.

### `load`

- **Assemble and format:** the generic GPT, LUKS and btrfs paths (`mkfs
  -O squota` from the source's features, the squota-aware `btrfs_quota`
  above), then the subvolumes in path order.
- **Mount stage, layout-driven:** the top level (`subvol=/`) at the
  target, then the ESP at `@system/boot` (*check* that load's mount stage
  accepts a mount point inside a subvolume path; ABRoot's `part-future`
  was the same shape).
- **Gate and status:** `restored_marker()` returns `&'static str`
  (`other/mod.rs:328`, as abroot's `marker()`, `load/abroot.rs:53`), so it
  cannot name `kde-linux_<V>.erofs`. On KDE Linux it returns the fixed
  **`@system/etc/machine-id`** (`load/kdelinux.rs`,
  `checks::RESTORED_MARKER`): a regular file only the restore writes. Not
  `etc.mstack.v`, as this spec first had it: the format stage makes that
  directory for the mstack subvolumes, so it would be there before any
  restore (d8faaa9b). Dump records that the source has the file
  (`restored_marker_present`) and a source without it is refused; K1
  confirmed it ("What K1 found"). status.rs (375-385) gets the same branch; the booted
  version's image and UKI are tested by the boot stage's check script
  (step 3). No signature change.
- **The boot stage,** an early `if let Some(k) = kdelinux::of(..) { return
  self.kdelinux_boot(..) }` beside ostree, abroot, snapcore and
  transactional (commands.rs:6083-6094):
  1. The atimes listed `if-missing` first.
  2. A note: the ESP, the UKIs, `loader.conf`, the image files and the
     `/etc` layers are restored as they were; no initramfs, no `bootctl
     install`, no chroot.
  3. A consistency check, a shell test the plan shows: for each
     `EFI/Linux/kde-linux_*.efi`, its name without the counter gives V,
     and `<top>/kde-linux_V.erofs` exists with the dump's size; the
     booted version's UKI and image both exist; each `etc_V.mstack` the
     dump had exists, with its `rw/data`, and each `@system/.etc.<epoch>`
     the dump had is a subvolume; `layer@0` is the symlink to
     `/sysusr/usr/share/factory/etc`; `EFI/BOOT/BOOTX64.EFI` and
     `EFI/systemd/systemd-bootx64.efi` exist. A mismatch fails the stage.
     Counter names are kept as they were, with a note when the booted
     version's UKI still has one (backed up before it was blessed: the
     first boot counts it down again).
  4. `efibootmgr` entries as today, unless `--no-nvram`.
  5. The log into `{t}/@system/var/log/bko-holt`.
  6. The generic tail (`boot_tail`, commands.rs:6921, and
     `readonly_sets`, 6070-6076: the snapshots' read-only flags).
- **Not restored, said in a note:** `LoaderConfigTimeout` (the restored
  machine shows the menu for 7 s until its first clean shutdown after a
  blessed boot hides it again), `LoaderSystemToken` (systemd-boot then
  doesn't credit the restored `random-seed`; harmless, open question 5),
  and `LoaderEntryDefault`: when the dump has one, the plan says so in a
  note (the restored machine boots the newest version, not that entry) and
  bs1-sysupdate warns at preflight. Restoring it through efivarfs from the
  stick is open question 9.
- **Plan problems on KDE Linux, v1:** a layout other than RootFSv3 with
  etc-mstack; a `VARIANT_ID` other than `testing`; a half version that is
  the booted one; BIOS; `--new-uuids` and `--fit-largest` (nothing names
  a UUID, so both could work, but nothing has tested them: refused until
  a test says so); an active systemd-homed home (homed is enabled by
  preset, *check* whether plasma-setup uses it); an image file whose size
  doesn't fit the target.

### LUKS

Passphrase-only, one LUKS2 volume holding the btrfs, typed root-x86-64,
no crypttab. The generic LUKS path applies with the source's UUID, label
and parameters (sector size 4096, key size 512, sha512; already passed
from the probe, `load/commands.rs:2310,2347,2350`). The volume is
opened as `root` (gpt-auto's name, confirmed on K5) for the restore. No TPM token is
enrolled by the installer, so a new header loses nothing; a user who adds
a `systemd-tpm2` token later is the GNOME OS case (keep the header,
`dump --keep-luks-header`), which this spec doesn't test.

## Guests

Two, UEFI, **Secure Boot off** (`vm-run-options`: `--uefi
--no-secure-boot --memory 4096`), disk **64G** sparse (the docs ask 50 GB,
two versions take ~16.5 GB), the ESP at the installer's 4098M. Inputs in
`chopin:/bkoscratch/rebuild-inputs/kdelinux/`, shared by both guests.

| Guest | Layout | What it covers |
|---|---|---|
| `kdelinux` | Calamares' "Erase disk": ESP + btrfs `KDELinux` root-x86-64, two versions (V1 installed from the older mirrored sysupdate set, V2 by sysupdate from the newer set), a `tester` user with a home subvolume and one snapper snapshot | the tree, image files, Type #2 UKIs, counters, etc-mstack across an update, nested and read-only subvolumes, squota |
| `kdelinux-luks` | the same with "Encrypt system": LUKS2 under the btrfs, typed root-x86-64; one version | gpt-auto LUKS with no crypttab, the generic LUKS path, the typed passphrase; the A100's layout |

**How they are built (Decision 3):** one script,
`testvm/kdelinux/install.sh [--luks KEYFILE] DISK IMAGE_DIR HOSTNAME`,
replays the installer's steps [seen] `subvol/main.py`, `shellprocess@uki`.
**IMAGE_DIR** holds either an ISO or a sysupdate set
(`kde-linux_V.efi`, `kde-linux_V_root-x86-64.erofs`, `.caibx`,
`SHA256SUMS`, `SHA256SUMS.gpg`). The set is enough: the installed UKI
comes from the erofs's own `usr/share/factory/boot` (the build-time
`kde-linux_V+3.efi`), never from the ISO's live ESP, and the erofs is the
same bytes as the ISO's p2. So the mirror keeps sets, and an ISO is only a
convenience for the hand-run Calamares diff.

1. GPT: ESP 4098M vfat label `ESP`; the rest named `KDELinux`, type
   root-x86-64. With `--luks`, `cryptsetup luksFormat --type luks2
   --sector-size 4096 --key-size 512 --hash sha512 --key-file KEYFILE`
   on it, opened as `root`.
2. `mkfs.btrfs`, mount with `compress=zstd:-4`, `btrfs quota enable
   --simple`, subvolumes `@system` and `@system/etc`, the directories
   `boot proc sys dev run usr home` in `@system`.
3. The erofs copied byte for byte to `<top>/kde-linux_V.erofs`: from the
   set's `_root-x86-64.erofs`, or the ISO's p2 by its GPT offset with
   `dd`; its SHA-256 checked against the signed sysupdate `SHA256SUMS`.
4. `@system` mounted at a work dir, the erofs (`X-mount.subdir=usr`) at
   its `usr`, the ESP at its `boot`; `/dev`, `/proc`, `/sys`, `/run` and
   efivarfs bound in. Then the same split as the installer, whose
   `subvol/main.py` "runs outside the chroot" (line 5) with the live
   system's tools and `--root=` (339-366): from **outside**,
   `systemd-machine-id-setup --root`, `systemd-sysusers --root`,
   `systemctl --root preset-all` (and `--global`), `systemd-tmpfiles
   --root --exclude-prefix=/usr --create`. The installer's live system is
   the same image, so its tools match; the stick's systemd may be older
   (*check* on K1 that it accepts the image's sysusers, presets and
   tmpfiles, else run those three in the chroot, equivalent for these
   `--root`-aware tools). The installer's `systemd-nspawn -D root true`
   (328-331) only triggers base_filesystem_create; install.sh runs it the
   same way if the stick has nspawn, else `mkdir`s the same tree (*check*
   by the K1 diff). Only `shellprocess@uki`'s part runs **in a chroot**
   (`dontChroot: false`): `cp -rfv /usr/share/factory/boot/* /boot/`,
   `bootctl install`. Then `touch
   /var/lib/kde-linux/installed-with-plasma-setup`.
5. Our own steps, which every guest gets: `sshd.service` enabled, root's
   SSH key and a generated password (root is locked by the image: *check*
   that a key login works for it under `UsePAM yes`, else unlock it), the
   `tester` user, `multi-user.target` as the default (plasma-setup's
   first-boot GUI skipped: *check* how it is gated), and a **global
   command-line addon** `loader/addons/bko-console.addon.efi` adding
   `console=ttyS0,115200n8` (systemd-stub ≥255 reads global addons;
   *check*; built with ukify where it is available, see open question 4).
   Prints BACKOTTER-INSTALL-OK.

`testvm/make-kdelinux.sh [--iso-dir DIR] FLAVOR WORK_DIR` boots the
**rescue stick image** (the slim Linux image, which has `sgdisk`,
`cryptsetup`, `mkfs.btrfs`, `mkfs.vfat`; *check* the erofs module and
btrfs-progs' `--simple`) under QEMU with the blank disk and a second drive
holding the ISO and install.sh, runs install.sh over SSH, then boots the
disk alone by its NVRAM entry. That is exactly the A100's path (BackShot1
below), so the guest build rehearses it. The cost is drift from Calamares:
K1 does one GUI install by hand and diffs its GPT, subvolumes, `/etc`, ESP
and `/var/lib/kde-linux` against install.sh's.

**The second version.** The first boot runs as installed. Then the build
points a drop-in `/etc/sysupdate.d/*.transfer` copy at a local mirror of
V2's `sysupdate/v2/` files (served over QEMU's user network from the build
host, GPG kept on), runs `updatectl update`, reboots into V2, writes
`/etc/bko-version` in each version's mstack, and powers off. Both UKIs and
both image files exist, V2 is the default, and V1 boots by `bootctl
set-oneshot`. A boot is blessed once `display-manager.service`
(plasmalogin) is up, no session needed; *check* that plasmalogin starts on
the headless guest (its `Requires=` likely pulls it in under
`multi-user.target`): if not, the build blesses by hand with
`systemd-bless-boot good`, and the spec says so.

**Room** (est., *check* in K1): two image files 15.8 GB, two UKIs 0.5 GB,
`/var` with flatpak seed ~1-2 GB: ~18 GB written. HoltTest1's D ~40 GiB:
over the hosts' 29 GiB ceiling, so its runs go to `/bkoscratch` (`HT_RAM=0`,
`cmp-run.sh --reserve 0 5`), as vanilla3's do, on hosts with
`holt_disk_mode`. The guest keeps `InstancesMax=2` by an `/etc/sysupdate.d`
override so updates don't grow it to 32 GB (Decision 8).

**Guest tools:**

- **vm-mount, KDE Linux mode:** a GPT root-x86-64 partition holding
  `@system` and `etc.mstack.v` at its top level: mount the top level at MP
  and the ESP at `MP/@system/boot`. `vm-chroot` builds the composed view
  for commands: `@system` with the booted version's erofs on `usr` and the
  mstack overlay on `etc` (read-only under `--ro`).
- **vm-update:** the shared `# t2-section: Linux.sysupdate` in
  `testvm/update/in-guest.sh`, before Linux.common: `updatectl update
  </dev/null`, "nothing newer" is success, a step when a new version
  appears, after the reboot the booted version must be the newest and its
  UKI blessed. `pkgset.sh`'s `base pm sysupdate` (IMAGE_VERSION and the
  installed versions), `fingerprint.py`'s `LINUX_KINDS`, vm-update's
  header. A daily update is ~8 GB unless sysupdated's delta works on the
  guest (*check*).
- **GuestTest2:** `K-uki` (one UKI per image file, each `.osrel` version
  matched) in `t2lib/guest_judge.py`, with a `KERNELS_MAX["K-uki"]` entry
  (2, by Decision 8; 4 if upstream's count is kept; guest_judge.py:28-31), `check-image.sh` and
  `check-after.sh` (booted = newest), a `sysupdate` section in
  `guest/known-lines.json`.
- `rebuild-one.sh`: a `kdelinux|kdelinux-luks` line; the `.iso` is an
  input as is (`input_file()` treats `*.raw` as an output, not `.iso`).

## Tests

**SticTest1** (`testvm/stictest1/kdelinux`): a scratch btrfs laid out like
the guest's top level, with simple quotas on: `@system` with `@system/etc`
and a read-write snapshot `@system/.etc.<epoch>` of it, a home subvolume holding a read-only snapshot, an `etc.mstack.v` with two
mstack subvolumes (one snapshotted from the other), a `layer@0` symlink, an
upper holding a whiteout (char 0:0), an opaque directory
(`user.overlay.opaque=y`) and other `user.overlay.*` xattrs, a 1 GiB
read-only regular file standing for an image; and a FAT ESP with UKI-sized
files and `+3`/`+2-0` names. Checks: every subvolume back as a subvolume
with its read-only flag, the xattrs and whiteouts, the big file's bytes,
labels and UUIDs; both archivers, two hosts, 0 FAIL. Entries in
`stic/manifests.json` and `limits.json`, `check-manifests.py`'s count up by
one.

**HoltTest1** (Decision 9: 1Obscure): ht1.sh backs up through vm-mount's
tree, loads onto a blank disk, and boots the restored disk alone,
**twice**: the default (V2), then V1 by `bootctl set-oneshot
kde-linux_V1.efi` over SSH (no console needed). Each boot must report
IMAGE_VERSION, `/usr`'s backing file, `/etc/bko-version` and `/proc/cmdline`
equal to the source's for that version. judge.py's `KDELINUX_KEPT`
requires byte-identical: `BOOTX64.EFI`, `systemd-bootx64.efi`,
`loader.conf`, every UKI and addon (counter renames allowed, bytes not),
every image file and `.caibx`, every `etc_V.mstack/rw/data` tree and
`origin-for_*`, `@system/etc` and each `@system/.etc.<epoch>`; it allows
`var/log/bko-holt`, the journal, `random-seed` and the counter renames
each boot makes. The existing `*_KEPT` rules are keyed on system paths
(`boot/efi/...`, `etc/...`, judge.py:324-424), which the top-level tree
doesn't have, so the judge maps paths first: tree
`etc.mstack.v/etc_V.mstack/rw/data/X` is judged as `etc/X` (V the booted
version), `@system/boot/...` as the ESP, other `@system/X` as `X`. The
same mapping serves bs1-manifest. `etc/machine-id` is required
byte-identical: nothing regenerates it.

**Test2:** golden plan `holt/tests/corpus/kdelinux/{src.json,plan.txt}`
from the guest's dump (no chroot, no `bootctl`, the squota line, the
subvolumes in order), `classes.json` (`holt.families.Obscure`, `holt.uefi`),
`holt/spec.json`, `guest/spec.json` (`pm` `sysupdate`, `S-none`, `L-sd`,
`K-uki`, `fw` `uefi`), `estimates.tsv`, `plan.py`'s source count with the
README and tests, `tests/fixtures/p2/world.py`, the re-blessed p2 goldens.
Done when two corpus builds give the same sha256, leakscan finds 0, and
`t2 plan HoltTest2 kdelinux` shows the cell runnable.

**BackShot2:** a `sysupdate` trait in `testvm/backshot2/bs2lib/families/`
(shared with GNOME OS), later, not in this plan's estimate.

## BackShot1 (QEMU rehearsal, then the A100)

**The A100** (`a100.conf`: Lenovo A100, Samsung PM9C1a 512 GB serial
`S7XMNF0Y787118`, onboard Ethernet, French keyboard) runs PikaOS on LUKS
today ([[pikaos-luks-backshot1]]). KDE Linux replaces it.

### The install, remotely from the rescue stick

The user's only console jobs: Secure Boot off in the firmware if it is on
(*check* from the stick with `mokutil --sb-state` or the `SecureBoot`
EFI variable; the stick itself boots either way), and booting the stick.
Then all over SSH:

1. The pinned sysupdate set (`testvm/kdelinux/pins.sh`: V1's `.erofs` and
   `.efi`, V2's three files, `SHA256SUMS` and `.gpg`) in
   `/mnt/bs1-backup/iso/kdelinux/sysupdate/` on the drive (`a100.conf`'s
   `BACKUP_LABEL`: `bs1-a100`, ext4, partition 4 of the A100's own rescue
   stick since 2026-12-13, no longer mybig512), or anywhere the stick reads
   (*check* room: ~16 GB).
2. `sudo bash /mnt/bs1-backup/backshot1/kdelinux/kdelinux-bootstrap.sh
   --luks --unlock-from bs1-a100 S7XMNF0Y787118 SET_DIR KEYS_DIR a100`: refuses a serial no
   disk or several disks have, a USB disk, a disk with anything mounted or
   open, and a set whose pinned sums don't match, before erasing anything;
   then erases the disk with that serial and runs `install.sh --guest
   KEYS_DIR --console none --luks` with BackShot1's `keys/disk-passphrase`
   as the key file (no final newline, never printed), V1 from the set;
   checks the result read-only and puts bootctl's "Linux Boot Manager"
   first in BootOrder: the entry whose `efibootmgr -v` path is the new
   ESP's partition GUID and `\EFI\systemd\systemd-bootx64.efi`, not an
   earlier OS's entry of the same label (bootctl keeps those); it dies if
   there is none. `--unlock-from LABEL` (opt-in, with `--luks`; since
   2026-12-14, after "What K11 found") makes the first boot untyped: it
   refuses, before erasing, a label that isn't exactly one partition's or
   disk's, is on the target, or whose `/backshot1/keys/disk-passphrase`
   isn't KEYS_DIR's bytes; after the install it builds, with the image's own
   `ukify`, a one-off addon with family U's command line,
   `loader/addons/bs1-firstboot.addon.efi`, which bs1-adopt removes once
   its own is there.
3. The disk boots by its NVRAM entry. With `--unlock-from` its first boot
   (V1) opens from the drive, which stays plugged in; without it, it asks
   the passphrase at Plymouth (typed where the US keys would be, issue
   #303): the **only** typed boot (user, 2026-12-13). Right after it,
   `testvm/kdelinux/steps.sh`'s `first-boot --keep-target V1`, `user-files
   V1` and `transfers` over SSH as root (`ssh root@a100 bash -s -- STEP
   ARGS <steps.sh`), then BackShot1's `stage` and `adopt` (family U,
   below): every later boot opens from the drive, nothing typed.
4. Then, nothing typed: `update SET_DIR-or-URL` (V2 by
   systemd-sysupdate, with the delta proxy held), then on V2 `version V2`,
   `user-files V2`, `oneshot V1`, a boot of V1 and one of V2 again. V2's
   `/etc` layer is started from V1's by the update, so adopt's host key,
   drop-ins and LUKS record are in it without a second adopt (the
   rehearsal checks each boot's copy against adopt's); the addon is on the
   ESP, which every version shares. The header of kdelinux-bootstrap.sh
   has the steps in full; "The A100 runbook" below the commands.
   make-kdelinux.sh runs the same steps.sh and pins.sh for the guest.

`REST_SERVER=FILE|none kdelinux-bootstrap-qemu.sh [--luks [--untyped]] TEST_IMG
SET_DIR TOOLS_DIR WORK_DIR [PORT]` is its rehearsal, as
`pika-bootstrap-qemu.sh`: a blank NVMe with the A100's serial, a USB drive
(ext4, labelled as bs1-qemu.py's drive) laid out like the A100's
`bs1-a100` and attached at every boot, V1's erofs as a read-only disk
(`--image`), the refusals, the install, then the disk through steps 3-4 in
that order: the passphrase typed through QEMU's monitor at V1's first
boot alone, `stage`'s files put on the drive and bs1-adopt run from it,
then every boot with no typer, each checked to say `UNLOCK=drive` and to
have adopt's files as adopt left them (V2 served from the host); then
bs1-qemu.py `--adopted` on it (its own first adopt must change no LUKS
file, its source boot types nothing; the boot without the drive, the
restored other version by `bootctl set-oneshot`), backing up to a
throwaway REST server (restic's `rest-server`, `REST_SERVER`, on the
rehearsal host with a fresh login: never Bigfoot's). `--luks --untyped`
runs the bootstrap with `--unlock-from BKOBACKUPA` and no typer at V1's
first boot either: that boot's journal must show the drive's key, and the
one-off addon must be gone after adopt. Its header has the cmp-run command.

The alternative is the user installing by hand from the live ISO with
Calamares and enabling sshd at the console (`run0 systemctl enable --now
sshd`): ~20 min of the user's time and a USB stick with the 8.2 GB ISO
(Ventoy is unsupported). Decision 10.

### Unlocking from the drive: a new family U

Family S edits crypttab and rebuilds the initrd: impossible, the initrd is
in the UKI. Family B (AerynOS) is the right **mechanism**: systemd in the
initrd reads `rd.luks.uuid=`, `rd.luks.key=UUID=PATH:LABEL=mybig512` and
`rd.luks.options=UUID=keyfile-timeout=30s` and takes the key from the drive
itself, falling back to the prompt. Only the **delivery** is new: B writes
the arguments into Type #1 entries through blsforme, and KDE Linux has
none. Family U puts them in a **global command-line addon**,
`loader/addons/bs1-luks.addon.efi` (Decision 11):

- it survives updates (a new UKI name gets it too), and holds no secret
  (a path and a label);
- with Secure Boot off, systemd-stub loads it unsigned (*check*);
- it comes back with the ESP, so the restored system unlocks from the
  drive with no change to the restore;
- `bs1-adopt --luks-off` deletes it.

The bootstrap's one-off addon (`--unlock-from`) is a second file,
`bs1-firstboot.addon.efi`, not `bs1-luks.addon.efi` made early: adopt would
find that one "already there", never list it in `/etc/backshot1/made`, and
`--luks-off` would leave it unlocking. Adopt removes the one-off only after
writing its own (a run cut short between leaves both: the same arguments
twice, the next run clears it), and records it nowhere, so `--luks-off` never
puts it back; `--luks-off` removes it too, adopted or not. If adopt ends in
family A it stays and adopt says so: it is what opens the root with no one
typing. With `BS1_LUKS=no` it stays too, and adopt names it. An ESP not
mounted at `/boot` would hide it, so there family own and `--luks-off` stop,
changing nothing, and family A says it may be there.

**The risk is a unit-name collision.** gpt-auto opens the root LUKS
itself as `systemd-cryptsetup@root.service`. Family B's
`rd.luks.uuid=`/`rd.luks.key=UUID=` make cryptsetup-generator write a
second unit (`systemd-cryptsetup@luks-UUID.service`) for the same device;
`rd.luks.name=UUID=root` would give the same unit name as gpt-auto's, and
generators skip or refuse a duplicate unit file (bs1-luks:644-649 relies
on "the generator opens only volumes named", the opposite of gpt-auto).
Family U uses **one form, `rd.luks.uuid=` with `rd.luks.key=UUID=` and
`rd.luks.options=UUID=`**, as family B. (*Superseded, 2026-12-13, read in
V1's image:* `kde-linux-mount-generator` mounts the top level
(`sysroot-system.mount`) from `/dev/gpt-auto-root`, and
`90-image-dissect.rules` links that to an unlocked crypt mapping only when
its `DM_NAME` is `root`; the uuid form's mapping is `luks-UUID`, so the top
level would never mount. bs1-luks's default is now the fallback below,
`root=/dev/mapper/root rd.luks.name=UUID=root`; `BS1_LUKS_U_FORM=uuid` is
kept for the unit tests.) The first *check* in K10's
rehearsal, on the guest before the A100: exactly one cryptsetup unit runs
for the root, and the journal shows it took the drive key. If gpt-auto's
unit wins and ignores the key, the fallback is `root=/dev/mapper/root`
plus `rd.luks.name=UUID=root` (gpt-auto then leaves the root alone), with
a *check* that `kde-linux-mount-generator` still finds the top level
without gpt-auto's root. Also *check* the initrd has `usb-storage`/`uas` (the `block` hook) and the drive's
filesystem module (XFS on mybig512; ext4 on `bs1-a100`, the A100's drive
since 2026-12-13; there is no `autodetect` hook, so `filesystems` should
carry them all). If either fails, the A100 run is
family A (attended, front-loaded, [[front-load-manual-tests]]).

### The run

1. **Preflight:** `bs1-common`'s `is_kdelinux`; the root-x86-64 partition
   on the serial's disk; `SUPPORTED`; a new `bs1-sysupdate` (shared with
   GNOME OS, modelled on `bs1-abroot`) refuses a running sysupdate job,
   a half version, a booted version that isn't the newest, or a booted
   UKI still carrying a counter (not yet blessed), and warns when
   `LoaderEntryDefault` is set (it is not restored).
2. **Updates held:** `UPDATERS` (bs1-common:180) gains
   `kde-linux-sysupdated.socket`, `kde-linux-sysupdated.service`,
   `systemd-sysupdate.service` and `.timer`, `systemd-sysupdate-reboot`
   (*check* the exact unit names on K1); Discover's notifier is the user's
   to leave alone. No timer is enabled by default, so only a manual update
   can move it.
3. **Adopt with no package manager:** `bs1-adopt`'s `pkg_install`
   (160-190) stops on KDE Linux as on ostree; every tool must be in the
   image (efibootmgr *check*; `bs1-efi` already makes entries through
   efivarfs alone). `/etc` is writable through the overlay, so the sleep
   drop-in, host name and sshd drop-in work.
4. **Baseline:** `kdelinux.txt`: per version the UKI name, counter and
   SHA-256, the image file's size and SHA-256, the mstack present;
   `loader.conf`; `LoaderEntryDefault`/`Selected`/`ConfigTimeout`;
   `/proc/cmdline`; IMAGE_VERSION; `btrfs subvolume list -p /system`;
   `btrfs qgroup show` presence.
5. **Dump, backup, to the stick, restore, boot:** as today, through
   `backup_sources` (`/system` and the ESP). Size: one image (~8 GB, two
   after an update) plus the user's files.
6. **Verify:** the manifest with `KDELINUX_KEPT` (UKIs with the counter
   stripped, image files, systemd-boot, the addon), the paths mapped as
   in HoltTest1 (the booted mstack's `rw/data` judged as `etc/`,
   `@system/boot` as the ESP), `random-seed` presence only,
   `etc/machine-id` byte-identical (nothing remakes it); the other
   versions' `/etc` layers, `@system/etc` and `@system/.etc.*` held and
   with their mode, owner and mtime (`KDELINUX_STRICT`); the booted
   version equal to the baseline; every
   subvolume back with its read-only flag; `UNLOCK=drive` with family U.
7. **The older version** (only if the A100 has two, after one `updatectl
   update` before the backup): `bootctl set-oneshot`, reboot, check, then
   the default again.

`bs1-qemu.py` gets the A/B arm (the oneshot boot) and runs on
`kdelinux-luks` with `--luks-typed` and family U before the A100.

### The A100 runbook

Checked against `backshot1/backshot1`, `kdelinux-bootstrap.sh`, `steps.sh`
and README.md ("Putting a bootstrap on the drive", "Network repository")
on 2026-12-13; run 2026-12-14, PASS, with the changes "What K11 found"
lists (V1 alone on the stick, V2 from a URL, the first boot untyped). The A100 replaces whatever it runs: the
bootstrap ERASES `S7XMNF0Y787118`. Ask the user first. From the
controller, in `testvm/realworld` of the branch's checkout:

**0. Before.** The controller has `~/.ssh/backshot1` (`id_ed25519`,
`known_hosts`, the fixed host key) and `rest-password` (a100.conf's
`BACKUP_REPO` is Bigfoot's REST server: `stage` stops without it);
TOOLS_DIR's `bko-holt` and `rustic-bko` are x86-64. Secure Boot is off on
the A100 (the bootstrap refuses it on; family U's addon is unsigned). The
pinned set on the controller, from Chopin (6 files, 15,354 MiB):

    SET=~/backotter-work/kdelinux-set; mkdir -p $SET
    for f in SHA256SUMS SHA256SUMS.gpg kde-linux_202611240254_root-x86-64.erofs kde-linux_202611270255.efi \
             kde-linux_202611270255_root-x86-64.erofs kde-linux_202611270255_root-x86-64.caibx; do
        scp m@chopin.local:/bkoscratch/rebuild-inputs/kdelinux/sysupdate/$f $SET/; done

**1. The stick, and the drive by hand.** Boot the A100's own rescue stick
(`backshot1/backshot1 --on a100 to-stick` from a system adopted on
`bs1-a100`, else F12 at the A100), then:

    backshot1/backshot1 --on a100 find-rescue        # RESCUE=ADDRESS
    K=~/.ssh/backshot1 M=/mnt/bs1-backup B=/mnt/bs1-backup/backshot1 S=/mnt/bs1-backup/iso/kdelinux/sysupdate
    rescue() { ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
        -o UserKnownHostsFile=$K/known_hosts backotter@ADDRESS "$@"; }
    put() { rescue "sudo sh -c 'umask 077; cat >$2'" <"$1"; }
    rescue "lsblk -dno NAME,SERIAL"                 # S7XMNF0Y787118 is there
    rescue "findmnt -S LABEL=bs1-a100"              # mounted elsewhere already? then M is there
    rescue "sudo sh -c 'mkdir -p $M; mount -t ext4 LABEL=bs1-a100 $M && mkdir -p $B/kdelinux $S && mkdir -p -m 700 $B/keys'"
    rescue "df -BM --output=avail $M"               # room: at least 15,400M for the set, more for the runs' records
    put kdelinux-bootstrap.sh $B/kdelinux/kdelinux-bootstrap.sh
    for f in install.sh pins.sh steps.sh; do put ../kdelinux/$f $B/kdelinux/$f; done
    for f in $SET/*; do put $f $S/${f##*/}; done
    put $K/id_ed25519.pub $B/keys/authorized_keys
    put $K/ssh_host_ed25519_key $B/keys/ssh_host_ed25519_key
    put $K/ssh_host_ed25519_key.pub $B/keys/ssh_host_ed25519_key.pub
    rescue "sudo test -s $B/keys/disk-passphrase && echo there"

`keys/disk-passphrase` is the A100's (printable ASCII, no final newline;
the first boot reads it from here, below); if it isn't there, `put` it from a file,
never an argument. Short of room: the drive needs V1's erofs and the sums
alone (7,558 MiB), and V2 comes from a URL in step 4 instead (served from
the controller: `python3 -m http.server --directory $SET PORT`).

**2. The install, on the stick**, with `--unlock-from bs1-a100`: the first
boot opens from the stick's partition 4, nothing typed. The option is
**untested on real hardware** (2026-12-14: unit tests only; the A100's
untyped first boot was the hand-made script of "What K11 found", which it
replaces). (ERASES the disk; ends
`BKO-KDELINUX-INSTALL-OK`; its log `/var/log/bko-kdelinux-bootstrap.log`
on the stick):

    rescue "sudo -n bash -c 'cd / && bash $B/kdelinux/kdelinux-bootstrap.sh --luks --unlock-from bs1-a100 S7XMNF0Y787118 $S $B/keys a100'"
    backshot1/backshot1 --on a100 reboot             # the stick stays in: its partition 4 is the drive

**3. V1's first boot, nothing typed**: the stick stays in, and the key comes
from it (without it, or if it isn't found in 30 s, Plymouth asks). Each boot
that fails here uses one of V1's 3 tries ("What K11 found"). *The typed way
instead:* step 2 without `--unlock-from bs1-a100`; then at the A100 the
passphrase at Plymouth, **within about 2 minutes** (after that: emergency
mode, root locked) and on the **US layout**, so somebody must be at the
keyboard before the reboot (it failed twice on the A100). Either way, then:

    backshot1/backshot1 --on a100 wait-host          # a100, KDE Linux, BootCurrent
    host() { ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
        -o UserKnownHostsFile=$K/known_hosts root@a100.local "$@"; }
    st() { host bash -s -- "$@" <../kdelinux/steps.sh; }
    st first-boot --keep-target --by kdelinux-bootstrap 202611240254
    st user-files 202611240254
    st transfers
    backshot1/backshot1 --on a100 stage TOOLS_DIR
    backshot1/backshot1 --on a100 adopt              # "U: the addon's command line: ...", "removed .../bs1-firstboot.addon.efi", "done"

**4. Nothing typed from here on.** Each reboot below: nobody at the
keyboard; `wait-host` must come back (else it is at Plymouth's prompt:
the drive didn't open it; stop and look), and `unlock` must say
`UNLOCK=drive` (this
boot's journal: the drive's key opened the root; on V2 it also shows the
record reached V2's `/etc`).

    hreboot() { host 'umount /mnt/bs1-backup 2>/dev/null; systemctl reboot'; }
    hreboot; backshot1/backshot1 --on a100 wait-host; backshot1/backshot1 --on a100 unlock
    st update /mnt/bs1-backup/iso/kdelinux/sysupdate # V2 (unlock left the drive mounted)
    hreboot; backshot1/backshot1 --on a100 wait-host; backshot1/backshot1 --on a100 unlock    # V2
    st version 202611270255; st user-files 202611270255
    host ls /boot/EFI/Linux                         # V2's UKI with no +N: blessed (~30 s after login)
    st oneshot 202611240254
    hreboot; backshot1/backshot1 --on a100 wait-host; backshot1/backshot1 --on a100 unlock    # V1, once
    st user-files 202611240254
    hreboot; backshot1/backshot1 --on a100 wait-host; backshot1/backshot1 --on a100 unlock    # V2 again

**5. BackShot1** (README.md's run; the repository on Bigfoot's REST
server):

    backshot1/backshot1 --on a100 preflight          # UNLOCK=drive
    backshot1/backshot1 --on a100 phase1 --detach    # RUN=...; saves the run's record on the controller
    backshot1/backshot1 --on a100 to-stick
    backshot1/backshot1 --on a100 plan RUN
    backshot1/backshot1 --on a100 phase2 RUN         # WIPES S7XMNF0Y787118, restores
    backshot1/backshot1 --on a100 reboot
    backshot1/backshot1 --on a100 wait-host          # nothing typed: the ESP came back with the addon
    backshot1/backshot1 --on a100 verify RUN         # RESULT PASS
    host 'umount /mnt/bs1-backup 2>/dev/null; bootctl set-oneshot kde-linux_202611240254.efi && systemctl reboot'
    backshot1/backshot1 --on a100 wait-host; backshot1/backshot1 --on a100 check-boot RUN    # BOOT: other: PASS
    hreboot; backshot1/backshot1 --on a100 wait-host; backshot1/backshot1 --on a100 check-boot RUN    # BOOT: default: PASS

## Shared lines (with the other new-distro sessions)

- **GNOME OS** (docs/design/gnome-os.md, R11) builds the same pieces:
  `holt/src/sysupdate.rs` (transfers, versions, UKIs by `read_uki`, boot
  counters with `.efi` support in `bls_counter`,
  `load/transactional.rs:237-253`, which strips only `.conf`, so
  `kde-linux_V+3.efi` parses as no counter today; tests for `+3.efi`,
  `+2-0.efi` and `+0-3.efi`), the addon PE-section reader, the ESP-kept boot check, the
  `Linux.sysupdate` section, `K-uki` and `pm sysupdate`, `bs1-sysupdate`
  and the `UPDATERS` lines, the no-package-manager guard in bs1-adopt, the
  KEPT-with-rename UKI rule in bs1-manifest, the BackShot2 trait.
  Whichever session lands first builds them; the other rebases (Decision
  12). **Not shared:** GNOME OS's raw verity partitions (GN3) and TPM;
  KDE Linux's erofs files, etc-mstack, nested subvolumes, squota and
  family U.
- `osrel.rs` `SUPPORTED`: append, the second to land rebases;
  `redact.rs`, `classes.json`, the holttest1d README's 1Obscure row,
  `check-manifests.py`'s count and `plan.py`'s source count: one session
  at a time, re-read first.

## Pieces to build (ordered, est.)

| # | Piece | Effort |
|---|---|---|
| K0 | **Now, the user's OK first:** mirror the older build's `sysupdate/v2/` set (`kde-linux_202611240254.efi`, `_root-x86-64.erofs`, `.erofs.caibx`, `SHA256SUMS`, `.gpg`; ~8.2 GB) into `chopin:/bkoscratch/rebuild-inputs/kdelinux/` before it ages out (2026-11-28, when a newer daily pushes it past the 4 newest, unless protected), and V2's sysupdate set (202611270255, ~8.2 GB) beside the ISO already there. The set is install.sh's input (no ISO needed for V1). Pin every SHA-256: the `.efi` and `.erofs` are checked against the signed `SHA256SUMS`; the `.erofs.caibx` is deliberately left out of it upstream ([src] `upload-to-storage.sh:40`, `build.sh:238-240`), so its hash is pinned by us only | 0.1 d (~1 h download) |
| K1 | `testvm/kdelinux/install.sh`, `make-kdelinux.sh` (the stick image in QEMU), the first boot, sshd, tester, the console addon, the second version from the mirror, both versions booted; `rebuild-one.sh`; a copy on a second host. One GUI install by hand, diffed against install.sh's. Settle every *check* (plasmalogin and the bless when headless, the ESP automount, a missing image file's failure mode, the stick's `--root` tools, root key login, plasma-setup's gate, ukify and global addons, nested subvolumes in a backup, `user.overlay.*`, dedup between versions, the read-only image files, room, unit names). Write "What K1 found" here. Done when it boots alone into both versions on two hosts, SSH works, and `vm-update --try` is ok | 1.5 d |
| K2 | dump (High subagent): the `SUPPORTED` row and test; `sysupdate.rs` (shared) and its `kdelinux` part; the addon PE-section reader; the ESP automount stat and warning; erofs views and loop aliases; `backup_sources` replacing the generic entries (and its test); `prebuilt` in UKI keyed on sysupdate; the refusals; `redact.rs`; a scenario fake tree (autofs `/boot` included); unit tests | 1.25 d |
| K3 | load (High): the squota-aware `btrfs_quota` (and its test), nested subvolumes in order, the layout-driven mount tree, the fixed `@system/etc/machine-id` marker and status, `kdelinux_boot` (note, check script, NVRAM, log, tail), `bls_counter` for `.efi` (tests), LUKS without crypttab, the `LoaderEntryDefault` note, the v1 plan problems; tests | 1.5 d |
| K4 | Guest tools: vm-mount's mode and vm-chroot's composed view, `Linux.sysupdate`, pkgset/fingerprint, `K-uki` with `KERNELS_MAX["K-uki"]`, compare.py's tree; tests. **Built 2026-12-03**: "What K4 found" | 0.75 d |
| K5 | `kdelinux-luks`: install.sh `--luks`, the typed passphrase (`console-passphrase`, through the console addon with Plymouth off, or QMP keys: *check*). **Built 2026-12-03**: "What K5 found" | 0.5 d |
| K6 | SticTest1 `kdelinux`, both archivers, two hosts, 0 FAIL | 0.4 d |
| K7 | HoltTest1 1Obscure: both guests, the two-version boot by oneshot, judge.py's path mapping and `KDELINUX_KEPT`, `ram-sizes.tsv`; runs on two hosts. **Run 2026-12-12, PASS on Chopin and Cinqcent**: "What K7 found" | 0.75 d |
| K8 | Golden plans and the corpus test; Test2 registration in the batched pass. **Done 2026-12-12** (`kdelinux`): "What K8 did" | 0.4 d |
| K9 | Docs: holt/README.md, layload.md (the KDE Linux boot stage, squota), HoltTest1's row, SticTest1's README, BackShot1's README section, memory | 0.15 d |
| K10 | BackShot1 plumbing: `is_kdelinux`, `bs1-sysupdate` (shared), the adopt guard, the manifest rules, family U in bs1-luks, bs1-adopt and bs1-verify, `kdelinux-bootstrap.sh` and `-qemu.sh`, bs1-qemu.py's oneshot arm; family U's one-cryptsetup-unit check first, before family U is built out; rehearsals PASS on `kdelinux-luks` | 1.25 d |
| K11 | BackShot1 on the A100: install from the stick, adopt (family U), backup, restore, verify, the older version's boot | 0.75 d (+~15 min of the user's time) |
| | *≈ 9.3 d in all; ≈ 8.55 d if GNOME OS builds the shared pieces first; ≈ 7.3 d without K10-K11* | |

K2 and K3 can start beside K1 from the facts above; their golden plans
(K8) wait for K1's dump. Each piece is committed on main when its tests
pass and the user says to; nothing is pushed until the user says so.
Source-code changes go to High-effort subagents
([[effort-max-when-it-pays]]).

**Costs** (est.): K0 two 8 GB downloads at 2-5 MB/s (~1 h each);
K1 ~1 h of build on one host with `--reserve 24 4`, then ~18 GB of qcow2
per caching host; K6 and K7 about 2 h of queue per host on `/bkoscratch`.

## Risks

- **Alpha churn.** Three layouts so far (RootFSv1-v3, v3 since
  2026-08-09, [src] e41e0676) plus etc-mstack (2026-11-16, [src]
  bad1b621, eleven days ago). A BuildStream base may replace the Arch one.
  Verity is discussed, not committed:
  https://community.kde.org/KDE_Linux/Verity is a 2025 design discussion
  of dm-verity vs fs-verity (last edited 2025-06-05), not a plan; the
  wiki's https://community.kde.org/KDE_Linux page itself is now a stub
  pointing at invent (gnome-os.md:121-122 cites the Verity page as "KDE
  Linux plans verity"). Each
  change means a new detection arm or refusal, a guest rebuild and a new
  golden plan. The marker-based refusal keeps a changed system from being
  loaded by guess; it can't keep the guests current.
- **Four-day builds.** A rebuild from the mirror is reproducible; a
  `vm-update` always takes today's daily, and upstream changes can break
  updating: on 2026-10-29 the S3 storage move broke delta updates for
  installs from before 26 October ("Protocol Error"; the doc's workaround
  stops `kde-linux-sysupdated.socket`, then `updatectl vacuum && updatectl
  update`, [doc updates]). `Linux.sysupdate` treats a failed update as a
  step failure with the journal of `kde-linux-sysupdated`, and may retry
  once with the socket stopped (full download), the doc's own workaround.
- **Size.** 8 GB per version, up to 32 GB with four. Backups, the guest
  and HoltTest1 are big; runs go to `/bkoscratch`. If rustic dedups little
  between versions, every BackShot1 backup after an update grows by 8 GB.
- **Headless bless.** A boot is blessed once the display manager is up,
  no session needed; the risk is only that plasmalogin doesn't start on a
  headless guest. K1 checks it; if it doesn't, the guests get a bless
  step that real machines don't.
- **Family U is unproven.** It rests on exactly one cryptsetup unit (not
  gpt-auto's `systemd-cryptsetup@root.service` beside a second
  generator-made one) opening the root with the drive key, and on the
  initrd carrying USB storage and XFS. If not, the A100 run is attended.
- **Our installer, not Calamares.** install.sh can drift from `subvol`
  and `shellprocess@uki`. The K1 diff against one GUI install, and a
  re-read of `subvol/main.py` at each rebuild, limit it.
- **Trust in the image.** The GPG key is checked only against itself
  (open question 3). The pinned SHA-256 at least makes every rebuild use
  the same bytes.
- **Live backups during an update.** sysupdate writes an 8 GB file then a
  UKI; a backup between the two holds a half version. Dump records it,
  load refuses it when it is the booted one, and bs1-sysupdate refuses to
  start. HoltTest1 backs up offline.

## Out of scope

- `testing-buildstream`, RootFSv1/v2 layouts, systemd-homed homes,
  Secure Boot (unsupported upstream), ARM.
- TPM2-sealed LUKS (none by default); a dual-boot disk (unsupported
  upstream, "at your own risk").
- Re-fetching image files at restore instead of backing them up (Decision
  5).
- sysexts, distrobox/toolbx containers, Homebrew, Nix and Flatpaks beyond
  what a file backup keeps (their files, xattrs and subuid owners are kept
  like any).
- `--new-uuids` and `--fit-largest` on KDE Linux (v1).

## Decisions for the user

**Approved by the user 2026-11-27: every recommendation as written. No milestone (K0 included) starts until the user says to proceed.**

1. **What is supported:** `kde-linux` `*`, the `testing` edition with
   RootFSv3 and etc-mstack only, refusing every other layout by marker
   (recommended: the only edition offered, and the refusal keeps churn
   safe); or wait for Beta (nothing now; the layout may still move); or
   `testing-buildstream` too (+1 d, a second guest, an experimental base).
2. **Inputs, now:** mirror the 202611240254 and 202611270255 sysupdate
   sets (install.sh's input; no older ISO needed) into rebuild-inputs on
   Chopin today, ~16 GB, so the guest has two pinned versions
   (recommended: the older one leaves the 4 newest upstream tomorrow); or build from 202611270255 alone and
   take the second version from whatever daily upstream has when K1 runs
   (no reproducible rebuild of the two-version guest).
3. **How the guests are built:** `install.sh` replaying Calamares' steps,
   run from the rescue stick image in QEMU, the same script that installs
   the A100 (recommended: scriptable, rebuildable, rehearses BackShot1;
   one GUI install diffs it); or Calamares' GUI driven by QMP keys and
   screenshots (brittle, +0.5 d); or one GUI install kept as a pinned
   image (not rebuildable).
4. **The backup tree:** the btrfs top level at `/` plus the ESP at
   `/@system/boot`, read raw (recommended: one real mount already holds
   everything; nothing read through overlay or erofs); or one source per
   subvolume (closer to today's code, but ~10 entries that change with
   every user and update).
5. **The image files:** all kept byte for byte (recommended: upstream
   deletes them after four days, so nothing else can restore them, and
   rollback keeps working); or only the booted version (smaller, the
   restored menu loses its rollback entries, and the plan must drop their
   UKIs too).
6. **Snapper's home snapshots:** kept as read-only snapshots through the
   existing snapshot sharing (recommended: as CachyOS and Tumbleweed);
   or left out (smaller; the user's snapshot history is lost).
7. **Guests:** `kdelinux` plus `kdelinux-luks` (recommended: the
   encryption box is the installer's one choice and the A100's layout);
   or `kdelinux` alone (-0.5 d).
8. **Versions kept on the guest:** `InstancesMax=2` by an
   `/etc/sysupdate.d` override (recommended: keeps the guest near 18 GB
   through updates); or upstream's 4 (faithful, up to ~34 GB).
9. **HoltTest1's group:** **1Obscure** (recommended: beside vanilla3 and
   aeon, and GNOME OS's recommendation); or a new **1Sysupdate** with
   GNOME OS's guests.
10. **BackShot1 on the A100:** yes, installed remotely from the rescue
    stick by `kdelinux-bootstrap.sh`, LUKS on, after the QEMU rehearsal
    (recommended: no console work but Secure Boot and the stick, and the
    same script as the guests); or installed by hand with Calamares and
    sshd enabled at the console (~20 min of the user's time, the real
    installer); or not now (-2 d).
11. **Drive unlock:** a new **family U**, family B's `rd.luks.uuid=`/
    `rd.luks.key=`/`rd.luks.options=` arguments in a global UKI addon
    (recommended: survives updates and the restore, holds no secret;
    proven first by a one-cryptsetup-unit check, with `root=/dev/mapper/root`
    plus `rd.luks.name=` as the named fallback); or per-UKI addons in `.extra.d` (lost at
    each update's new UKI); or attended, family A (the passphrase typed
    at each boot, US keys on a French keyboard).
12. **Shared code with GNOME OS:** build `sysupdate.rs` and the other
    shared pieces once, whichever session lands first (recommended: one
    UKI and boot-counter model); or each its own (faster to start, two
    copies to keep in step).

## Open questions

1. **Headless bless:** the bless needs only `display-manager.service`
   (plasmalogin) up, not a session; does plasmalogin start on a headless
   guest under `multi-user.target`, and if not, is blessing by hand in the
   guests honest enough? (K1)
2. **Root over SSH:** does a key login work for the locked root under
   Arch's `UsePAM yes`, or must install.sh unlock root with a generated
   password? (K1)
3. **The signing key:** where can `15AB3EE6...53CA` be checked other than
   in the image it signs? Tried: keys.openpgp.org has no key for it ("No
   key found", HTTP 404); the repository has no copy (the keyring is built
   from the CI-only `.secure_files/gpg.public.key`, [src]
   `mkosi.finalize.d/40-core.sh.chroot:11-18`); the install doc verifies
   by `SHA256SUMS` from https://kde-linux-images.s3.kde.org/ only, with no
   GPG step. Unchecked: a KDE web page, or asking the KDE sysadmin team.
   Until then the pinned SHA-256s are our only anchor.
4. **ukify and the addon stub:** are `ukify` and `addonx64.efi.stub` in
   the image? If not, the addons are built on Chopin (Debian's
   `systemd-ukify` and `systemd-boot-efi`) and copied, or the stick gets
   them (not in `REQUIRED_COMMANDS`, `stick/slim-base-layer.sh:74`).
5. **A new machine's `LoaderSystemToken`:** should the restore run
   `bootctl random-seed` (from the stick, against the restored ESP) so a
   restored machine doesn't share the source's seed with no token? (K3)
6. **plasma-setup on a restore:** the marker
   `/var/lib/kde-linux/installed-with-plasma-setup` comes back with
   `/var`; *check* that plasma-setup doesn't run again on the restored
   system when a user already exists.
7. **Secure Boot on the A100:** its state today is unrecorded here; if it
   is on, the user turns it off once before K11 (and back on for later
   runs that want it).
8. **Delta updates:** does `kde-linux-sysupdated` work inside the guest,
   or does every vm-update download the full 8 GB? (The 2026-10-29 notice
   shows the delta path is the fragile one: its workaround is a full
   download with the socket stopped.)
9. **`LoaderEntryDefault` on a restore:** v1 notes it and warns. Should
   load write it back through efivarfs from the stick, under the same
   `--no-nvram` gate as the boot entries, so a machine with a pinned
   default boots it after the restore? (K3)

## What K1 found

Measured 2026-11-27/28 (the builds and the Calamares diff) and 2026-12-02 (the
checks below), on the `kdelinux` guest: V1 202611240254, V2 202611270255, plus
V3 202612010254 taken live from upstream on a throwaway overlay. bko-holt was
main at e265de2d, built on Chopin. The guest is
`m@chopin.local:~/backotter-work/vms/kdelinux` (qcow2 SHA-256 `eaddf9ae...`),
copies of the same SHA-256 on Cinqcent and Cage.

**Blocking, fixed 2026-12-02: `/usr` is not a loop mount** (disproved K2). The kernel has
`CONFIG_EROFS_FS_BACKED_BY_FILE=y` and the generator's `sysusr-usr.mount` has
no `loop` option, so erofs mounts the file directly: no loop device at all
(`losetup -a` empty, `/sys/block` has only sr0, vda and zram0).
`/proc/self/mountinfo`:
`44 40 0:37 /usr /usr ro,relatime shared:3 - erofs /sysroot/system/kde-linux_202611270255.erofs ro,user_xattr,...`.
So K2's `bko-holt dump` exited 3 on both V1 and V2: "this is KDE Linux, but /usr
(/sysroot/system/kde-linux_V.erofs) is not a loop device with a backing file".
The source is the initrd's path: `/sysroot` has to come off to name the file
on the running system (which has no `/sysroot` at all). The earlier sections are
corrected. With the same file bound over `/usr` from a real loop
device, dump exited 0 in 2.6 s, everything in the list below held, and the
only wrong lines were the two warnings about the erofs underneath, which had
the same cause (`loop_holder`/`erofs_view` knew a loop device only).

**The fix** (`report::image_file`, `image_holder`, `erofs_view`): an erofs
mount with no block device (device number 0:N) reads the file its source
names, as given, else with a leading `/sysroot` component taken off. The
source is only a string, so the path counts only when it is absolute, no
component is `.`, `..` or a symlink, and it names a regular file with the
erofs magic; KDE Linux's must still be the booted version's image in the btrfs
top level, and an erofs whose file is not found, or not on a backed-up
filesystem, is warned about as before. It is not proven to be the very file
the kernel mounted (a file swapped at that path since would pass; nothing
reads its bytes from `/usr`). Loop devices and dm-verity go as before. The
unmodified dump was then run in the guest (Cage, an overlay of the same
SHA-256, systemd 262.1): V2, V1 by `set-oneshot`, and V2 again, each exit 0,
`usr_backing_file` `/system/kde-linux_V.erofs` of the booted version, no
warning, no refusal, no half version, the two backup sources. With V2's UKI
renamed `+2-0` and addons in both `V2.efi.extra.d` and `V2+2-0.efi.extra.d`,
dump records the first and its `bko.extra=bare` only, and the counted boot's
`/proc/cmdline` had `bko.extra=bare` only. From the rescue stick, load's plan
of the V2, V1 and counted-V2 dumps exits 0; V2's is the loop stand-in's line
for line but for its name and date, and the counted one adds the note that
the booted UKI is still counted. Nothing was written (no restore before K7).
"Refused", "stand-in" and "dump looks at the counted name first" below are
the state before this fix.

| *check* | Settled |
|---|---|
| Boots alone into both versions | Yes, three hosts: Chopin (the build: V1, V2, V1 by `set-oneshot`, V2, and the fallback loader with fresh UEFI variables), Cinqcent (V2, V1) and Cage (V2, V1 by `set-oneshot`, V2). Each `running`, no failed unit, SSH as root by key, `/etc/bko-version` its own version's |
| In-guest dump | Refused (above). With the loop stand-in: the tree is `/` from `/system` and `/@system/boot` from `/boot`, no `@system` source; both images, UKIs (SHA-256 as pinned), addon, mstacks, `.etc.<epoch>` and origin file; `generator: prebuilt`; no refusal, no half version |
| The marker | `@system/etc/machine-id` is a regular file, mode 0444, 33 bytes, equal to the running `/etc/machine-id` in V1, V2 and V3; Calamares' own install has it too. `restored_marker_present` true. On a disk load had formatted and mounted, status says "restore not done" and boot refuses by naming it |
| Load's mount stage (`ESP_INSIDE_TOP`) | From the rescue stick onto a blank disk, `load --through mount --commit` of the stand-in dump: top level at the target, ESP at `@system/boot`, quota mode `squota`, GPT as the source's. The V2 mstack, `.etc.<epoch>` and the home snapshot are left for the restore to make as shared snapshots. A restore has not been run (K7) |
| `EXTRA_D_BOTH_NAMES` | systemd-stub 262.1 reads **only the counter-less** directory. With addons in `V.efi.extra.d`, `V+2-0.efi.extra.d` and `V+1-1.efi.extra.d` and the UKI counted, the command line got only the first's; with only the two counted directories, none. Dump looks at the counted name first, so it reported the unread one if both existed. Fixed: the counter-less one only, and `EXTRA_D_BOTH_NAMES` is gone |
| `READ_ONLY_BY_MODE` | A mode: sysupdate's image and `.caibx` are 0444, no immutable attribute, no btrfs `ro` property. The installer's own image is 0644 and has no `.caibx`, so sysupdate lists V1 as "incomplete" |
| `AUTOMOUNT_POINTS`, ESP | `boot.automount` from gpt-auto, `TimeoutIdleSec=120`. With `/boot` unmounted (only autofs), dump's stat mounted it again |
| `KDE_VARIANTS` | `VARIANT_ID=testing` in V1, V2, V3 |
| `GPT_AUTO_LUKS_NAME` | Not settled on K1, which had no LUKS guest; `root` ("What K5 found") |
| `HOMED_MAPPER_PREFIX`, homed | systemd-homed is enabled and active, `homectl list` says "No home areas", and plasma-setup's `plasma-setup-auth-helper` calls `useradd` and `usermod`; no homed string in it. The mapper name itself is untested (no homed home exists) |
| Headless bless | Works with no session and `multi-user.target` the default, and only when it is needed: the counter in the UKI's name starts `systemd-bless-boot`, which requires `display-manager.service`, so plasmalogin starts on a counted boot (V2's first, V3's first) and not on a blessed one. The counter goes at that boot, about 10 s in. No by-hand bless |
| Hidden menu | After a blessed boot's clean shutdown the next boot shows no menu; the boots after that show it for 7 s again. `kde-linux-bootloader-visibility` deletes `LoaderConfigTimeout` early in every boot, so dump, run in the booted system, never sees it |
| A missing image file | Emergency mode in the initrd: "Cannot open access to console, the root account is locked", "Press Enter to continue". Not a reboot |
| ukify, addons, efibootmgr | All in the image (`ukify`, `addonx64.efi.stub`, `efibootmgr`, `mokutil`), so open question 4 is closed. Unsigned global and per-UKI addons load with Secure Boot off. The shim is `/usr/share/shim/shimx64.efi`. bootctl also makes "Fallback Linux Boot Manager" (`systemd-boot-fallbackx64.efi`, a file that isn't on the ESP) |
| Root over SSH | A key login works with root locked (`passwd -S`: L; `UsePAM yes`, `prohibit-password`). `sshd` stays off by preset, so install.sh enables it. Open question 2 closed |
| plasma-setup's gate | Runs only if `/etc/plasma-setup-done` is absent and `installed-with-plasma-setup` is present (and not `rd.live.image`). Both files come back with the tree, so it does not run again on a restore (from the units; not tried). Open question 6 |
| The stick's tools | Its systemd takes the image's sysusers, presets and tmpfiles with exit 0; the tmpfiles ACL lines for `adm`/`wheel` fail to parse on the stick, so install.sh runs the three in the chroot. The stick has no systemd-nspawn (install.sh makes the directories). Its btrfs-progs has `--simple`, its kernel erofs |
| Calamares GUI diff | Done 2026-11-27: one "Erase disk" install by hand, listed and diffed, 187,876 lines, 18 differ: disk serials and device names, qgroup rounding, `adjtime`, `machine-id`, `random-seed`, and the image's `m` (nocompress) attribute, which install.sh's copy has and Calamares' has not. (sysupdate's own image has `C`, nocow) |
| Subvolumes | Also `@system/srv`, `var/lib/portables`, `var/lib/machines`, `var/tmp` (from tmpfiles) and `@system/home/USER/.snapshots`. Each nested subvolume has its own `st_dev`; a rustic-bko and a restic-bko backup of the tops went into all of them and restored `etc.mstack.v`, `@system/etc` and `@system/home` with 0 missing and 0 different (no one-file-system flag) |
| Overlay marks | Only `user.overlay.origin` and `user.overlay.impure` in the uppers, kept by both. The char 0:0 file seen is in `rw/work/index`, part of the trees compared. No real whiteout or opaque directory in this guest: K6's synthetic one covers those |
| Dedup between dailies | V2 after V1 adds, rustic-bko: 1.4 GiB, 954 MiB stored; restic-bko (dry run): 1.38 GiB, 0.99 GiB stored; the first is 7.4 GiB, ~6 GiB stored |
| Hashing an image at dump | 24 s for 7.9 GB. Left to the manifest as designed |
| Room | 18 GiB used on the 60 GiB btrfs, 483 MiB on the ESP, 19.9 GB of qcow2 |
| Unit names | `kde-linux-sysupdated.socket` (enabled) and `.service`, `systemd-sysupdated.service`, `systemd-sysupdate-update.service`/`.timer`, `systemd-sysupdate-reboot.service`/`.timer` (all disabled; `systemd-sysupdate.service`/`.timer` are aliases), `kde-linux-etc-mstack-prepare.socket` and the `systemd-sysupdate-notify-*.socket`s (enabled). No timer is listed |
| Delta updates | Work in the guest: `updatectl update` from upstream, V2 to V3, 12 min 44 s, 6.32 GB received for 8.29 GB written (24% saved, one image as the seed). Open question 8 closed |
| `DEFAULT_HOSTNAME` | `"$-????"`. With no `/etc/hostname` the V1 boot kept the initrd's `archlinux` as its transient name, so no `kde-linux-a1b2` name was seen |

**Sysupdate leftovers** (for K4, and K7's judge). With `InstancesMax=2` an
update deletes the oldest image and UKI *before* it downloads, so the guest is
down to one version for the ~13 minutes; meanwhile the top level holds
`.sysupdate.partial.kde-linux_V.erofs` and
`.sysupdate.pending.kde-linux_V.erofs.caibx`. Before the reboot the new version
has an image and a `+2-0` UKI but no `etc_V.mstack` yet (the first boot makes
it, from the origin file). The removed version leaves `etc_V1.mstack` and
`EFI/Linux/kde-linux_V1.efi.extra.d` behind for good. Dump takes the two
finished states with no half version and no refusal (stand-in again).

**`vm-update --try`: ok** (2026-12-03, with K4's `Linux.sysupdate`, on Chopin
on an overlay; "What K4 found"), K1's last open item but the LUKS mapper name,
which is K5's. The partial state above was not dumped.

## What K4 found

Built and run 2026-12-03 on Chopin, on overlays of a copy of the guest with
the base's SHA-256 (`eaddf9ae...`, the same after the runs); the logs are in
`chopin:/bkoscratch/kdl-k4/run2`. Upstream's newest was 202612030254.

- **`vm-update --try kdelinux`: ok** (`try-out/`), 23 min: 202612030254 beside
  202611270255 (202611240254 deleted first), 1 step, Linux 7.2.11 to 7.3.6, the
  new version booted and its UKI blessed when first looked at, 8007 MiB
  of overlay, this host mounts it; would merge.
- **A download can fail in the delta proxy**, and sysupdate then refuses to go
  on: the first run (`try1-out/`) failed after 3 min ("Transferred a partial
  file" from `kde-linux-sysupdated`), and both retries with "Update is already
  acquired and partially installed. Vacuum it to try installing again". So
  `Linux.sysupdate` vacuums before each retry. Tried by hand by killing
  sysupdated in mid-download (`half.log`): the refusal, then `updatectl
  vacuum` deleted the two unfinished files only (the one version left stayed),
  and the next update began afresh. The section's own retry with the vacuum ran
  under stubs only: the second run needed none. `updatectl` waits for ever
  when sysupdated dies under it; vm-update's 3 h limit is what ends that.
- **`systemd-sysupdate list` names an unfinished version** (262.1): it is in
  `all`, the key is `current+pending`, and its own account says
  `"partial":true,"pending":true`. So in-guest.sh, pkgset.sh and check-after.sh
  count the finished ones only, and K-uki has a line for a cut-off update.
- **vm-mount and vm-chroot**, read-write and `--ro` (`mnt.log`; in the
  half-downloaded state, `half.log`): `/etc/passwd` and `sshd_config` as in the
  running system, `/usr` and `/system` read-only, a write to `/etc` in
  the composed version's upper (nothing under `--ro`), the command's exit status kept, no
  mount left. The guest booted afterwards, `running`, with the file written.
  The overlay options are the initrd's own. Its lower, `layer@0`, is a link to
  `/sysusr/usr/share/factory/etc`.
- **compare.py**, rustic-bko (`cmp/`): backup 146 s, 9559 MB stored, restore
  174 s, 10 subvolumes and 2 mstacks made, the restore boots `running` with no
  new failure. Different: 3 sockets missing and 1 directory's mtime (the
  mount point of the nested `.snapshots` in the home snapshot).
- The uppers' top also has `user.overlay.uuid` (the initrd mounts with
  `uuid=on`), the same in both versions, besides the two marks K1 lists.
- **K-uki's collectors** on the base and in the half-downloaded state gave what the
  judge expects; `.osrel` is read as plain text with grep.
- Not done here: the Test2 registration (K8), restic-bko's compare, and
  GNOME OS, whose partitions K-uki and `Linux.sysupdate` take in the unit tests only.

## What K5 found

Built and run 2026-12-03. The guest `kdelinux-luks` is one version,
202611270255 (V2 of the mirrored set), installed by `install.sh --luks` from
the rescue stick image (`rebuild-one.sh kdelinux-luks`, 5 min 19 s on Chopin,
its boot check `running`), 11.5 GB of qcow2, SHA-256 `e33d2856...`. It is in
`m@chopin.local` and `m@cinqcent.local:~/backotter-work/vms/kdelinux-luks`,
and booted alone on both by `vm_boot`: passphrase typed, SSH as root by key,
`running`, no failed unit. The logs are in `chopin:/bkoscratch/kdl-k5`
(`live-seen.txt`: what was read live and no other log kept). The builder boots it three times more: the first
boot by NVRAM, again, and by the fallback loader with fresh variables.

- **`GPT_AUTO_LUKS_NAME` is `root`**, so nothing in holt changes. gpt-auto
  opens the partition through `/dev/gpt-auto-root-luks` as
  `systemd-cryptsetup@root.service`; the device is `/dev/mapper/root`
  (dm UUID `CRYPT-LUKS2-<uuid>-root`), `/dev/gpt-auto-root` links to it, and
  there is no `/etc/crypttab`. The unit is stopped at the switch to the real
  root, so the running system lists no `systemd-cryptsetup@` unit. (K10's
  one-unit check is on the initrd's journal.)
- **Who asks for the passphrase.** The UKI says `splash
  plymouth.ignore-serial-consoles`, so with the console addon alone Plymouth
  asks on the screen ("Please enter passphrase for disk KDELinux (root)") and
  the serial console stays silent. Both ways work: with
  `plymouth.enable=0` in the global console addon, systemd asks on ttyS0
  ("Please enter passphrase for disk KDELinux (root): (press TAB for no
  echo)"), and without it, keys sent through QEMU's monitor (`sendkey`)
  unlock it. The guest takes the first: `install.sh --luks --guest` writes the
  addon so, and `console-passphrase` (lower-case hex, so any keymap types it)
  is what `vm_boot`, vm-update, compare.py and ht1.sh type at that prompt,
  which their patterns match as they are.
- **An unanswered prompt ends in emergency mode** (Plymouth's, keys sent only
  after 2 minutes: "You are in emergency mode", root locked, "Press Enter to
  continue"; the serial log was overwritten, its tail is kept in
  `live-seen.txt`), so the A100's attended runs need somebody at the keyboard then.
- **The header**: LUKS2, aes-xts-plain64, 512-bit key, sector 4096, AF and
  PBKDF argon2id (4 passes, 1 GiB, on the stick's 4 GiB), one key slot, no
  token, no label. The partition stays root-x86-64 `KDELinux`.
- **Dump** (bko-holt of 5fa67c49, unmodified, in the guest): exit 0, nothing
  on stderr, no warning, refusal or half version; `/` from `/system` on
  `/dev/mapper/root`, `/@system/boot` from `/dev/vda1`, `dm-0` a `crypt` named
  `root` on `vda2`, `crypttab` null.
- **Load from the rescue stick image**: the plan exits 0 with the LUKS note
  (opened as `root`). Beyond the plan, `--through mount --commit` onto a blank
  64 GiB disk (`--key-file root=FILE`): LUKS2 with the source's UUID and
  parameters open as `root`, the top level and the ESP at `@system/boot`
  mounted, simple quotas, the GPT as the source's; status says "restore not
  done", and boot refuses, naming `@system/etc/machine-id`. No restore was run
  (K7).
- **vm-mount `--key`, vm-chroot**, read-write and `--ro`: the composed system
  as on `kdelinux`, and without `--key` a refusal. **compare.py** with
  rustic-bko: 8428 MB stored, the restore (a new LUKS header, the typed
  passphrase) boots `running`; different: 3 sockets and 1 directory's mtime,
  as K4's.
- **`vm-update --try kdelinux-luks`: ok**, 44 min, the passphrase typed at both
  boots: 202612030254 beside 202611270255, booted and its UKI blessed, the
  updated overlay mounted (8045 MiB). Its first download failed in the delta
  proxy at 19 min (`journal.log`: "Transferred a partial file", then "only
  partially downloaded, refusing"; the proxy's own "stream error: stream ID 3;
  INTERNAL_ERROR; received from peer" was read in the running guest, which
  `--try` throws away, and is kept in `live-seen.txt`), and
  `Linux.sysupdate`'s vacuum and retry with the socket stopped, which K4 had
  under stubs only, then worked. The proxy had no seed ("Local 0 MiB;
  0 segments | Remote 7671 MiB", `live-seen.txt`): the
  installer's image has no `.caibx`, which is the likely reason, so a one-version install's first update
  is the whole 7.7 GiB.
- **"Failed to start systemd-bless-boot.service"** on the first (counted)
  boot's console is KDE Linux's own: `bless-userspace` masks that unit while
  it is starting, and `kde-linux-bless-boot` then blesses the boot ("Marked
  boot as 'good'"). No unit is left failed.
- **Two builder bugs of K1's**, fixed: `make-kdelinux.sh` was committed
  without its mode bit, and looked for `stick/add-ssh-key.sh` only beside
  testvm/, which `rebuild-one.sh`'s copy has not. `rebuild-one.sh kdelinux`
  could not have run before.
- Not done here: the Test2 registration (K8), HoltTest1 (K7), restic-bko's
  compare, and a by-hand Calamares "Encrypt system" install to diff: the
  header's parameters are from the source (issue #503), not measured.

## What K6 found

Built and run 2026-12-03: `testvm/stictest1/kdelinux`, rel16's archivers
(restic-bko, rustic-bko), the guest at 202611270255 (Linux 7.2.11).

- **0 FAIL, 37 PASS, 5 LIMIT**: Chopin twice (166 and 176 s), Cinqcent once
  (157 s); after the review's fixes (below) both once more (171 and 163 s).
  No bug in either archiver.
- **The breaks are caught.** Every run makes one more restore (rustic) onto
  plain file systems with no subvolumes and plants faults in it (a whiteout
  back as an empty file or gone, an opaque mark and another mark changed,
  `layer@0` retargeted, one bit of the 1 GiB image and of a UKI flipped with
  the times kept, the image writable, a counter name lost, a FAT attribute
  gone, a snapshot's file with the live contents, ...). Each layout need's own
  function has to name its faults: 27 of 27. And `STC_BREAK=ru` planted them in a
  real direction on Chopin: 13 FAIL lines, all naming restic->rustic.
- **A check that stops early FAILs** (the review's two findings): a judge that
  dies leaves no FAIL line, so `check.sh` wants `inner exit 0` (judge.py's own
  status); any line on the fixture's stderr but `chattr -p`'s fails "fixture
  made in full", and so does a step's exit status. Proved on Chopin with a
  judge that raises and a fixture whose `mkfifo` fails: exit 1 both times,
  that line the only FAIL.
- The targets are made by the check as load's plan makes them (label, UUID,
  node size, `-O squota`, subvolumes in path order before the restore, the
  read-only flags after), because an archiver makes no subvolume, label or
  quota. So "back as a subvolume" says that the restore went into them and
  left them subvolumes; that load makes them is HoltTest1's (K7), and so are
  the shared extents, parents and IDs (a LIMIT). Simple quotas count what a
  restore writes: the top level's qgroup is the image's size, each restored
  snapshot's its whole contents (the source's snapshots have 16-64 KiB).
- Whiteouts, opaque directories and the other `user.overlay.*` marks are
  compared one by one, and once more by what an overlay of the restored upper
  over a lower layer shows (mounted read-only, so that nothing is written).
- **Two traps of the check's own**, fixed: a second backup on relatime sees the
  symlink atimes the first one's `readlink` moved (so the backups run on noatime
  and dry runs on the guest's relatime judge the atimes); and a mount
  made private stays busy in the namespace of any service that started
  while it was mounted (`mkfs.btrfs`: "Device or resource busy" in one run of two).
- Reservation 5 GiB of RAM disk and 5 of memory (peaks 4.2 and 8.2 GiB, the
  memory's including the RAM disk). Registered in SticTest2 (`manifests.json`,
  `limits.json`, `estimates.tsv`); the guest is not in GuestTest2's spec until K8,
  so the p2 goldens say "not in any spec: kdelinux".

## Before K7 (2026-12-08, stopped for the farm pause)

- **The two-version builder after K5's edits:** `rebuild-one.sh kdelinux` from the
  mirror into scratch (`chopin:/bkoscratch/kdl-pre7/rebuild`), exit 0, boot check
  `running`; V2 by sysupdate, V2 the default, V1 by `set-oneshot`, the fallback
  loader. Its `first-boot.txt` differs from the base's only in dates and the order
  of the trace lines (`fbn.diff`). The base guest was not replaced.
- **restic-bko compare on `kdelinux`:** backup 138 s, 9.7 GB, restore 187 s, boots
  `running`, nothing new in boot; differences as rustic-bko's (3 sockets missing, 1
  directory mtime) (`cmp-kdelinux.log`).
- **Not run:** restic-bko's compare on `kdelinux-luks` (stopped by the farm pause
  until 2026-12-09 06:00; run it first when K7 starts). Run with K7: "What K7 found".
- **K-uki and GNOME OS's partitions:** `check-image.sh` now prints `part TYPE PATH`
  (blkid's type) for each partition of a version, and the judge wants an image
  partition, not only a verity hash one (tests: a pair passes, either half alone
  fails). Not yet tried on a GNOME OS guest; reviewed by nobody but its tests.

## What K7 found

Run 2026-12-12 by the linux-og controller: HoltTest1 (1Obscure), bko-holt
0b642f729731 and rel18's rustic-bko, the guests at 202611270255 (and
202611240254, `kdelinux`'s V1).

- **PASS on two hosts, both guests.** `kdelinux`: run `k7e` on Chopin and `k7f`
  on Cinqcent; `kdelinux-luks`: `k7d` on Cinqcent and `k7g` on Chopin. Each:
  every load stage, fsmeta (0 differences, 6 from the boot stage), the
  restored disk booted alone through the source's NVRAM entry, the boot state
  as the source's (`running`), the dumps agree (0 differences of 938 fields,
  919 for `-luks`). `kdelinux`'s source booted V2, V1 by `bootctl set-oneshot`
  and V2 again; the restored disk booted V2, then V1 by set-oneshot, each with
  the source's IMAGE_VERSION, `/usr` on its own `kde-linux_V.erofs`,
  `/etc/bko-version`, command line and versions (`judge.py kdelinux-boot`).
  `kdelinux-luks`'s passphrase was typed by `console-boot.py` on both sides.
- **The first runs FAILed on one subvolume ID** (`k7a` Cinqcent, `kdelinux`;
  `k7b` Chopin, `kdelinux-luks`), nothing else: `@system/.etc.<epoch>`, a
  read-write snapshot of `@system/etc` (ID 262 on the source), is a shared
  snapshot, which load makes after the main restore, so after the five
  `etc.mstack.v/` subvolumes format makes (263-267), and it takes the next
  free ID (268 on `k7a`, 267 on `k7b`). btrfs IDs can't be set, and the
  boot doesn't care: V1's set-oneshot boot of the restored disk worked on the
  real guest. Fixed in the judge, not in load (586cdf35): judge.py's
  `shared_snapshot_ids()` compares such a subvolume (its level-0 qgroup and
  what names it) by its ID here, only when each moved one is a snapshot on
  both sides, had a subvolume after it on the source, is past every other ID
  here, and the moved ones keep their source order; it prints which moved.
  `k7a`'s and `k7b`'s dumps pass with it; `k7e`-`k7g` ran with it.
  Since load makes the live snapshots first (live-first.md), the dumps alone
  no longer say which ID each gets (262 became 266, and 267 stayed): judge.py
  takes them from load's plan (`--plan logs/rebuild-plan.txt`), and each must
  be the very one it announced. Without a plan the rule above stands.
- **Peaks** (ram-sizes.tsv, from `peaks.tsv`): `kdelinux` 28.1 GiB (`k7e`) and
  28.0 GiB (`k7f`) of disk on `/bkoscratch` (HT_RAM=0, DISK_OVER=1: over every
  host's RAM-disk ceiling, as the estimate said), memory 2.6 GiB anon;
  `kdelinux-luks` 18.5 GiB of RAM disk on both hosts (24 reserved), memory
  2.6 GiB anon. The rows are now D 32 and 21, MEM 4 (`ceil(1.10 x peak +
  0.25)`; `ceil(1.10 x anon)`, floor 4), each host has one whole pass of each,
  so ram-size.sh takes the larger of the row and that pass until a second.
  The rustic-bko repositories: 9.0-9.3 GiB (`kdelinux`), 7.3 GiB (`-luks`).
  Walls: `kdelinux` 1458 s on Chopin and 603 s on Cinqcent, `-luks` 381 and
  397 s.
- **restic-bko compare on `kdelinux-luks`** (the one "Before K7" left): backup
  48.7 s, 8700 MB, restore 39.8 s, boots `running`; differences as
  rustic-bko's: 3 sockets missing, 1 directory mtime.
- Not done here: K8 (the golden plans and the corpus, the Test2
  registration), K9-K11.

## What K8 did

2026-12-12, on the linux-og controller (Bigfoot), nothing run on the farm.

- **The corpus dump** `holt/tests/corpus/kdelinux/` from K7's `k7f` (Cinqcent,
  PASS; collect-dumps.sh's newest PASS of `k7e` and `k7f`), collected and built
  on Bigfoot in a private directory, deleted after: two corpus builds, the same
  sha256 (src.json `b29ceb3e...`), 26 identifiers, check_plan ok, 0 e-mails
  scrubbed, no boot-code blobs. leakscan: 0 findings with Bigfoot's strings, the
  raw dump's identifiers and the git e-mail, the plans included. Not done: the
  scan with chopin's, cinqcent's and the small hosts' own strings
  (`collect-dumps.sh --scan` runs leakscan on each host).
- **The golden plan** (216 lines, `report`: the only plan that differs, new, no
  invariant broken; `bless` changed no other plan): `mkfs.btrfs -O ...,squota`,
  the subvolumes in path order (`@system`, `@system/etc`, the systemd ones,
  `etc_V1.mstack`, the tester home and its `.snapshots`), a placeholder for the
  source's ID 262 deleted before quotas, the shared snapshots
  (`etc_V2.mstack`, `@system/.etc.<epoch>`, the snapper snapshot) by the
  restore, the read-only flags after; the boot stage restores the ESP, UKIs,
  `loader.conf`, image files and /etc layers as they were and makes the two
  systemd-boot NVRAM entries: no chroot, no `bootctl install`, no initramfs.
  plan.json was blessed on aarch64 with `here.arch` set back to `x86_64`, as in
  every other plan.json; plan_json.rs's check passes only on x86_64, so it is
  unchecked here but for that line.
- **Test2:** `classes.json` (`holt.families.Obscure`, `holt.uefi`), the
  holttest1all batch's 1Obscure line, `holt/spec.json` (linux, uefi,
  nvboot-efivars.sh; `write_allow` 38 GB est. from K7's disk peaks, for the
  write stop rule, as vanilla3's), `guest/spec.json` (`pm` `sysupdate`,
  `S-none`, `L-sd`, `K-uki`, `B-lin`, `M-none`, `fw` `uefi`, memory 4096,
  `ram_gib` 10 for a --try's ~8 GB version, established false),
  `estimates.tsv` (holt from `k7e`: 24.3 gm, 30.15 GB on /bkoscratch; guest est.
  25 gm), `plan.py`'s source count 98 -> 99 with the README and tests (99 ->
  100 when re-applied on os/kde, 2026-12-13: main had added pearos2611), the p2
  fixture world, the p2 goldens re-blessed (`not in any spec` now names only
  gnomeos51), and BackShot2's `EXCLUDE` (bs2lib/sources.py: a later lane, the
  sysupdate trait; else its slim step would take it). `t2 plan HoltTest2 kdelinux`: due, `fresh:names`, on cinqcent
  (only Chopin and Cinqcent have the guest), 24.3 gm; `t2 plan GuestTest2
  kdelinux`: due, 25.0 gm.
- **Not registered:** `kdelinux-luks` (the spec's Test2 lines name `kdelinux`
  only; its cell would need `console-boot.py` for the typed passphrase). No
  HoltTest2 or GuestTest2 run yet.

## What K10 found

2026-12-13, os/kde. `kdelinux-bootstrap-qemu.sh --luks` passes on Chopin
(from a `~/backotter-work/kde-wt` copy of 795b75bc; the fourth run): install
of 202611240254 from the rescue stick, 202611270255 by systemd-sysupdate,
each version booted (the older by `bootctl set-oneshot`), then bs1-qemu.py:
adopt (family U), the boot unlocked by the drive with nothing typed, the typed
boot without the drive, backup, restore, `bs1-verify`, and the restored older
and default versions.  Unit tests alone had passed with each of these:

- **The bootstrap's in-use check did nothing** (a66ed99d): `lsblk -lnpro` is
  refused by util-linux, and the failure was swallowed, so a disk with a
  mounted partition reached the wipe (only the busy device stopped it).  The
  disk checks now fail closed, `install.sh`'s too (`mountpoint -q` on a device
  node never fired).
- **Family U takes the name form** (db011a3e; `root=/dev/mapper/root` with
  `rd.luks.name=UUID=root`): only a mapping named `root` gets
  `/dev/gpt-auto-root`, which `kde-linux-mount-generator` mounts the top level
  from, so the uuid form above would not boot.
- `findmnt` needs `-v` for `/usr` (the source carries `[/usr]`).
- `/var/tmp` is a subvolume in `@system`, so in the backup (the btrfs top
  level) it is at `/@system/var/tmp` (795b75bc).

Not covered by the rehearsal: a real drive and firmware (the A100), and
a system with more or fewer than two versions (bs1-qemu.py expects exactly one
other UKI).

**Later on 2026-12-13 (user): adopt right after the first boot, and a
network repository.**  The rehearsal now runs the A100's new order: V1's
first boot is the only typed one; `stage`'s files and bs1-adopt follow it
on V1; the update and every boot after start no typer and must say
`UNLOCK=drive`, each with adopt's files (record, drop-ins, host key, the
ESP's addons) as adopt left them, V2's from the `/etc` layer the update
copied (checked, not assumed); bs1-qemu.py runs with `--adopted` (its
drive starts with the passphrase, its first adopt must change no LUKS
file).  Its drive's label is bs1-qemu.py's (`BKOBACKUPA`), which the addon
names.  And it backs up to a throwaway REST server on the rehearsal host
(`REST_SERVER`: restic's `rest-server` with `--private-repos` and a fresh
bcrypt login, reached as `10.0.2.2`).  No farm host has a rest-server
binary yet (checked read-only, 2026-12-13: Chopin, Cinqcent, Copland,
Cage, Czerny, Clementi; Bigfoot's Debian package is arm64): one amd64
binary goes into `kde-wt/tools` first, or `REST_SERVER=none` keeps the
drive repository.  Unit-tested only; **not yet rehearsed** in this order.
`bs1-luks --luks-off` also takes an addon named by the made-list with no
record (an adopt cut short) as family U's: it no longer tries to remake
an initramfs there.

Later the same day, with origin/main's testbed driver merged in, bs1-adopt moved
to right after V1's first boot (8e5db293; the mount fix 3f48dc25).  Both runs
pass on Chopin: `REST_SERVER=none` (the repository on the drive) and
`REST_SERVER=/usr/bin/restic-rest-server` (a throwaway network store, as the
A100 backs up).  Only V1's first boot is typed: the update, V2, the one-shot V1
and the restored boots open the root from the drive, and V2's `/etc` carries
adopt's files forward.  Still unrehearsed: real firmware and a real USB stick.

## What K11 found

2026-12-14, BackShot1 on the A100 (S7XMNF0Y787118), from os/kde at 33511c5a:
**PASS**. 202611240254 installed from the rescue stick with `--luks`, adopt,
the update to 202611270255, both versions booted; then run
`kde-linux-202611270255-20261214-071653` to Bigfoot's REST server: 173,267
files, 26.1 GiB, 11.6 GiB added; backup and read-back 20 min, at about
13 MiB/s on the wire. Wipe and restore 5 min. `verify`: RESULT PASS, 188,721
files compared, 0 unexpected missing, added, changed or xattrs;
`check-boot`: other PASS, default PASS. Every boot after the install was
opened by the stick's key (`UNLOCK=drive` on each one after adopt).

- **The typed first boot never worked, so it is not covered.** The first time
  nobody was at the keyboard within the prompt's 2 minutes: emergency mode.
  The second time the passphrase was typed and refused. The file opens the
  volume (`cryptsetup open --test-passphrase`), so the likely cause is the
  prompt's US layout under a French keyboard; not confirmed.
- **What was done instead:** from the stick, an addon with family U's own
  command line (bs1-luks's name form, the key on `bs1-a100`) was built with
  the image's own `ukify` (the erofs mounted as `/usr` of a throwaway chroot)
  and put on the ESP as `loader/addons/bs1-firstboot.addon.efi`; V1 booted
  untyped and the file was removed before adopt. By a hand-made script, not
  the bootstrap: a bootstrap option that does this would leave nothing to type.
  (*Later on 2026-12-14:* that option is `--unlock-from LABEL`, and bs1-adopt
  removes the addon itself; `kdelinux-bootstrap-qemu.sh --luks --untyped`
  PASSes on Chopin at cef09b01, 85 checks, to a throwaway REST server; not
  yet run on real hardware.)
- **Failed boots use up the boot counter.** V1's UKI was at `+0-4` after
  them, and then `kde-linux-bless-userspace.service` fails on every good boot
  too (`systemd-bless-boot indeterminate`: "already marked bad"), so it is
  never blessed. With V1 booted and healthy, `/usr/lib/systemd/systemd-bless-boot
  good` by hand cleared it, before the update was booted and before the
  backup. V2 blessed itself.
- **avahi took `a100-2.local`** on one boot (a conflict with itself as the
  IPv6 address changed), and `wait-host` waited for `a100.local` in vain.
  `BS1_HOST=ADDRESS` avoids it; used from preflight on.
- **The stick writes slowly** (USB 2, behind a hub here): V1's 7.4 GiB took
  about 15 minutes, with hung-task messages for `sync` on the screen,
  harmless. So only V1 went on it, and V2 came from the controller over HTTP
  (`steps.sh update http://...`).
- The stick booted from behind that hub, by `to-stick` and by F12.
