# openmamba (rolling) support

2026-12-15. Status: design doc only (gate step 1, docs/os-branches.md).
Branch `os/openmamba`, worktree `~/git/backotter-os-openmamba`, cut from
origin/main 7e83c4a7. Nothing rehearsed yet.

openmamba is an independent rolling distribution (not a Fedora or Mandriva
derivative) packaged as RPM, installed and updated with dnf5, with systemd,
dracut and GRUB (shim for Secure Boot). It is maintained essentially by one
person, Silvan Calarco. Its installer is Calamares, with openmamba's own
config and a postinstall module. os-release has `ID=openmamba`,
`VERSION_ID="2026.11"` (the snapshot's month, so it changes with each
snapshot) and `OPENMAMBA_MILESTONE="rolling"`.

## Install target

| | |
|---|---|
| ISO | `openmamba-livecd-en-snapshot-20261210.x86_64.iso`, KDE Plasma, x86_64, 2,502,049,792 bytes |
| URL | `https://cdn.openmamba.org/pub/openmamba/media/rolling/livecd/en/` |
| md5 (the site's only checksum) | `aaafc72e30d32a1f9d9ec12a339d56c4`, checked OK 2026-12-15 |
| sha256 (recorded by us) | `55cc6dc84812819c03700fdd5baf7b6a2e76c210c38b947cbd652405511fe556` |
| Copy | Clementi `/bkoscratch/rebuild-inputs/openmamba/` (ISO, `.MD5.txt`, `.sha256`); the extracted config read below is in `inspect/` there |
| Newer snapshot? | None on 2026-12-15: 20261210 was the newest, and the undated `openmamba-livecd-en-snapshot.x86_64.iso` is the same file (size and date) |
| Signature | None published |
| Layout chosen | UEFI, Calamares "Erase disk", default btrfs + Snapper, with "Encrypt system" (LUKS1, see below), Secure Boot off. The prompt asked for LUKS2 if Calamares offers it; it offers only LUKS1 (`luksGeneration: luks1`), and the user chose LUKS1 over plain btrfs (2026-12-15) |

## Sources

- **The ISO itself** (read 2026-12-15, nothing run from it): `boot/grub/grub.cfg`,
  `LiveOS/squashfs.img` (the live root, which unpackfs copies whole):
  `/etc/calamares/settings.conf`, `/etc/calamares/modules/*.conf`,
  `/usr/lib64/calamares/modules/openmamba-postinstall/main.py`,
  `/usr/bin/sb-setup`, `/usr/bin/update-grub`, `/etc/default/grub`,
  `/etc/sysconfig/snapper`, `/etc/dnf/libdnf5-plugins/actions.d/snapper.actions`,
  os-release.
- **Not yet read:** openmamba's calamares package source
  (`src.openmamba.org/rpms/calamares`: which upstream Calamares release and
  which patches), the Calamares C++ modules' exact commands (partition,
  luksbootkeyfile, dracutlukscfg, bootloader), grub-btrfs's config, the
  dracut config the kernel package installs, and kernel-install hooks.

## What the installer does (from the ISO's config)

**Live boot:** `root=live:LABEL=openmamba_livecd rd.overlay selinux=0`, a
dracut live initramfs (`boot/initrd.gz`). GRUB, shim (`EFI/BOOT/bootx64.efi`,
`grubx64.efi`, `mmx64.efi`) and `ENROLLME.cer` on the ISO.

**Exec sequence** (`settings.conf`): partition, mount, unpackfs, machineid,
fstab, locale, keyboard, localecfg, luksbootkeyfile, luksopenswaphookcfg,
dracutlukscfg, plymouthcfg, users, displaymanager, networkcfg, hwclock,
services-systemd (no units), dracut (`-f -H`), packages (dnf5: remove
livecd-tools, live-user-environment, calamares), grubcfg, bootloader,
openmamba-postinstall, umount.

**Partitioning** (`partition.conf`): ESP at `/boot/efi`, 300 MiB recommended,
label `EFI`, mounted `defaults,umask=0077`. Default file system btrfs;
offered btrfs, ext4, f2fs, nilfs2 (no XFS). Swap choice default `file`
(a swap file in `@swap`). `luksGeneration: luks1`: "Encrypt system" makes
**LUKS1**, not LUKS2. /boot is not a separate partition, so it is inside the
encrypted root: GRUB unlocks LUKS1 itself (cryptodisk), and
`luksbootkeyfile` adds a keyfile so the initramfs opens the root without a
second prompt (*check* the keyfile's path and the crypttab line).

**Btrfs subvolumes** (`mount.conf`), all top-level, mounted
`defaults,compress=zstd:1`:

| subvolume | mount |
|---|---|
| `@` | `/` |
| `@home` | `/home` |
| `@cache` | `/var/cache` |
| `@log` | `/var/log` |
| `@snapshots` | `/.snapshots` |
| `@swap` | swap file (`btrfsSwapSubvol`, `defaults,noatime`) |

This is the Arch/CachyOS layout (snapshots in a sibling subvolume), not
openSUSE's (snapshots nested under `@`, the root a snapshot, the default
subvolume moved by rollback).

**Snapper** (openmamba-postinstall, root on btrfs only): writes
`/etc/snapper/configs/root` from the default template with
`TIMELINE_CREATE="no"`, `NUMBER_LIMIT="2-10"`, `NUMBER_LIMIT_IMPORTANT="4-10"`
(mode 640), sets `SNAPPER_CONFIGS="root"`, `chmod 0750 /.snapshots`, enables
`snapper-cleanup.timer`, takes snapshot 1 "after installation"
(`important=yes`) and runs `update-grub`. dnf5's snapper actions then make a
pre/post pair for every transaction. grub-btrfs is installed (a snapshot
submenu in GRUB). On a non-btrfs root the module removes snapper,
snapper-dnf5, grub-btrfs and btrfs-assistant instead. Timeshift is not in
the live image.

**Boot loader:** `bootloader.conf` GRUB (`grub-install`, `grub-mkconfig`,
`/boot/grub/grub.cfg`: no `grub2-` names), `installEFIFallback: true` (so
`EFI/BOOT/bootx64.efi` is written too). `/etc/default/grub`:
`GRUB_DISTRIBUTOR="openmamba"`, `GRUB_DEFAULT=saved`, `GRUB_SAVEDEFAULT=true`,
`GRUB_DISABLE_OS_PROBER=false`, cmdline `quiet splash`. `sb-setup` (in
postinstall) does nothing when Secure Boot is off; with it on it makes a MOK,
re-runs `grub-install --bootloader-id=openmamba --no-nvram`, signs grubx64.efi
and every `/boot/vmlinuz-*`, and copies shim and MokManager into
`EFI/openmamba`.

**Kernel and initramfs:** `/boot/vmlinuz-6.18.67-1mamba-x86_64`,
`/boot/intel-ucode.img`, modules in `/usr/lib/modules/6.18.67-1mamba-x86_64`.
dracut (`70crypt`, `70btrfs`, systemd modules) with `-H`, host-only; the
image name is dracut's default `/boot/initramfs-<kver>.img` (*check*).

**Package store:** the RPM database is at `/var/lib/rpm` (not
`/usr/lib/sysimage/rpm`); dnf5.

**Users:** root password set (`setRootPassword: true`, reused from the
user's), autologin on, user groups `users` (primary per postinstall's chown),
lp, video, filesharing, sysadmin, lpadmin, audio, systemd-journal; home 0700
then chmod 0711 by postinstall; hostname `${first}-${product}`. Time zone
default Europe/London.

## What bko-holt needs (expected)

- A `SUPPORTED` row in `holt/src/osrel.rs`: `("openmamba", "*", "openmamba")`
  (rolling; VERSION_ID moves with every snapshot).
- Restore of the Arch-style btrfs subvolumes, `@snapshots` included, with
  snapper's `root` config and its snapshots (as for CachyOS: *check* that the
  existing "Arch's @snapshots" path in `load/shared.rs` covers it).
- LUKS1 with GRUB cryptodisk and a keyfile in the initramfs: the restore
  must recreate LUKS1 (not upgrade to LUKS2, which GRUB's cryptodisk of this
  vintage may not open with argon2), `GRUB_ENABLE_CRYPTODISK`, the keyfile
  and crypttab, then re-run dracut and `grub-install` / `grub-mkconfig`
  under the plain names.
- The swap file in `@swap` (NOCOW, no compression) remade, not copied.
- The rpmdb at `/var/lib/rpm`.

## Unverified (each is checked against the ISO or the rehearsal)

1. The Calamares version and openmamba's patches to it.
2. luksbootkeyfile's keyfile path (`/crypto_keyfile.bin`?) and how it gets
   into the initramfs (dracutlukscfg's `install_items`?), and the crypttab
   line (`crypttabOptions: luks`).
3. Whether `GRUB_ENABLE_CRYPTODISK=y` is written by grubcfg, and the PBKDF
   Calamares asks of cryptsetup for LUKS1 (pbkdf2, which GRUB opens).
4. The initramfs file name and whether a kernel-install or dnf hook rebuilds
   it on kernel updates.
5. Whether the ESP is mounted at `/boot/efi` with `/boot` on the root (yes by
   `partition.conf`; *check* the fstab the module writes).
6. The swap file's size and how it is set up (`btrfsSwapSubvol`).
7. grub-btrfs: whether `grub-btrfsd` runs, and what its menu entries name.
8. SELinux: the live boot passes `selinux=0`; *check* the installed state.
9. That XFS and LUKS2 are not offered (read from `partition.conf`;
   availableFileSystemTypes has no xfs, luksGeneration is luks1).

## Next

The QEMU rehearsal of the bootstrap (`testvm/realworld/openmamba-bootstrap.sh`
and its `-qemu.sh`), replaying the exec sequence above as kaos-bootstrap.sh
does for KaOS, on a host from `testvm/pick-host` under `cmp-run.sh --reserve`
in `/mnt/bko-ram`, from `~/backotter-work/openmamba-wt`.
