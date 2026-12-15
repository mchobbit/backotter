# openmamba (rolling) support

2026-12-15. Status: the bootstrap and its QEMU rehearsal are written
(`testvm/realworld/openmamba-bootstrap.sh`, `-qemu.sh`, unit tests in
`testvm/test2/tests/test_openmamba_bootstrap.py`); rehearsals 1 and 2
stopped at the bootstrap's own checks, rehearsal 3 at one wrong expectation
of the installed system's (/ is 555 at boot); all fixed ("Rehearsal",
below). Rehearsal 4 (Chopin, 5d94bcb3) PASSed: 59 checks, 0 FAIL, all three
boots. Gate step 2 met. Gate step 3: bko-holt's support (46179224, "What
bko-holt has"); its HoltTest guest waits for the user's OK.
Branch `os/openmamba`, worktree `~/git/backotter-os-openmamba`, cut from
origin/main 7e83c4a7.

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
- **The image's Calamares:** `libcalamares.so.3.4.3` and
  `libkpmcore.so.26.08.3`; the Python modules' `main.py` compared with
  upstream Calamares 3.4.3 (Codeberg): identical but for displaymanager
  (one line: LXQt's session path), which this install doesn't reach. The
  C++ modules (partition, users, machineid, locale, keyboard,
  luksbootkeyfile, dracutlukscfg, luksopenswaphookcfg) and kpmcore's
  commands read from upstream 3.4.3's and 26.08.3's sources; openmamba's
  patches to those, if any, are not read (its package source wasn't), but
  the image's `libkpmcore.so.26.08.3` was disassembled (2026-12-15):
  `FS::luks::create` (LUKS1) passes `cryptsetup -s 512 --batch-mode
  --force-password --type luks1 luksFormat DEVICE`, then `cryptsetup open
  DEVICE luks-<UUID>`, the passphrase and a newline on stdin each time,
  as upstream's `luks.cpp`; `--use-random --sector-size 4096 --key-size
  512 --hash sha512` and `--pbkdf` are `FS::luks2::create`'s only. The
  script pins the library's sha256 and checks its LUKS strings; the
  rehearsal checks the result.
- **The image's rpmdb** (`/var/lib/rpm/rpmdb.sqlite`): the kernel package's
  scriptlets, live-user-environment's `%postun`, the installed packages.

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
encrypted root: GRUB unlocks LUKS1 itself (cryptodisk). `luksbootkeyfile`
adds `/crypto_keyfile.bin` in a second key slot and dracutlukscfg puts it
in the initramfs, but it does **not** spare the second prompt: the fstab
module runs before luksbootkeyfile and writes crypttab's password field
only when `/crypto_keyfile.bin` already exists, so crypttab says `none`;
dracut -H's crypt module rewrites the initramfs's copy but keeps `none`
(below), grubcfg adds no `rd.luks.key` (only with a systemd mkinitcpio
hook; the image has no mkinitcpio.conf), and no
`/etc/cryptsetup-keys.d/luks-<U>.key` exists, so the initramfs's
systemd-cryptsetup asks again (Plymouth's prompt). A stock install asks
twice at every boot: GRUB, then the initramfs.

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
`EFI/BOOT/bootx64.efi` is written too). The live image's `/etc/default/grub`
(which unpackfs copies): `GRUB_DISTRIBUTOR="openmamba"`, `GRUB_DEFAULT=saved`,
`GRUB_SAVEDEFAULT=true`, `GRUB_DISABLE_OS_PROBER=false`, cmdline `quiet
splash`. The installed system's differs: Calamares's grubcfg edits it in
place and, the root being btrfs, writes `GRUB_SAVEDEFAULT=false` (with the
`rd.luks.uuid=` cmdline and `GRUB_ENABLE_CRYPTODISK=y`; "How the script
replays the installer", grubcfg, checked by rehearsal 4). The scenario's
fixture has `false`, as the installed system does. `sb-setup` (in
postinstall) does nothing when Secure Boot is off; with it on it makes a MOK,
re-runs `grub-install --bootloader-id=openmamba --no-nvram`, signs grubx64.efi
and every `/boot/vmlinuz-*`, and copies shim and MokManager into
`EFI/openmamba`.

**Kernel and initramfs:** `/boot/vmlinuz-6.18.67-1mamba-x86_64`,
`/boot/intel-ucode.img`, modules in `/usr/lib/modules/6.18.67-1mamba-x86_64`.
dracut (`70crypt`, `70btrfs`, systemd modules) with `-H`, host-only; the
image is dracut's default `/boot/initramfs-<kver>.img`. Kernel updates
rebuild it from the kernel package's `%posttrans` (`dracut -H -f -q
/boot/initramfs-K.img K`, then `update-grub` and `grub-set-default 0`), not
through kernel-install (whose `50-dracut.install` is installed, but nothing
calls it).

**Package store:** the RPM database is at `/var/lib/rpm` (not
`/usr/lib/sysimage/rpm`); dnf5.

**Users:** root password set (`setRootPassword: true`, reused from the
user's), autologin on, user groups `users` (primary per postinstall's chown),
lp, video, filesharing, sysadmin, lpadmin, audio, systemd-journal; home 0700
then chmod 0711 by postinstall; hostname `${first}-${product}`. Time zone
default Europe/London.

## What bko-holt has

Gate step 3 (46179224, 2026-12-15; review fixes below). One row with a
milestone check, one gated initramfs arm and one gated plan note; the rest
of openmamba's install goes through paths that exist. Holt's tests: 1863
passed, 0 failed (`testvm/holt-warm test linux-og-openmamba`, on cinqcent);
after the review fixes 1864 passed, 0 failed (the same, on cinqcent).

- **Done: the `SUPPORTED` row** (`holt/src/osrel.rs`):
  `("openmamba", "*", "openmamba")`, any VERSION_ID (each snapshot's
  month), and `osrel::tests::OPENMAMBA`, its os-release, with the test
  `openmamba` (no ID_LIKE; a look-alike ID refused).
- **Done: rolling only** (`check_supported`, as Qubes' and Slackware's
  per-ID checks): `OPENMAMBA_MILESTONE=rolling` is required. openmamba's
  older fixed releases (another milestone) were never tested, and an
  os-release without the field isn't the one read here; dump refuses both
  by name ("supports only openmamba's rolling distribution"). The test
  `openmamba` holds rolling accepted, a `2.5` milestone and a missing one
  refused.
- **Done: host-only dracut** (`holt/src/load/commands.rs`,
  `OPENMAMBA_DRACUT_EACH_KERNEL` and `_TAB`, the arm in
  `Builder::initramfs` after KaOS's). openmamba's dracut 113 has no
  host-only default: /etc/dracut.conf only comments, and the subdirectories
  of /usr/lib/dracut/dracut.conf.d it ships aren't read (the ISO's
  squashfs, read on Clementi). Its installer (`dracut -f -H`) and kernel
  %posttrans (`dracut -H -f -q`) pass `-H` themselves. Without the arm,
  load's generic `DRACUT_EACH_KERNEL_TAB` would make a generic image, every
  module and firmware in it, that GRUB reads through LUKS1 at each boot.
  The scripts are the generic ones with `--hostonly` and each kernel's
  image named on the command line, `/boot/initramfs-K.img`, as the kernel
  %posttrans names it (`dracut -H -f -q /boot/initramfs-K.img K`) and
  grub.cfg loads it; left to itself (`--kver K`), dracut could choose
  `/boot/efi/<machine-id>/K/initrd` or `/lib/modules/K/initrd` (as the
  Gentoo arm notes) and GRUB would keep loading the restored image. lsinitrd
  reads that same file (`lsinitrd /boot/initramfs-K.img`, never `-k K`'s
  guess), so the modules and resume kept are that image's. The test
  `openmamba_dracut_is_the_loop_host_only` holds the scripts to exactly
  that difference from `DRACUT_EACH_KERNEL(_TAB)`, and
  `openmamba_dracut_names_the_image_it_reads` runs both under sh with a
  fake lsinitrd and dracut. The arm is gated on `os.id == "openmamba"`, so no other system's
  plan changes (`openmamba_dracut_only_for_openmamba`: the same dump under
  another ID gets `DRACUT_EACH_KERNEL_TAB`, as before). This changes
  openmamba's restore output only; it needs the user's approval with the
  HoltTest's fsmeta/judge comparison (below).
- **Worked unchanged: LUKS1.** `Builder::luks` keeps version 1:
  `luksFormat --type=luks1` with the source's UUID, cipher, key size, hash,
  payload offset and slot 0's iterations, the volume key kept
  (`luks1-digest` with the source's MK iterations), so GRUB 2.16's
  cryptodisk opens it as before. crypttab's key `none` gives a passphrase
  key; luksFormat asks for the new one.
- **Not yet: the key file's keyslot (a plan note says so).** The source
  has /crypto_keyfile.bin in slot 1, carried into the initramfs by
  calamares-luks.conf's `install_items`. On this branch load records only
  mkinitcpio's FILES= key file (`Layout::encrypt_hook_key`), so the
  restored container has the passphrase slot only. The plan says so
  (`Builder::openmamba_key_file_note`, from `Builder::luks`; os id
  openmamba, generator dracut, no crypttab key file, the container under
  / (luksbootkeyfile keys the root's only: another container's second
  keyslot is the user's), the source's header with two keyslots or more,
  not a kept header; the dump doesn't record whether /crypto_keyfile.bin
  was there, dracut's install_items aren't read on this branch): it names
  /crypto_keyfile.bin, says the restored container opens with the new
  passphrase alone and that the restored file and its copy in the remade
  initramfs open nothing until the keyslot is added again, and gives the
  command (`cryptsetup luksAddKey /dev/disk/by-uuid/<U>
  /crypto_keyfile.bin`). A note isn't restore output; no other system's
  plan changes. `openmamba_restore` asserts the note (once) and still no
  luksAddKey. Boot is the same as the source's (two prompts,
  GRUB's and the initramfs's: crypttab names no key, so the key file opens
  nothing at boot there either), but the restored /crypto_keyfile.bin opens
  no slot. os/mocaccino (user-approved 2026-12-12, not merged yet) adds a
  generic `boot.initramfs.dracut_key` for exactly this (dracut's
  install_items key file, the `rd.luks.uuid=` containers, proved with
  `--test-passphrase`) and re-adds that slot. It is not copied here, so the
  two branches don't conflict: once os/mocaccino is in main and main is
  merged in, openmamba gets the slot back with no change of its own (check
  it then, and update `openmamba_restore`'s keys assertion). Then
  os/mocaccino's `dracut_key` replaces the note: remove
  `openmamba_key_file_note` and its call, and the note's assertions.
- **Worked unchanged: GRUB.** The `("grub", true)` arm of the boot stage:
  `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=openmamba --no-nvram` under the plain names (`grub_tool`,
  `grub_dir` = /boot/grub from the dump), the id from the NVRAM entry's
  `\EFI\openmamba\grubx64.efi` (`bootloader_id`), EFI/BOOT/BOOTX64.EFI
  renewed as a copy since it was one on the source (`fallback_is_grub_copy`,
  the ESP inventory's `same_as`), os-prober bound to `true`
  (`qubes::os_prober_off`), `grub-mkconfig -o /boot/grub/grub.cfg` with the
  source's LANG, and the NVRAM entry made again (`efi_entries`).
  `GRUB_ENABLE_CRYPTODISK` and `rd.luks.uuid=` stay in the restored
  /etc/default/grub. SELinux is disabled, so no setfiles.
- **Worked unchanged: the subvolumes and snapper** (`load/shared.rs`, the
  "Arch's @snapshots" case, as for CachyOS). @, @home, @cache, @log,
  @snapshots and @swap are made in the top level and mounted with fstab's
  options; snapshot 1 (`@snapshots/1/snapshot`, parent @) is left out of
  the main restore, made a snapshot of @, restored `--exact --clone-from`
  from the backup's /.snapshots/1/snapshot, and set read-only again.
- **Not needed: remaking the swap file.** rustic-bko sets FS_NOCOW_FL on a
  fresh file before writing its data (rustic_core's
  `osattrs/linux.rs`, `FLAGS_BEFORE_DATA`) and writes a swap file whole,
  not sparse, so the restored /swap/swapfile is a valid swap file with
  `C` (and `m`) as on the source. Kubuntu 26.04's identical Calamares @swap
  swap file passed BackShot1 that way (docs/design/kubuntu.md).
- **Worked unchanged: `/` 555 and the /.snapshots ACL.** `/`'s mode,
  owner, xattrs and times come from the layout's `snapshot_root`
  (`load/rootmeta.rs`, `root-meta`). /.snapshots is @snapshots' root,
  backed up through its mount; its `system.posix_acl_access` is an xattr
  rustic-bko restores like any other (the mode after it), not left to
  snapper's re-sync. HoltTest's fsmeta comparison checks both (its `acl`
  kind, `testvm/compare/fsmeta.py`).
- **Worked unchanged: the rpmdb.** Dump reads packages with `rpm -qa` from
  /var/lib/rpm (`boot/packages.rs`); the generator is `dracut` by its
  package.
- **Scenario** (`holt/src/scenarios/openmamba.rs`): the "Encrypt system"
  install as the bootstrap replays it (GPT, ESP, LUKS1 with two slots, the
  six subvolumes and snapshot 1, the swap file, GRUB and its fallback copy,
  the NVRAM entry). `openmamba_dump` checks what dump reads (no warnings);
  `openmamba_restore` the plan: LUKS1's luksFormat line, the subvolumes and
  mounts, the shared snapshot, the host-only dracut before grub-install,
  the fallback copy, grub-mkconfig and efibootmgr, in that order, and no
  `grub2-*`.

### Review (2026-12-15)

An adversarial review of 46179224 found five things; all fixed in the
commit after 7e4d75c9:

1. (medium) The key file's keyslot was lost without a word: mkinitcpio's
   FILES= paths give a note, dracut's install_items didn't. Now a plan
   note, openmamba's only (above); the keyslot itself stays
   os/mocaccino's `dracut_key`, not duplicated here.
2. (low) The initramfs path was dracut's guess (`--kver K`). Now named,
   `/boot/initramfs-K.img`, and lsinitrd reads that file (above).
3. (nit) Any VERSION_ID and milestone were accepted. Now
   `OPENMAMBA_MILESTONE=rolling` only (above).
4. (nit) A 102-column line in the `initramfs` arm: formatted as rustfmt
   does.
5. (nit) The doc's `GRUB_SAVEDEFAULT=true` seemed to contradict the
   scenario's `false`: the fixture is right (the installed system's,
   written by grubcfg); the doc now says which file has which
   ("Boot loader" above).

A second review, of d6a5b9df, found three; all fixed in the commit after
it: (bug) `Builder::luks` called the note through a let chain, stable only
from Rust 1.88, while holt's rust-version is 1.85 (gate:holt's msrv step):
now a nested `if let`, and nothing else in this branch's holt/src diff is
newer than 1.85 (holt-warm on Rust 1.85.1, `--no-run --lib --bins`:
library and binaries build, their unit tests too); (nit) the note fired for any container with two keyslots,
now only for the one under / (`reaches`, as `encrypt_hook_key`), with
`openmamba_key_file_note_only_for_the_root` (a second LUKS1 container on
sda, ext4 at /data, two keyslots: no note for it); (test gap) the dracut
gate is held by `openmamba_key_file_note_only_with_dracut` (mkinitcpio,
initramfs-tools: no note).

## HoltTest guest (not built: needs the user's OK)

An OS branch adds no guests; as for KaOS ("HoltTest guest" in
docs/design/kaos.md), one `openmamba` guest for HoltTest1 needs the user's
exception, built on one big host and kept there, never published.
`openmamba-bootstrap-qemu.sh` would take `GUEST_OUT=DIR` and then:

- install on a **virtio-blk** disk (`/dev/vda`, the serial on the device),
  since host-only dracut leaves `virtio_blk` out of an NVMe install's image
  and ht1.sh boots guests on virtio; the bootstrap's image check then wants
  the virtio drivers;
- boot with vm-run's **`--uefi --no-secure-boot`** firmware and store, so
  the bootloader module's `openmamba` entry is in the store HoltTest boots;
- after the rescue boot, boot `mamba` once from the disk with the
  rehearsal's checks, typing the passphrase for **both prompts** (GRUB's
  cryptodisk, then the initramfs's) through the monitor, then power off
  cleanly; no BackShot steps;
- read the store back (the `openmamba` entry for
  `\EFI\openmamba\grubx64.efi`, ht1.sh's `GV_ENTRY`) and write DIR
  (made as `DIR.part`, renamed; an existing one refused): `openmamba.qcow2`,
  `uefi-vars.fd`, `vm-run-options` (`--uefi --no-secure-boot`),
  `id_ed25519` and `.pub` (root's key), `luks-passphrase` (no newline).

ht1.sh types `luks-passphrase` every 30 s until SSH answers, which covers
both prompts if GRUB's prompt reads the same keyboard (open question 11
says the rehearsal's typed boot took it). holt-bin's build has no openmamba
yet, so until this branch is in main and promoted ht1.sh needs `HT_HOLT`
set to a build of this branch. ram-sizes.tsv gets an `openmamba` row once
measured. The run's fsmeta/judge comparison is what the user approves the
host-only dracut change on.

## How the script replays the installer

`testvm/realworld/openmamba-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`, as
root on the rescue stick, replays the exec sequence with every choice at
its default: "Erase disk", "Encrypt system" (the passphrase from
`KEYS_DIR/disk-passphrase`), btrfs, the swap file, en_US.UTF-8, the US
keyboard, Europe/London, user `tester` (a random password in
`/root/tester-password`, root's the same), Secure Boot off. The live
system is the ISO's `LiveOS/squashfs.img` under a tmpfs overlay, chrooted
into, with the ISO at its `/run/initramfs/live` (unpackfs.conf's source);
the commands the installer runs on the live system are the live system's
own, those it runs in the target are run there (`chroot`, with
`LANG=en_US.UTF-8 LC_ALL=C`: the live session's LANG and Calamares's
runner's LC_ALL). It needs no network. Before writing to the disk it
checks the ISO's sha256, the exec sequence, the branding, the 14 replayed
Python modules' `main.py` and 9 of the image's files by sha256,
libcalamares 3.4.3, libkpmcore 26.08.3 (pinned by sha256) and its LUKS
strings (`--batch-mode` to `--pbkdf`, exactly as read), and every
setting below in the confs (each mismatch stops the run with the reason).

**Disk** (doAutopartition, kpmcore's sfdisk backend; GPT):

| | start | size | GPT name | type | content |
|---|---|---|---|---|---|
| p1 | 2 MiB | 300 MiB | `EFI` | EFI System | FAT32 (`mkfs.fat -F32 -I -v`), no label, `/boot/efi` |
| p2 | after p1 | to the disk's last sector less 67, its end on a 4 KiB boundary | `root` | Linux filesystem | LUKS1 (`cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat DEVICE`, kpmcore's `FS::luks::create` as disassembled: no `--use-random`, cipher, hash or pbkdf flag, so cryptsetup 2.8.6's defaults, aes-xts-plain64, sha256, pbkdf2), opened as `luks-<LUKS UUID>`, btrfs (`mkfs.btrfs --force`), no label |

The script refuses a disk under partition.conf's `requiredStorage` (10 GiB).
Key slot 0 is the passphrase; slot 1 `/crypto_keyfile.bin` (2048 random
bytes, mode 600, luksbootkeyfile).

**Mounts** (mount module): the whole btrfs mounted
`defaults,compress=zstd:1`; subvolumes `@`, `@home`, `@cache`, `@log`,
`@snapshots`, then `@swap` (the swap choice is a file) made; unmounted;
each mounted at its place (`subvol=/@X,defaults,compress=zstd:1`, `@swap`
at `/swap` with `defaults,noatime`); the ESP `defaults,umask=0077`; then
mount.conf's extraMounts (`/dev`, `/proc`, `/run`, `/run/udev`, `/sys`,
efivarfs).

**fstab** (the fstab module, its own column format):

```
UUID=<ESP>                                /boot/efi      vfat    defaults,umask=0077 0 2
/dev/mapper/luks-<U>                      /              btrfs   subvol=/@,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /home          btrfs   subvol=/@home,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /var/cache     btrfs   subvol=/@cache,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /var/log       btrfs   subvol=/@log,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /.snapshots    btrfs   subvol=/@snapshots,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /swap          btrfs   subvol=/@swap,defaults,noatime 0 0
/swap/swapfile                            swap           swap    defaults   0 0
tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0
```

The `/tmp` line only when the root's disk is an SSD (fstab.conf's
tmpOptions). Before fstab, the swap file: `/swap/swapfile`, `chattr +C +m`,
512 MiB of zeros, mode 600, `mkswap`. No zram-generator in the image, so
the swap file is the only swap.

**crypttab:** `luks-<U> UUID=<U> none luks` (the header as Calamares writes
it). `none`, because `/crypto_keyfile.bin` doesn't exist yet when the fstab
module runs.

**The initramfs's crypttab** is not that file. dracut 113 (the image's,
`dracut -f -H`) installs `install_items` (calamares-luks.conf's
`/etc/crypttab /crypto_keyfile.bin`, verbatim) before its modules; then
`70crypt/module-setup.sh`, host-only, overwrites `etc/crypttab` with each
`/etc/crypttab` line whose device is one of the host's `crypto_LUKS`
devices (`-ef`; or an option `force` / `x-initrd.attach`), comments
dropped, `UUID=` turned into `/dev/disk/by-uuid/`, written as `"$_mapper
$_dev $_luksfile $_luksoptions"`; with no line left it removes the file.
So the initramfs has exactly `luks-<U> /dev/disk/by-uuid/<U> none luks`
(systemd's cryptsetup-generator matches it to `rd.luks.uuid=<U>` by the
by-uuid path) and `/crypto_keyfile.bin`, which nothing uses.

**The other modules**, in order:

- machineid: the random-seed files anew (`/var/lib/urandom/random-seed`,
  `/var/lib/systemd/random-seed`, 512 bytes, mode 644),
  `systemd-machine-id-setup --root`, `/var/lib/dbus/machine-id` a link.
- locale: `/etc/localtime` to `Europe/London`, `/etc/timezone`.
- keyboard: `/etc/vconsole.conf` (its KEYMAP=us line, so unchanged),
  `/etc/X11/xorg.conf.d/00-keyboard.conf`, `/etc/default/keyboard` (pc105,
  us).
- localecfg: `/etc/locale.gen` with Calamares's block appended (nothing
  uncommented: en_US.UTF-8 is on already), `locale-gen`; `/etc/locale.conf`
  and `/etc/default/locale` (every key en_US.UTF-8; the image's
  `LC_COLLATE=C` goes).
- luksbootkeyfile: the key file and its slot. luksopenswaphookcfg: nothing
  (no swap partition). dracutlukscfg:
  `/etc/dracut.conf.d/calamares-luks.conf`
  (`install_items+=" /etc/crypttab /crypto_keyfile.bin "`). plymouthcfg:
  nothing (no theme set).
- users: every group exists in the image; `useradd -m -U -s /bin/bash -c
  tester -K UMASK=077 tester`, `usermod -aG users,lp,video,filesharing,
  sysadmin,lpadmin,audio,systemd-journal`; the password hashed by the live
  system's libxcrypt (`crypt_gensalt`'s default method) for tester and,
  salted apart, root; `/etc/hostname`, `/etc/hosts`. No sudoers file.
- displaymanager: sddm only; `/etc/sddm.conf` becomes `[Autologin]
  User=tester Session=plasma` (configparser, as the module writes it).
- networkcfg: no live connections to copy; `/etc/resolv.conf` the link to
  systemd-resolved's stub. hwclock: `hwclock --systohc --utc`.
- services-systemd: no units. dracut: `dracut -f -H --kver K` makes
  `/boot/initramfs-K.img`, checked with the target's `lsinitrd` for the key
  file, crypttab (exactly `luks-<U> /dev/disk/by-uuid/<U> none luks`,
  dracut -H's rewrite, above), and the systemd and cryptsetup modules.
- packages: `dnf5 --disablerepo=* -C -y remove livecd-tools
  live-user-environment calamares` (offline, exit ignored).
  live-user-environment's `%postun` removes the live user `liveuser` and
  its home, resets sddm.conf's `User=liveuser` (already tester) and
  removes `/etc/ssh/ssh_host_*`. The script then stops if any of the three
  packages or the live user is left.
- grubcfg (overwrite false: the image's file edited in place):
  `GRUB_SAVEDEFAULT=false` (btrfs root), `GRUB_CMDLINE_LINUX_DEFAULT='quiet
  rd.luks.uuid=<U> splash'`, `GRUB_DISTRIBUTOR='openmamba'`,
  `GRUB_ENABLE_CRYPTODISK=y` appended; `GRUB_DEFAULT=saved` stays.
- bootloader: `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=openmamba --force` (NVRAM entry `openmamba`,
  `\EFI\openmamba\grubx64.efi`, no shim), its copy as
  `EFI/boot/bootx64.efi` (installEFIFallback), `grub-mkconfig -o
  /boot/grub/grub.cfg`.
- openmamba-postinstall: `chmod 0755 /`; two `rm -f` whose globs are
  passed literally (no shell), so they remove nothing; `sb-setup` (Secure
  Boot off: it does nothing); tester's home again (`cp -r /etc/skel/.`,
  mode 711, `.config/autostart/mambabase.desktop` a link to
  `/usr/share/mambabase/mambabase-autostart.desktop`, which the image
  doesn't have, so it dangles; owner `tester:users`); snapper:
  `/etc/snapper/configs/root` from the template (the three keys it sets
  already have those values there), mode 640, `SNAPPER_CONFIGS="root"`,
  `/.snapshots` 750, `snapper-cleanup.timer` enabled, snapshot 1 "after
  installation" (`important=yes`; this snapper run also gives `/.snapshots`
  its ACL, "What bko-holt needs"), `update-grub`. The 755 of `/` lasts
  until the first boot: systemd-tmpfiles' `root.conf` (`z / 555`, owned by
  the systemd package) sets it back to 555 at every boot.
- umount: the script unmounts, checks nothing of the target is mounted in
  any mount namespace, closes the volume and prints
  `BKO-OPENMAMBA-INSTALL-OK`.

**BackShot1's additions** (after snapshot 1, so the snapshot is the
installer's system):

- `/root/.ssh/authorized_keys` from `KEYS_DIR`.
- `# BackShot1` and `PermitRootLogin prohibit-password` at the top of
  `/etc/ssh/sshd_config` (no `Include` there: the script checks; bs1-adopt
  then sees its mark and leaves it).
- The fixed host key `ssh_host_ed25519_key{,.pub}`; the other host keys are
  made by `sshdgenkeys.service` at the first boot.
- ufw is on in the image (input policy DROP; mDNS allowed by
  `before.rules`): the rule `ufw allow 22/tcp` writes is put in
  `/etc/ufw/user.rules` and `user6.rules` (its `### tuple ###` line and
  its `-A ufw-user-input` line), without running ufw.
- `sshd.socket`, `avahi-daemon` and `NetworkManager` stay enabled, as the
  image has them (the script checks).

The stock install, so: two prompts at every boot (GRUB's on the serial or
EFI console, then Plymouth's on the screen), no BackShot1 hook. bs1-adopt
records family A (`generator=dracut`, no volume, no `own`, GRUB's reason:
"/boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)"),
and `bs1-verify --unlock` says `UNLOCK=attended`.

**Where the script differs from the installer:**

- dracut runs with `--kver`, because the running kernel is the stick's.
- os-prober is a no-op from `grub-mkconfig` through
  openmamba-postinstall's `update-grub` (a script bind-mounted over the
  target's `/usr/bin/os-prober`, unmounted after): the image's
  `GRUB_DISABLE_OS_PROBER=false` would list the rescue stick's and the
  backup drive's systems. The installed system's own later `update-grub`
  runs os-prober as stock.
- Before `grub-install`, NVRAM entries labelled exactly `openmamba` or
  naming one of the erased disk's old partitions are deleted.
- The mount module's `chcon --reference` on each mount point is skipped
  (no SELinux: the image's config says disabled; the module ignores its
  failure anyway).
- Parts of the live session are stood in for: no GeoIP (the time zone is
  locale.conf's default, Europe/London), the live session's LANG
  (en_US.UTF-8; see Unverified), the keyboard model pc105 (the keyboard
  page's default).
- The sfdisk commands are one script (kpmcore runs one per partition).
- The passphrase goes to cryptsetup as `--key-file=-` (kpmcore writes it
  with a newline to an interactive prompt: the same key).

## Rehearsal (QEMU, on a KVM host)

`testvm/realworld/openmamba-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR
[PORT]` (PORT 3027; disk serial `BKOMAMBATEST`, 40 GiB NVMe; host name
`mambatest`; a fake `mybig512`, USB, 12 GiB XFS; OVMF's Secure Boot build
with an empty store; 8 GiB of RAM), under `cmp-run.sh --reserve 8 12`
with `WEAR_TAG=openmamba:rehearse`, WORK_DIR in `/mnt/bko-ram/openmamba-wt`
and `DISK_DIR=/bkoscratch/openmamba-wt`. Three boots: the rescue (the
install and its teardown), `mamba` (the disk and the drive, the passphrase
typed at GRUB by console-boot.py on the serial console and at the
initramfs by `type-luks-passphrase.py` through QEMU's monitor once GRUB has
printed "Slot 0 opened"; the layout and every file above checked;
bs1-adopt twice), `mamba-nodrive` (the disk alone; `UNLOCK=attended`).

**Rehearsal 1 (2026-12-15, Chopin, from d2d5f675)** stopped 4 s into
`openmamba-bootstrap.sh`, before touching the disk, at its check of
kpmcore's strings: it took the 10 strings before `luks1` and the 2 after
and refused any of `--use-random --key-size --hash --pbkdf`, but kpmcore's
UTF-16 strings are pooled (each once, whichever functions use it), and
the 2 after `luks1` were `luksFormat` and `FS::luks2::create`'s
`--use-random`. The replayed luksFormat was already kpmcore's: a
disassembly of the image's `FS::luks::create` shows `-s 512 --batch-mode
--force-password --type luks1 luksFormat` and nothing of luks2's. The
check now pins the library's sha256 (`IMAGE_SUMS`) and compares its
strings from `--batch-mode` to `--pbkdf` with the sequence read from it
(`KPM_LUKS_STRINGS`); every other check before the erase was then run on
the image's own files (extracted from the ISO's squashfs on Clementi) and
passed. Its other FAILs (the initramfs's crypttab, the `/tmp` tmpfs, the
NVRAM entry) followed from the install not running.

**Rehearsal 2 (2026-12-15, Chopin, from 7350d5c3)** got through the
partitioning, LUKS1, unpackfs, the fstab module (crypttab `luks-<U>
UUID=<U> none luks`), luksbootkeyfile, dracutlukscfg and `dracut -f -H
--kver 6.18.67-1mamba-x86_64` (the key file, `etc/crypttab`, the systemd
and crypt modules all in the image), then stopped at the script's own
check of the initramfs's crypttab: it wanted the fstab module's line
verbatim (`UUID=<U>`), but dracut 113's crypt module, host-only,
overwrites install_items' copy with its rewrite, `luks-<U>
/dev/disk/by-uuid/<U> none luks` ("The initramfs's crypttab", above; the
file being there at all rules out the other outcomes, since with no line
matched the module removes it). The check now wants exactly that line
(`initrd_crypttab_text`), and so do the rehearsal's log check and its
installed-system check (`want_initrd_crypttab`); the unit tests model
70crypt's filter. The rest of the later checks were read against the
image's tools: GRUB 2.16's grub-install writes `cryptomount -u %s` into
the EFI image's load.cfg and grub-mkconfig_lib writes `cryptomount -u
$uuid` (the checks take the UUID with or without dashes); `update-grub` is
`grub-mkconfig > /boot/grub/grub.cfg` (after a copy to `grub.cfg.old`);
grubcfg's `which dracut`/`which plymouth` find both (`/usr/bin/which` is
in the image), and its `rd.luks.key=/crypto_keyfile.bin` needs a systemd
mkinitcpio hook (the script already stops on any mkinitcpio.conf). No other
check changed. The passphrase prompts stay two: the initramfs's crypttab
keeps `none`. Its other FAILs (the NVRAM entry, the log's initramfs line)
followed from the stop.

**Rehearsal 3 (2026-12-15, Chopin, from c9cdb7dd)** installed
(`BKO-OPENMAMBA-INSTALL-OK`, the bootstrap's own checks all passed, / 755
at the install's end among them), and `mamba` booted with both typed
prompts (root's SSH 57 s after power-on). 42 `ok` lines: the layout,
fstab, crypttab, the swap file, GRUB (`set lang=en_US` in grub.cfg, the
grub-btrfs submenu `openmamba snapshots`), the ESP, the initramfs, the
user, ufw, no leak, bs1-adopt twice. One FAILed: "openmamba-postinstall: /
755, snapper's config root (640) and snapshot 1, /.snapshots 750", one
check that ANDed five conditions. The facts settle which: `ls -la /` shows
`dr-xr-xr-x` (555); the snapper list (`1 │ single │ │ ... │ root │ │ after
installation │ important=yes`) and `/.snapshots` (`drwxr-x---+`, stat's
750: the group bits are the ACL's mask) were as expected. The cause was the
check's expectation, not the replay: openmamba-postinstall's `chmod 0755 /`
(main.py) is undone at every boot by systemd 262's
`/usr/lib/tmpfiles.d/root.conf` (`z / 555 - - -`, upstream systemd's file;
`systemd-tmpfiles-setup.service`), so a stock openmamba runs with / 555.
The check is now eight, one condition each: / 555 root:root at boot;
root.conf's `z / 555`; `configs/root` 640 root:root; its `SYNC_ACL="yes"`
and `ALLOW_GROUPS="sysadmin"`; `SNAPPER_CONFIGS="root"`; `/.snapshots` 750
root:root; `/.snapshots`' ACL exactly
`user::rwx,group::r-x,group:sysadmin:r-x,mask::r-x,other::---` (read by
the guest's python3 from the xattr: the image has no getfacl); snapshot 1's
whole row (type single, user root, no cleanup, the description,
`important=yes`; `│` or `|` between columns). The bootstrap keeps its
install-time 755 check. The `mamba-nodrive` boot, which the stop skipped,
was read against the tools: `bs1-verify --unlock` prints `UNLOCK=attended`
for GRUB cryptodisk (as on the other Calamares rehearsals), and its
`no_leak` is the same as `mamba`'s; nothing changed there.

### Rehearsal 4 (2026-12-15, Chopin, from 5d94bcb3): PASS

`cmp-run.sh --reserve 8 12`, WORK_DIR `/mnt/bko-ram/openmamba-wt`, rescue
test image `backotter-live-linux-dev.20261214.846a1f2-amd64.img`. 59 checks
ok, 0 FAIL: the install (`BKO-OPENMAMBA-INSTALL-OK`) and its teardown; the
`mamba` boot (both typed prompts, the layout, LUKS1, the subvolumes, the
swap file, GRUB, the ESP, the initramfs, the eight postinstall checks,
`/.snapshots`' ACL, ufw, no leak) and two bs1-adopt runs (family A,
attended); the `mamba-nodrive` boot, `bs1-verify --unlock` printing
`UNLOCK=attended`, and no leak in /etc, /root, /var/log or /boot. The pass
deleted the bulk; the logs of runs 1-4 are in Chopin
`/bkoscratch/openmamba-wt/` (`rehearsalN.log`, `runN-workdir/`,
`run4-logs/`; the failed runs' disk images were deleted after the pass).

## Unverified (each is checked against the ISO or the rehearsal)

Resolved by reading the ISO (2026-12-15):

1. Calamares 3.4.3, kpmcore 26.08.3; the Python modules are upstream's but
   one line of displaymanager (above). The C++ modules are not compared
   with openmamba's package (its source wasn't read); kpmcore's LUKS1
   create was disassembled from the image's library (above), whose sha256
   the script pins, and the rehearsal checks the layout.
2. The key file is `/crypto_keyfile.bin` (luksbootkeyfile), put in the
   initramfs by dracutlukscfg's `install_items`; crypttab says `none`
   (fstab module, above), and so does dracut -H's rewrite of it in the
   initramfs (by-uuid; dracut 113's 70crypt, read 2026-12-15 after
   rehearsal 2), so the key file opens nothing at boot.
3. grubcfg writes `GRUB_ENABLE_CRYPTODISK=y` (the root is LUKS); LUKS1 is
   always pbkdf2 (kpmcore passes no `--pbkdf`), which GRUB opens.
4. `/boot/initramfs-K.img`; the kernel package's `%posttrans` rebuilds it
   and runs `update-grub` (no kernel-install).
5. The ESP at `/boot/efi`, `/boot` on the root (the fstab above).
6. The swap file: 512 MiB in `@swap` at `/swap/swapfile` (the fstab
   module's create_swapfile).
8. SELinux is disabled in the image's `/etc/selinux/config`.
9. No XFS (availableFileSystemTypes btrfs, ext4, f2fs, nilfs2), LUKS1 only.

Still open:

7. (Rehearsal 3: `41_snapshots-btrfs` ran cleanly in the chroot, "Found 1
   snapshot(s)", and grub.cfg has `submenu 'openmamba snapshots'`.)
   grub-btrfs: `grub-btrfsd.service` is enabled (with openmamba's drop-in,
   `ConditionPathIsDirectory=/.snapshots` and a menu refresh at start);
   what its submenu names, and whether `41_snapshots-btrfs` runs cleanly in
   the installer's chroot, the rehearsal shows.
10. Whether pkexec passes the live session's `LANG` to Calamares (the
    launcher's `pkexec env ...` names only DISPLAY, XAUTHORITY and XDG
    variables). The script assumes it does (`en_US.UTF-8`); if not,
    grub-mkconfig's `00_header` writes no `set lang=en_US` line into
    `grub.cfg` (the rehearsal's facts show which one the script made;
    rehearsal 3's grub.cfg has `set lang=en_US`, as the script assumes).
11. Whether the typed second prompt is reliable in QEMU (Plymouth's prompt
    on the screen, keys through the monitor). Rehearsal 3's `mamba` boot
    took it once.

## Next

bko-holt's support is in (46179224, "What bko-holt has"). Next: the
user's OK for a HoltTest guest ("HoltTest guest"), its HoltTest1 run and
the approval of its restore comparison (the host-only dracut change); the
key file's keyslot once os/mocaccino is merged; and the BackShot1 row
`bs-openmamba` in `bs1-all/rows.json` (lane g3, attended, two prompts per
typed boot), which waits for this branch's merge.
