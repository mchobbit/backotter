# bko-holt

One binary with two halves, for a system's disks (Linux, the BSDs, illumos,
Haiku; Redox and Sculpt OS from Linux):

- `bko-holt dump` writes a JSON description of the disk layout and boot setup
  to standard output: the `storage` and `boot` sections that
  `docs/design/stick-config.md` leaves to their own design doc.
- `bko-holt load` rebuilds the disks from that JSON, in stages, and has the
  archiver (rustic-bko) restore the files into them
  (`docs/design/layload.md`).
- `bko-holt report-bug` gathers what a bug report needs into one redacted
  file (see "Reporting a bug" below).
- `bko-holt recovery-key-file OUT` turns Ubuntu Core's recovery key, read
  from standard input, into the key file `cryptsetup open --key-file` and
  `load --key-file NAME=OUT` take (`src/snapcore.rs`).
- `bko-holt stick --json` reads the rescue stick's config partition (its
  machines' `system.json`) off the disk the system booted from, without
  mounting it, for bko-rescue (`src/stick.rs`, `src/fatfs.rs`;
  docs/design/holt-json.md, "bko-holt-stick").  Each machine's row says
  whether its system.json carries the disk layout (`layout`: present,
  left out and why, or none; open question 18), and since when its
  backups hold their own (`layouts_since`, a UTC time or null; open
  question 22; the api feature `layouts_since` says it is passed on,
  open question 32).  `image.holt_features` is the marker's copy of
  bko-holt's api `features` (open question 21).
- `bko-holt stick --copy INSTALL_ID OUT --json` reads it the same way (that
  machine's system.json only) and writes its disk layout to a new private
  file OUT for `load`: the `bko-holt dump` its system.json carries as
  `layout`, parsed from the bytes whose `.sha256` it checked and printed as
  dump prints it (`src/stick.rs`; holt-json.md, "bko-holt-stick-copy").
- `bko-holt --version --json` lists the dump schemas `load` reads
  (`dump_schemas`), which an image build copies into the stick's marker.
  `stick::schema_warnings` is the backup tool's write-time check against
  that marker: system.json's schema and its layout's (holt-json.md, open
  question 11), `snapshot_layout_missing` when the marker's
  `holt_features` lacks `snapshot_layout` or names none (open question
  21), and `layouts_since_missing` when it lacks `layouts_since` or names
  none (open question 32: such a bko-holt drops each machine's
  `layouts_since`).  `stick::room_check` is its room half: a system.json over
  `SYSTEM_MAX` (64 MiB), or one the partition can't take, is refused, and
  one that leaves no room for the machine's restore logs warns (open
  question 13; stick-config.md, "Room on the partition").
  `stick::stick_write` is what the backup tool calls: the whole file; else
  the whole file once only the machine's `system.prev.json` is removed
  (open question 44); else once both older copies are removed (open
  questions 19 and 24); else one without its layout (`layout_left_out`
  says why), so the stick still finds the backup, beside the older
  copies, else once they are removed; else nothing, the older copies
  removed (open question 16).  `stick::write_steps` gives each answer's
  steps in order.
- `bko-holt recovery-words OUT --json` checks a BackOtter recovery key, its
  words on standard input, and writes the repository password it stands
  for to a new private file OUT, for bko-rescue (`src/recoverycmd.rs`;
  holt-json.md, "bko-holt-recovery").
- `bko-holt luks-headers LAYOUT DIR --repo REPO --password-file FILE
  [--snapshot ID] [--json]` fetches the LUKS2 headers a dump kept
  (`storage.luks_headers`) from the backup, where the backup tool keeps
  them (`/.bko-holt/luks-headers/FILE` in the snapshot), into a new 0700
  DIR, each 0600 and checked against the dump's size and SHA-256, for
  `load --luks-header-dir DIR` (`src/luksfetch.rs`; holt-json.md,
  "bko-holt-luks-headers", open question 12).  load's restore leaves that
  directory and its files out of every tree, whatever the layout kept,
  and `/.bko-holt` when no raw
  volume is under it.
- `--repo-file FILE` instead of `--repo REPO` (`load`, `luks-headers`,
  `snapshot-layout`): a rest-server's address with its login, in a 0600
  file, given to the archiver in its environment and never on a command
  line or in a log (`src/repofile.rs`).
- `bko-holt snapshot-layout OUT --repo REPO --password-file FILE
  [--snapshot ID] [--install-id ID] [--json]` writes the disk layout a
  snapshot's own system.json carries (`/.bko-holt/system.json` in the
  snapshot, where the backup tool keeps it) to a new private OUT for load,
  checked as `stick --copy` checks the stick's.  A snapshot from before the
  backup tool kept one is `no_system_json`, so bko-rescue falls back to the
  stick's copy for it only (`src/snaplayout.rs`; holt-json.md,
  "bko-holt-snapshot-layout", open question 15).  load's restore leaves
  `/.bko-holt/system.json` out of every tree, and the opener's document a
  stick backup of stacked disks keeps, `/.bko-holt/source-open.json`;
  with no raw volume under `/.bko-holt`, all of it (`!/.bko-holt/**` and
  `!/.bko-holt`).
- `bko-holt rawpart-stage [--dev-dir DIR] LAYOUT DIR` is an online
  backup's staging step for raw GPT partitions (`src/rawpart.rs`;
  docs/design/gnome-os.md, GN3): each partition the dump LAYOUT takes raw
  (`raw_partition`, not an empty slot) copied sparse from
  `/dev/disk/by-partuuid/PARTUUID` to `DIR/PARTUUID.img`, checked against
  the dump's size and SHA-256, a line "PARTUUID BYTES SHA256" each; the
  caller bind-mounts DIR at `TREE/.bko-holt/rawpart` while it backs up
  TREE.  DIR is to be its own: one with any other `.img` file is refused
  before anything is touched, and an earlier layout's images are removed
  once the new ones are all staged (it needs room for both until then).
  load writes the images back
  (`raw-write --size --sha256`), zeros an empty slot, and leaves
  `/.bko-holt/rawpart` out of the tree.
- `bko-holt source open --disk DISK... [--key-file NAME=FILE]...
  [--altroot DIR] [--allow-uncovered] [--json]` opens a machine's internal
  disks offline and read-only, layer by layer (md RAID, LUKS, LVM with thin
  pools, ZFS, btrfs), and mounts its one installed system read-only at
  `/mnt/bko-src` by its own fstab and ZFS properties, for the rescue stick's
  backup or a dump to read; `bko-holt source close [--json]` closes it all
  again, last first, from the state file in `/run/bko-holt` (`src/source/`;
  holt-json.md, "bko-holt-source"; docs/design/stick-stacks.md, S2).  Every
  disk is set read-only (`blockdev --setro`) before any tool reads it;
  nothing is forced, resynced or replayed, and a journal or log that needs
  replaying, a LUKS volume only a TPM2, FIDO2 or clevis token opens, an
  array that needs `--force`, or an fstab, crypttab or mdadm.conf that can't
  be read stops it.  Root and Linux only.
- `bko-holt zfs-mount [-r] DATASET DIR` (illumos only; `src/load/zfsmount.rs`)
  mounts a ZFS dataset at DIR whatever its mountpoint says, which illumos'
  own `mount -F zfs` does for legacy ones only, and changes no property:
  how a backup (`-r`: read-only, no devices, setuid or exec) and load reach
  the boot environments that aren't booted.  `umount DIR` takes it off.  A
  dataset already at DIR is success; one mounted elsewhere, or anything else
  at DIR, an error.  Without `-r` it refuses under `BKO_HOLT_NO_COMMIT`.
- `bko-holt xfs-mount DEVICE DIR` (Linux; `src/xfslog.rs`) mounts the XFS
  on DEVICE at DIR read-only for a backup, so that what is read is its
  current state and nothing is written to DEVICE: a clean log
  (`xfs_logprint -t`) `ro,norecovery`; a dirty one (or one not known clean)
  from a throwaway device-mapper snapshot of DEVICE (copy-on-write in a
  sparse file under /run/bko-holt), where the kernel replays the log; one
  the kernel has mounted already, from that.  `umount DIR` takes the
  snapshot away too.  With no snapshot to be had (no dmsetup, losetup or
  dm-snapshot) it refuses (exit 1) rather than read stale files or write
  DEVICE.  An offline Tiny Hat dump's hint names it for an XFS whose log
  wasn't clean (THDATA, which Tiny Hat never unmounts cleanly); `dump
  --disk` reads such an XFS the same way, and refuses (`xfs_log`) when it
  can't.
- `bko-holt key-path TARGET KEY_FILE [--expect PATH] [--warn | --why-on-stdout]`
  (`src/keylink.rs`) prints KEY_FILE, a key file's path on the restored
  system, as that system reads it from the restored tree TARGET: every
  symbolic link on its path followed inside TARGET, as a chroot would
  (`..` stops at TARGET's root).  It refuses (exit 3, or 4 with a
  symbolic link on the path, the reason on standard error, `warning: `
  first with `--warn`, or on standard output with `--why-on-stdout`, for
  a script that decides only then whether it is a warning) a loop, a path that isn't there, one that isn't a
  regular file or leads under /dev, /proc, /sys or /run or through them,
  and one other than `--expect`'s.  load's boot stage runs
  it before each keyslot it adds of a restored key file (as
  `"${BKO_HOLT:-bko-holt}"`: exec gives a key step `BKO_HOLT`); it reads
  only (docs/design/crypttab-key-link.md).
- `bko-holt ro-mount [-t TYPE] DEVICE DIR` (Linux; `src/rolog.rs`) is
  the same read-only mount for an XFS, ext3, ext4 or btrfs (TYPE: blkid's
  unless given), so that what is read is its current state and nothing is
  written to DEVICE: one cleanly unmounted (`xfs_logprint -t`; `dumpe2fs
  -h` without `needs_recovery`, `orphan_present` or orphans; `btrfs
  inspect-internal dump-super`'s `log_root` 0) with the options that replay
  nothing (`norecovery,nouuid`, `noload`, `rescue=nologreplay`); any other
  from a throwaway device-mapper snapshot of DEVICE where the kernel
  replays the log; one the kernel has mounted already, from that.  `umount
  DIR` takes the snapshot away too.  With no snapshot to be had (no
  dmsetup, losetup or dm-snapshot; a btrfs over several devices or of
  unknown devices; an ext journal on another device, or one whose journal
  device isn't known: no dumpe2fs answer) it refuses (exit 1).
  A dump's `backup_sources` hint names it for every such filesystem a
  backup mounts itself (`ABRoot`'s init LV and other root, SteamOS's other
  slot, Ubuntu Core's partitions, openKylin's noauto /backup), beside the clean-log `options`, as the
  state may change between dump and backup; its last word is the mount
  point, which a backup mounting elsewhere replaces with its own.  dump's
  own mounts of those filesystems go the same way, and leave one unread
  with a warning coded `fs_log` (the section's `warning_codes`) when no
  snapshot can be had.

```
sudo bko-holt dump > layout.json
bko-holt dump --compact | jq .storage.topology

bko-holt load layout.json --map vda=/dev/sdb                  # plan: writes nothing
bko-holt load layout.json --only status --map vda=/dev/sdb
bko-holt load layout.json --map vda=/dev/sdb --erase /dev/sdb \
    --repo /srv/backup --password-file /run/pw --through close --commit
bko-holt load layout.json --map vda=/dev/sdb --fit-largest 5   # onto a smaller disk
bko-holt load layout.json --map vda=/dev/sdb --fit vda=fill  # grow / to fill a bigger disk
```

`dump` takes every disk it finds, a backup drive or rescue stick that is
plugged in too, and `load` then wants a disk for each: it refuses before it
writes anything.  Name the system's own disks with `--only-disk` (or the others
with `--exclude-disk`) when you make the dump; once the PC is dead it is too
late for that.

`dump` refuses to run (exit 3) on a system it doesn't support, and `load`
refuses a layout from one.  The list (`src/osrel.rs`, by os-release's `ID` and
`VERSION_ID`, or uname's where there's no os-release) is:

- Linux: Debian 12 and 13 (Proxmox VE 9 on it, ZFS root; TrueNAS CE 25.10 on 12, its boot environments;
  antiX 26.1 on 13, runit and legacy BIOS, docs/design/antix.md;
  MX Linux 25.3 and 25.4 on 13, sysvinit, LUKS2 / and /home, docs/design/mx.md;
  VitruvianOS (V\OS) 0.7.0 on 13, its trixie build, by Debian's own os-release, restored in HoltTest1 on UEFI and ext4, no real machine yet, docs/design/vitruvian.md;
  Voyager 13.7 on 13, by Debian's own os-release, not tested itself, docs/design/voyager.md),
  Debian 14 (forky; while it is testing, by VERSION_CODENAME=forky with no VERSION_ID, which sid in forky's cycle shares; docs/design/debian14.md), Devuan 6,
  Peppermint OS (Devuan excalibur) (its Devuan edition only, by VERSION_CODENAME;
  `src/load/peppermint.rs`), Ubuntu 24.04 and 26.04
  (Voyager 26.04.1 on 26.04, by Ubuntu's own os-release, not tested itself, docs/design/voyager.md), Linux Mint 22,
  Linux Mint 27 (Ubuntu 26.04 underneath with initramfs-tools; live-installer's
  encrypted install: LUKS2 ext4 / without LVM, ext4 /boot, a swapfile; docs/design/mint27.md),
  LMDE 7 (Linux Mint Debian Edition: Debian 13 underneath, GRUB in EFI/debian; live-installer's encrypted install:
  LVM inside LUKS2, ext4 /boot; not LMDE 6; docs/design/lmde.md),
  SparkyLinux 8 (Debian 13 underneath, its Calamares encrypted install: /boot inside LUKS1; docs/design/sparky.md),
  Pop!_OS 24.04, Vanilla OS 3, Zorin OS 18, KDE neon 24.04, AnduinOS 2, elementary OS 8, TUXEDO OS 24.04, Arch Linux, CachyOS, Artix Linux, Omarchy,
  EndeavourOS, Manjaro, Garuda Linux, BigLinux, Alpine Linux 3, AerynOS, Solus 4, Void Linux (also on a ZFS root with ZFSBootMenu, its boot environments), Chimera Linux,
  Parrot OS 7 (any 7.x, Debian 13 trixie underneath; its Calamares install, LUKS1 with /boot inside, btrfs @ and @home; docs/design/parrot.md),
  KaOS (dinit, dracut, Limine; docs/design/kaos.md), Obarun Linux (66, mkinitcpio, GRUB; docs/design/obarun.md),
  Nitrux 7 (its Calamares layout with UEFI boot, NX Overlayroot on or off: the real XFS root read
  where overlayroot mounts it, never the tmpfs upper, restored with nothing regenerated;
  refused while NUTS applies an update; `src/nitrux.rs`, `src/load/nitrux.rs`, docs/design/nitrux.md),
  Gentoo Linux, MocaccinoOS (luet, mocaccino-dracut, GRUB from a LUKS1 root), PikaOS 4, Kali Linux, KDE Linux (its testing edition, RootFSv3 with etc-mstack only, `src/sysupdate.rs`,
  docs/design/kde-linux.md), SteamOS 3 (any 3.x; its two A/B slots, `src/steamos.rs`,
  docs/design/steamos.md), GNOME OS 51 (its systemd-sysupdate A/B `/usr`,
  erofs on dm-verity, as raw GPT partitions, `src/sysupdate/gnomeos.rs`;
  `load` by `src/load/gnomeos.rs`, the root's LUKS2 header kept; `master`,
  50 and 52 refused; docs/design/gnome-os.md), Fedora 44 and 45, Ultramarine 45 (a Fedora 45 remix, its Anaconda install; docs/design/ultramarine.md), Nobara 44 (a Fedora 44 remix, its Calamares install; docs/design/nobara.md), Bazzite 44 and 45, Aurora 45, Rocky Linux 10, AlmaLinux 10 (Rocky 10's EL10 base, shim in EFI/almalinux; docs/design/alma.md), CentOS Stream 10 (the EL10 base, shim in EFI/centos, three LUKS2 partitions without LVM; docs/design/centos.md), Mageia 10 (urpmi, GRUB 2 without shim, docs/design/mageia.md), PCLinuxOS (any VERSION_ID, which is the year; Red Hat's nash mkinitrd, GRUB 2 without shim; its root not on LUKS, LVM or md, docs/design/pclinuxos.md), OpenMandriva Lx ROME (any VERSION_ID, which follows the rolling snapshot, with VERSION_CODENAME=rome, not Rock; GRUB 2 without shim, dracut with libarchive's bsdcpio; docs/design/openmandriva.md), openSUSE
  Tumbleweed, openSUSE Leap 16, openSUSE MicroOS and Aeon (transactional-update, any snapshot: their own boot arm,
  docs/design/aeon.md), NixOS 26.05 and Guix System (no VERSION_ID; its store GRUB-less, docs/design/guix.md),
  Slackware 15 (and -current, by its VERSION_CODENAME, at VERSION_ID 15.0 or
  16.0 and on x86_64 only; any other development tree refused,
  docs/design/slackware.md), Qubes OS 4.3 (dom0, `src/qubes.rs`; 4.2 and
  older refused),
  openmamba (rolling, any snapshot: its Calamares install, LUKS1 root with
  /boot, btrfs @ subvolumes and snapper, host-only dracut; docs/design/openmamba.md),
  Ubuntu Core 24 (`src/snapcore.rs`), Tiny Hat 1 (1.0.7
  and later, x86_64, and the 32-bit i686 image offline only, restored from
  the 64-bit rescue image: a written image whose backup is its three partitions,
  TINYHAT, the ESP and THDATA, `src/tinyhat.rs`; live, or offline by `dump
  --disk` from the rescue system, docs/design/tinyhat.md), Puppy Linux
  TrixiePup64 Wayland 2606 (a UEFI frugal install, PUPMODE 12 live: its
  backup is its ESP and the ext4 holding the sfs files and the save folder,
  `src/puppy.rs`; live, or offline by `dump --disk`, docs/design/puppy.md),
  ZimaOS 1.8 (1.8.x, UEFI: the installer's eight partitions with their
  fixed PARTUUIDs, p1-p6 raw and the overlay and data ext4s as files, p7
  raw too offline; restored to the dump's exact table, only p8 resized by
  --fit, no grub-install or initramfs, `src/zimaos.rs`, `src/load/zimaos.rs`;
  live, or offline by `dump --disk`, docs/design/zimaos.md),
  EasyOS 7.5 (7.5.3 checked, the amd64 drive image as installed, the
  session on the drive, not in zram: its backup is the image's FAT and the
  ext4 holding the working directory, `src/easyos.rs`; live, or offline by
  `dump --disk`, docs/design/easyos.md),
  deepin 25 (its immutable system as the installer makes it, with UEFI
  boot, encrypted or not: ostree checkouts and layers on `/` and
  `/persistent`, taken as they are on disk and restored verbatim, nothing
  regenerated; refused while it is writable, or a deploy, a merge or a
  cleanup isn't finished; live, or switched off through `bko-holt source
  open` (the rescue stick's own backup calls that for every deepin, and
  keeps an encrypted one's LUKS2 header); a LUKS volume that crypttab opens with a
  key file needs its header kept or `--key-file`, as `load` makes no keyslot
  of a file in deepin's layers; `src/deepin.rs`, `src/load/deepin.rs`,
  docs/design/deepin.md), and openKylin 3.0 (3.0 SP1 checked:
  kylin's ostree with its own overlays, on LVM inside an SM4 LUKS2
  container, or on plain GPT partitions from its installer's custom
  mode: XFS physical root, btrfs /data, ext4 /srv and noauto /backup;
  docs/design/openkylin.md, openkylin-custom.md);
- ostree (image-mode) systems among them: Bazzite 44 and 45, Aurora 45,
  Fedora's atomic desktops at 44 and 45 (Silverblue and Kinoite, which say
  `fedora`; `dump` takes any Fedora with an `OSTREE_VERSION` at those
  releases, but only Kinoite has been looked at), and openKylin 3.0, told apart
  by ostree's own markers (`src/ostree.rs`).  None of these at 45 has been
  restored yet (docs/design/bazzite45-aurora.md, P3).  `dump` refuses the
  same images when bootc's own composefs backend installed them, not ostree
  (`/` is mounted from a composefs image by its digest), whatever os-release
  says: that backend can require fs-verity, which a backup doesn't keep.  `load` version 1 refuses
  some of their layouts: BIOS boot, LUKS and LVM unless the system is
  openKylin (whose update-initramfs makes its own initramfs under
  /boot/ostree), no
  separate /boot, composefs `verity` or `signed` ("What load does" below);
- ABRoot v2 (Vanilla OS 3, `src/abroot.rs`): two read-only roots on LVM
  thin LVs, the init LV with both roots' kernels, /var and /etc's overlay.
  `dump` reads the root that isn't running and the init LV through its own
  read-only mounts and lists them in `storage.backup_sources` with the
  mount the backup must make (`from: null`); `load` makes the thin pool by
  `lvcreate` and regenerates nothing at boot.  It refuses ABRoot v1, layouts
  without thin provisioning, BIOS boot and a dump taken during an upgrade
  (docs/design/vanillaos.md);
- SteamOS 3 (`src/steamos.rs`, `src/load/steamos.rs`): two A/B slots on
  eight GPT partitions found by partlabel (the ESP, and per slot an efi
  partition with its GRUB and partsets, a btrfs rootfs read-only by the
  top level's `ro` property, and a var), and home.  `dump` reads the other
  slot through its own read-only mounts and lists all eight in
  `storage.backup_sources`, the other slot at `/var/mnt` with the mount a
  backup must make (`from: null`; `bko-holt ro-mount` for its btrfs and
  ext4); `load` mounts the same tree, writes each rootfs through
  `compress-force=zstd`, regenerates nothing at boot (every PARTUUID and
  fsid is kept), checks that the partsets, each slot's GRUB and the boot
  records agree in the restored tree, and sets each rootfs's `ro` back as
  it was.  It refuses dm-verity, a pending factory reset, dirlock
  (fscrypt) policies, two rootfs of one fsid, a dump taken while an update
  was written, BIOS boot, `--new-uuids`, `--fit`, `--fit-largest` and
  `--new-machine`, and another used disk unless `--leave-out-disk` names
  it.  Tested: SticTest1 and HoltTest1 on its guest `steamos3` (Chopin
  and Cinqcent, 2026-12-14), and BackShot1 on real hardware (x13,
  2026-12-15: 3.8.14 in A, 3.9.8 in B, both slots booted); no HoltTest2 or
  GuestTest2 run yet (docs/design/steamos.md, S6-S10);
- FreeBSD 14 and 15, HardenedBSD 15, GhostBSD 26, MidnightBSD 4
  (`src/other/freebsd.rs`; MidnightBSD runs FreeBSD's bko-holt; dump
  and restore PASS on 4.1 guests, UFS and ZFS: docs/design/midnightbsd.md),
  NetBSD 11, AlpineBSD 1 and OpenBSD 8 (`labelled.rs`), DragonFly 6
  (`dfly.rs`; on MBR and GPT disks: below), OmniOS and OpenIndiana Hipster (illumos, `illumos.rs`;
  OpenIndiana has no os-release, so its `/etc/release` stands in) and Haiku
  (`haiku.rs`): built for and run on each system itself.  FreeBSD 14 and
  later call an NVMe disk `nda0`, and an fstab from FreeBSD 13 may still
  have `/dev/nvd0p2`, which `/dev` has as a link to `nda0p2`: the dump gives
  such a line the partition the link leads to, and the restored fstab keeps
  the name it had.  So the ESP that such a line of a ZFS system mounts is
  made anew and its files are restored, as on every other FreeBSD PC; from
  an older dump it is a raw copy, which also kept its OEM name and boot
  code, DOS attributes, creation times and directory order.  For an older
  dump, which gives those lines no device,
  `load` takes `nda0p2` for `/dev/nvd0p2` only when the dump shows that the
  kernel had such a name mounted, that `nda0p2` is on its disks and that
  `nvd0p2` isn't; else the line stays without a device, as before.  Such a
  dump doesn't say whether a UFS had a `.snap`, and the plan notes it.  (Also
  `sdda0` and `mmcsd0`; MidnightBSD's kernel calls the disk itself `nvd0`.)
- Redox and Sculpt OS (`offline.rs`), which can't run it: `dump --disk DEV`
  reads them off their disks from Linux, and `load` rebuilds them from Linux.
  Their images boot with BIOS and with UEFI (Secure Boot off): the dump lists
  what the disks boot with (`firmware.boots`), and `load` writes back both
  boot areas.

HoltTest1All round-trips each whole machine (`testvm/holttest1d/README.md`
has which pass; Bazzite's are `kinoite44` and `kinoite45`, its Kinoite base, and BackShot1
is its test on real hardware; Chimera's are `chimera`, `chimera-uefi` and
`chimera-zfs` in HoltTest1Obscure, and BackShot1 ran it on the Thinkpad with
root on ZFS; Gentoo's are `gentoo`, the first Thinkpad's OpenRC install in small,
and `gentoo-systemd`, LVM on LUKS, in HoltTest1G (passed 2026-11-12, and
2026-12-26 with docs/design/gentoo-finish.md's GF1), and BackShot1
passed on the first Thinkpad (OpenRC, LVM) and twice on the A100 (systemd
with LVM on LUKS2, `gentoo-2.18-20261127-203852`; OpenRC on btrfs,
`gentoo-2.18-20261201-140722`).  Since GF1-GF8 (HoltTest1 passed on their
guests, 2026-12-26 and 27) `load` also puts dracut's image's mode and owner
back (`DRACUT_ONE_IMAGE_KEEP_MODE`), remakes the initramfs on the ESP for
installkernel's `bls` layout under systemd-boot (only this machine's
entry token's entries; a reinstalled ESP is refused), keeps the prebuilt
`generic-uki` of the `uki` layout as restored, remakes ugrd's images in
the chroot (tried on `gentoo-ugrd`, not yet on a real machine), and
reads, checks and re-keys OpenRC's `/etc/conf.d/dmcrypt` volumes
(`storage.dmcrypt`); it refuses on Gentoo a ZFS root, split-usr, Secure
Boot with the owner's own keys and no shim, a missing ESP that fstab
names, genkernel, an unknown generator, and dracut- or ukify-made UKIs,
and notes a musl CHOST as untested.  Their guests, `gentoo-btrfs`,
`gentoo-sdboot`, `gentoo-uki`, `gentoo-luks` and `gentoo-ugrd`, are in
HoltTest1G but held: built, not published (docs/design/gentoo.md, "Status");
Solus's is `solus49` in HoltTest1Obscure, ext4 under Secure Boot with its ESP at /boot and out of fstab: `dump` refuses until the ESP is mounted (`clr-boot-manager mount-boot`), `load` keeps clr-boot-manager's shim, systemd-boot, kernels and entries from the restored ESP and makes only the NVRAM entry; Slackware's are `slackware15`, LILO in the MBR with the huge kernel and no initrd, and `slackware15-uefi`, ELILO in `EFI/Slackware` with mkinitrd's initrd on XFS, in HoltTest1Obscure (not run yet; golden plans from live dumps): `load` reruns `lilo` on a copy of lilo.conf with root= by name, or remakes the initrd and copies it to the ESP, and restores onto disks that keep the source's device names (Slackware -current too, by its VERSION_CODENAME, with geninitrd's `/boot/initrd-VERSION.img`: the Thinkpad's pinned snapshot, `bs1-slackware-current` in the corpus); AnduinOS's is `anduinos2` in HoltTest1U, Btrfs
under Secure Boot, whose MOK-signed GRUB `load` keeps from the restored ESP;
KDE neon's is `neon24` in HoltTest1U, ext4 under Secure Boot through shim in
`EFI/neon`: `load` runs `grub-install --bootloader-id=neon` and `update-grub`
(BackShot1 passed on the Thinkpad, installed by `neon-bootstrap.sh`);
elementary OS's are `elementary8`, distinst's layout (ext4 / on LVM, VG
`data`) under Secure Boot through shim in `EFI/ubuntu`, and
`elementary8-luks`, the same LVM on LUKS2 with an ext4 /boot, in HoltTest1U:
`load` runs `grub-install --bootloader-id=ubuntu` and `update-grub`
(registered, not yet run to a PASS; docs/design/elementary.md);
TUXEDO OS 24.04's is to be registered (docs/design/tuxedo.md): ext4 on LVM
(VG `system`) inside LUKS2 with an ext3 /boot, shim in `EFI/tuxedo` and as
the fallback loader in `EFI/BOOT`: `load` runs `grub-install
--bootloader-id=tuxedo` (Ubuntu's, which renews the fallback) and
`update-grub`;
PikaOS's are `pikaos4`, XFS with rEFInd's NVRAM entry, and `pikaos4-luks`,
Btrfs on LUKS2 booted from the fallback path, in HoltTest1Obscure: `load`
rebuilds booster's initramfs and keeps rEFInd's files; Kali's is `kali` in HoltTest1Obscure, UEFI GRUB with no shim on ext4, which `load` reinstalls as Debian's; Proxmox VE's are `proxmox9`, ZFS root on one disk, and `proxmox9-mirror`, a mirror with an ESP on each disk, in HoltTest1D: `dump` reads proxmox-boot-tool's unmounted ESPs, `load` formats them with their volume IDs and has `proxmox-boot-tool init` and `refresh` rebuild them; TrueNAS CE's are `truenas25`, UEFI with three boot environments, and `truenas25-mirror`, BIOS on a mirrored `boot-pool` beside a data pool `load` leaves alone, in HoltTest1D: `dump` backs up the inactive boot environments too, `load` recreates every one read-only as it was and reinstalls TrueNAS's GRUB on each disk and ESP; Garuda's is `garuda`,
beside EndeavourOS and Manjaro, GRUB on btrfs with dracut through
garuda-dracut-support, whose `dracut-rebuild` `load` runs, and snap-pac's
snapper snapshots restored as shared ones; BigLinux's is `biglinux`, beside
them too, GRUB under its own `EFI/BigLinux` id on btrfs, whose Timeshift
snapshots at the top level are outside the backup and not made, and whose
/boot `load` leaves uncompressed, as BigLinux's installer does; Vanilla
OS's is `vanilla3` in HoltTest1Obscure, ABRoot on a thin pool under Secure
Boot, whose restored disk boots root B by default and A from GRUB's
"Previous State (A)", each as the source did; openSUSE Leap 16's is
`leap16` in HoltTest1Obscure beside `tumbleweed`, Btrfs with snapper's
snapshots and SELinux enforcing, under Secure Boot through SUSE's shim in
`EFI/opensuse`: `load` keeps the restored ESP's shim and signed GRUB, runs
dracut and `grub2-mkconfig` and makes the NVRAM entry; Void's are
`void-musl` and, on a ZFS root booted by ZFSBootMenu with two boot
environments, glibc's `void-zbm` and `void-zbm-enc`, the latter under
native encryption with its key file in each initramfs, in HoltTest1V:
`dump` backs up the inactive boot environment too, `load` recreates both
(the clone as a full copy), takes the passphrase by `--key-file`, rebuilds
the default one's initramfs, installs no loader and makes both NVRAM
entries; docs/design/zfsbootmenu.md).  Build it static
(`RUSTFLAGS="-C target-feature=+crt-static -C llvm-args=-unroll-runtime=false"
cargo build --release --target x86_64-unknown-linux-gnu`; "Building" says why
the second flag) to run it on musl systems such as Alpine and Void
too; on the other systems, build it there
(`testvm/holttest1d/build-holt.sh PLATFORM`: it needs nothing but Rust 1.95).
Run both as root: partition tables, superblocks and LVM/ZFS labels are read
from the devices themselves.  As another user `dump` falls back to udev's
database and says so under `warnings`; `load` won't plan from such a dump.
`dump` prints its warnings on standard error too, after the layout, with exit
0; those that say `load` refuses the dump are also under `restore_refused`.

On a system other than Linux, `dump` reads the disks through the system's
own names for them (kern.disks, hw.disknames, diskinfo, /dev/disk) and its
own tools for what only they know (dumpfs -m's newfs command, disklabel's and
disklabel64's text, GEOM labels, HAMMER2's PFSs, wedge names), and keeps the
boot areas that no file holds byte for byte (the MBR's code, FreeBSD's
freebsd-boot, a BIOS boot partition, an ESP nothing mounts).  One it can't
read whole (a bad sector), or an ESP too big to keep, is left out with a
warning, and `load` refuses unless `--accept-empty` names it (an ESP too big
only on FreeBSD, DragonFly, Haiku, Redox and Sculpt OS, whose restore puts no loader on
it; elsewhere `plan` has a note).  `load` writes
the partition table itself (`bko-holt write-table`: GUIDs, names and
attributes exactly, and those boot areas), then gives each system's tools
what they printed (disklabel -R, disklabel64 -R -B, newfs, newfs_hammer2,
mkfs -t bfs, zpool create), installs boot blocks from the rescue system's own
(installboot, makebootable), and restores with rustic-bko built for that
system.

DragonFly's `dumpfs -m` prints neither the bytes per inode (`-i`) nor the
cylinders per group (`-c`) of a UFS.  Where newfs's defaults would give other
cylinder groups than the source's, `load` works those options out from the
groups and inodes in the dump (`src/other/dflynewfs.rs`), and `plan` has a
note where they can't be the same: the new UFS then gets at least as many
inodes, if newfs can make so many.

On FreeBSD and MidnightBSD `load` makes no UEFI boot entry in the PC's
firmware, as it does on Linux.  A PC without an entry for the restored EFI
partition starts its `EFI/BOOT/BOOTX64.EFI`, which their installers write; if
the backup has none, the boot stage warns and gives the `efibootmgr` command.
If the EFI partition came back without any loader, it says that instead.
`load` there writes zeros over the start and the end of each new partition,
and with `--erase` over the end of the disk too: ZFS, GELI and GEOM keep
labels in those places, and an old pool or an old request for a passphrase
would come back with the new system.

FreeBSD, HardenedBSD, GhostBSD and MidnightBSD, for UFS and for what GEOM makes
of the disks (`src/other/geom.rs`, `src/load/ufsid.rs`; for ZFS see `load`'s part
below):

- A UFS comes back on a partition of a GPT, on a slice of an MBR, or on a whole
  disk without a table, with the settings that `dumpfs -m` and `tunefs -p`
  print, its label, and its ID, so an fstab line may name it in any of GEOM's
  ways: the partition itself, gpt/, gptid/, ufs/ (UFS1 and UFS2), ufsid/,
  label/, msdosfs/, ext2fs/ or diskid/.  newfs draws a new ID, and no tool of
  FreeBSD's sets one: `bko-holt ufs-id` writes it into the superblock and its
  copies.  Where that fails, the restore stops only if fstab names the ID;
  otherwise it warns.  A restore onto a second disk with the old disk still in
  the PC gives both the same ID (and the same labels), so FreeBSD may mount the
  old one: take the old disk out before the first start.
- A UFS's soft-updates journal (`.sujournal`, FreeBSD's default) is made anew by
  `newfs`, with `newfs`'s own size, and the backup's copy isn't restored: put
  over the new one while the kernel writes to it, it can spoil other files.
  When you restore a UFS by hand, leave it out too (restic: `--exclude
  /.sujournal`; rustic: `--glob '!/.sujournal'`).
- GELI, glabel and UFS may be on a partition or on a whole disk (`geli init
  /dev/da1`, then `newfs /dev/da1.eli`), and fstab may name what is inside by
  its label.  The key files are those that loader.conf and rc.conf name for a
  provider in `geli_devices` or in fstab.
- A UFS or a FAT that was mounted when the dump was made, though fstab has no
  line for it, is mounted at that place for the restore too, with a note.
- A file system that a later mount covers isn't in a backup: `dump` warns.  Nor
  are files in a directory that another file system is mounted on, and `dump`
  doesn't see those: look for them with that file system unmounted.
- A path may have up to 1,023 bytes on FreeBSD, UFS or ZFS.  One longer than
  about 1,000 fits the running system, but not below another directory.  A
  backup that reads the files below one names such a file as one it couldn't
  read, and doesn't have it; a restore stops at it below `/mnt/bko-target`
  (`load --target /t` leaves it more room).
- Snapshots of a UFS (`mksnap_ffs`, `dump -L`) aren't made again.  A backup
  that has them holds each as an ordinary file with all that the UFS held when
  it was made, and it comes back as that: `dump` and `plan` warn of them, for
  the room they take.
- A line by diskid/ holds the old disk's serial number, which a new disk
  hasn't: `dump` and `plan` warn that the restored system may stop in
  single-user mode until that line is changed.
- fstab, rc.conf and loader.conf come back as they were.  A line that names a
  partition by its disk (`/dev/ada0p2`, as FreeBSD's installer writes for UFS)
  finds nothing when the new disk is of another kind (SATA's ada, NVMe's nda,
  USB's and SCSI's da, virtio's vtbd): `plan` warns, and the lines have to be
  changed before the first start.  It warns of settings in rc.conf and
  loader.conf that name a disk too (`geli_devices="ada1"`).  GPT labels
  (`/dev/gpt/...`) hold on any disk.
- A line of fstab that wasn't mounted when the dump was made (`noauto`, say)
  isn't mounted for the restore either: what the backup has at that place
  belongs to the file system below it.  Its own files aren't in the backup.
  Where another disk was mounted by hand at that line's place, that disk gets
  its files back there, though the line's own disk was missing.
- A UFS or FAT that nothing had mounted (another FreeBSD's on the same disk, a
  data disk), or a GELI provider that wasn't attached, is in no backup of files
  and is made anew, empty.  `dump` and `plan` both warn of each by name.
- What another system has on the disk (Linux's ext4, btrfs, XFS, LUKS and LVM,
  Windows' NTFS) comes back as an empty partition of the same place, size and
  type: a backup made on FreeBSD hasn't its files, and FreeBSD can't make it.
  `dump` and `plan` warn of each by name: back it up from its own system.  With
  something mounted by FUSE (as ntfs-3g does for NTFS), the dump can't say from
  which device: the warnings, and `load`'s refusal below, then say that such a
  partition may be the only copy, not that the backup lacks it.  One
  that FreeBSD had mounted (ext4 by `ext2fs`) is refused, unless
  `--accept-empty NAME` leaves it out.
- Onto the source's own disk, `load` refuses to erase the only copy of any of
  those (what another system has, a UFS or FAT that nothing had mounted, a GELI
  provider that wasn't attached) before it writes anything, unless
  `--accept-empty NAME` says that it may go.  A UFS, FAT or GELI provider that an
  earlier restore made there is asked about too, since it looks the same.
- A partition in which `dump` recognises nothing, and that nothing had mounted,
  comes back empty too.  Where it isn't blank, `dump` and `plan` warn of it, by
  name where its first bytes say what it is (Windows' BitLocker and ReFS,
  Apple's APFS and HFS+).  Onto the source's own disk, `load` refuses to erase
  it, unless `--accept-empty NAME` says that it may go or its place is blank.
  A partition whose type holds no files (boot code, swap, the reserved ones of
  Microsoft and of ZFS) is neither warned of nor refused.
- What has no UUID (a GELI provider, a partition in which `dump` recognised
  nothing) is looked for only on its own disk.  Where `--map` swaps two disks,
  `load` knows that disk by its serial number or WWID.  Where the dump or the
  disk has neither (some virtual disks and USB adapters), only the disk that
  `--map` gives to the source disk of that name is searched, so the only copy
  on the other one is erased with the plan's warning alone.
- What GEOM stacks on the disks isn't made again, GELI and glabel apart: a
  volume of gmirror, gstripe, gconcat, graid, gjournal and the like, and the
  partitions of a BSD disklabel, in an MBR slice (`ada0s1a`) or on a bare disk.
  With `/` on one, `dump` warns and `load` refuses the layout before it writes
  anything.  With another mount that fstab makes at each start on one, `load`
  refuses too, unless `--accept-empty NAME` (mirror/data, ada1s1a) names it:
  its files then go into the file system above, and its line in fstab has to be
  changed before the restored system starts.  With one mounted by hand or by a
  `noauto` line, both warn.

bko-holt never copies file data itself.  `load`'s `restore` stage runs
rustic-bko with `RUSTIC_STRICT_EXIT=true` (its `--strict-exit`, from
0.11.4+backotter.8; an older one ignores the variable, and the plan refuses
it, as it does one without `--target-metadata`), so a restore that couldn't
set metadata or make a special file exits 1 and fails the stage, as
restic-bko's would; without `--repo`, run `--through mount`, restore by
hand, then `--only boot`.

## What dump reports

- `host`, `os`, `firmware`: hostname, DMI, kernel, BIOS or UEFI, Secure Boot.
- `storage.topology`: the device stack as a tree, for people to read.
- `storage.disks`, `md_arrays`, `dm_devices`, `loop_devices`,
  `other_devices`: every block device with its size, sector sizes, model and
  serial, `/dev/disk` links, holders and slaves; its partition table read off
  the disk (MBR with logical partitions, or GPT with both headers' CRCs, the
  backup's position, and protective/hybrid MBR); each partition merged with
  the kernel's view; the MBR's boot code (GRUB 2's boot.img and whether its
  core.img is in place); and what each device holds (`content`).  A disk or
  md array that holds a filesystem, swap, a RAID member, a PV or a LUKS
  container itself, over what an older GPT left, is in the dump with that
  and no table (`src/wholedisk.rs`; docs/design/holt-json.md, "What a disk
  holds itself").
- `content` is parsed from the superblocks: ext2/3/4 (feature names as
  dumpe2fs prints them, the RAID stride and stripe width, and the size of the
  orphan file; what `load` does with that: docs/design/layload.md, "The size
  of ext4's orphan file"), XFS (as
  mkfs.xfs/xfs_db name them, when it was made, and external log devices),
  btrfs, FAT, exFAT, NTFS, JFS, ISO9660, swap (and hibernation images), LUKS1/2 (cipher, sector
  size, KDF, data offset; never salts or digests), LVM PVs, md 0.90/1.x
  members, ZFS vdevs.
- `storage.lvm`: each volume group from its PVs' metadata (extents, PVs,
  LVs and their segments), tied to the devices.
- `storage.softraid_volumes` (OpenBSD): each softraid volume `bioctl
  softraid0` lists, as a virtual disk with a disk's MBR, disklabel and
  partitions, and under `softraid` its level, chunks, what unlocks a CRYPTO
  one (passphrase or key disk) and its KDF rounds, read off the chunk's
  softraid metadata; its chunk's disklabel partition says
  `softraid_volume` (`src/other/softraid.rs`).
- `storage.zfs`: pools from their vdev labels (works for exported pools),
  `/etc/zfs/zpool.cache`, and, for imported pools, properties (and those set
  locally), features, the whole vdev tree (log, cache, spare, special and
  dedup vdevs too) and datasets with every local and received property;
  each imported pool's `size`, `allocated` and `free` in bytes (RT10m).
  A pool of the labels that isn't imported is in no backup, and `load`
  refuses the dump: `dump` warns of it, with its devices and disks, what
  else uses or may use them, and the ways out: import it, without mounting
  it at first (or back it up another way, where a backup of the system
  hasn't a pool's files or `load` can't make it there again), leave its
  disks out, or clear its labels, each only where nothing is lost by it
  (`src/report/zfs.rs` `idle_pool_warnings`).  A device that the pool lost
  and that holds something else now may still have its labels at the end
  (`mke2fs` leaves them there): imported, the pool would take it back and
  write over that, so what is there is to be saved first.  It is known by
  those labels, as the pool's others name only the top-level vdev they are
  of, and a former cache or spare device's doesn't say whose it was.  A pool
  with an imported one's name is said with the same care, to be imported
  under another.
  On FreeBSD and MidnightBSD each dataset also has its `quotas` for users,
  groups and projects and its `allow` (what `zfs allow` lets others do),
  which `zfs get all` doesn't list, by number, and one that isn't mounted
  its `objects`, how many files and directories it holds
  (`src/report/zfs_rules.rs`).  `dump` warns and names the datasets it couldn't
  ask: one whose key isn't loaded, and one on which `zfs` failed.  On Linux and illumos the quotas and `allow`
  aren't recorded and don't come back: set them by hand after a restore.  On
  Linux `dump` warns where there are any, and names what it couldn't check: a
  dataset whose key isn't loaded, one on which `zfs` failed, and what isn't
  answered after 20 seconds in all.  On illumos nothing says so.
  A pool's own dataset has `usedbysnapshots`, what its snapshots hold, where
  that is anything.
- `storage.btrfs`: per filesystem its devices, allocation profiles,
  features, subvolumes (read-only flag and properties), the default
  subvolume, and quotas with their qgroups.  A top level that is mounted,
  but hidden there by another mount, `dump` reads through a read-only mount
  of its own, and says whether it has files outside its subvolumes
  (`top_level.own_files`), as no backup has those.  Single-device filesystems
  with one fsid, each directly on a disk or partition (SteamOS's two rootfs
  from one image, a cloned partition or disk), are one entry each, and
  `load` refuses two of them: dump again with `--exclude-disk` naming a
  clone's disk, or give one a new fsid on the source (`btrfstune -u`) and
  dump again.  Clones over LUKS, LVM or md still show as one entry.  One
  built on seed devices (`btrfstune -S 1`, then `btrfs device add`) says
  which in `seeds`, and so does a warning; the seed keeps an entry of its
  own, as it has its own UUID.  `load` doesn't make that again: it stops
  before it wipes anything, unless `--accept-empty SEEDDEV` leaves the
  seed's device empty and puts all the files on the other.
  What a `btrfs` query couldn't read is said in `warnings` and marked:
  `readonly` null, `compression_unread` true on the subvolume or
  `top_level`, `default_subvolume` null on a mounted filesystem,
  `qgroups.error`.  `load` goes on without it and says so in a note.
  A filesystem whose every mount is covered by another one is not asked:
  the same marks, `subvolumes` null, and a warning; `load` then makes the
  subvolumes its mounts and fstab name.
  How much a mounted btrfs and each subvolume of it hold is in `space`
  (Linux, as root; `docs/design/holt-json.md`, "What the file systems hold").
- `storage.xfs_external_logs`: which device holds each XFS external log.
- `storage.mounts`, `swaps`, `fstab`, `crypttab`, `mdadm_conf`, each entry
  resolved to the device it names.  An fstab line's mount point is as the
  kernel names it (`/home/` and `//home` are `/home`).  Each mount has `size_bytes`,
  `used_bytes` and `available_bytes` on every platform (statvfs on Linux,
  `df -Pk` on the BSDs and illumos, `df MOUNT` on Haiku; RT10m), but a
  kernel's, memory's, the automounter's (autofs) or a nullfs, null or
  lofs mount off Linux.  A mount that is a
  directory of another mount of the same filesystem (a bind) says which
  (`alias_of`).  On Linux a mount that another one hides, mounted over it
  or over a directory above it, says which (`covered_by`: its `target`,
  `source`, `fstype`, `device`, null where the dump has none, `root`, a
  btrfs's `subvol`, and `seen` where a backup has files of it all the same:
  `part` of them, some of its `subvolumes`, or `all`, as it was read at
  another place, where `load` puts them back).  Where it hasn't all of them
  `dump` warns of it, and `load` says what comes back, and refuses to erase
  the only copy, on the source's own disk, unless `--accept-empty` names it
  (`src/covered.rs`, `src/load/covered.rs`).  `dump` warns too of a filesystem
  of which only a directory was mounted, a bind: `load` refuses to erase the
  files beside that.  And it warns of a mounted btrfs's subvolumes that no mount
  shows, but for snapshots and those with directories alone: `load` makes those
  empty, and refuses to erase them likewise.  Of two mounts at one place
  each has `covered_by`: null for the one that was seen, `seen` `all` for a
  hidden one that loses nothing.  Where no other mount has it, one that was
  seen, and mounted elsewhere too, has null if the order of the mounts makes
  it look hidden (as `mount --move` can).  `covered_by_recorded`, beside
  `mounts` in `storage`, is true in every Linux dump that has looked for such
  mounts: one without `covered_by` there wasn't hidden, or nothing is lost by
  it.  Of an older dump, which has neither (before 2026-12-24),
  `load` takes the later one to have been on top, and says so ("as far as
  this older dump shows").  `mounted_over`, in `storage`, only there where it
  has any (Linux, since 2026-12-25): the mounts of a memory filesystem or an
  overlay, which `mounts` doesn't list, over a directory with files that
  another mount shows, as a btrfs's top level does (`target`, `fstype`, and
  `seen_at`, the places where they are seen).  Both `dump` and `load` warn that
  `load` doesn't put those files back at `target`: what it restores there is what
  the backup has there, and the others are to be restored by hand from one of
  `seen_at`, if the backup has that.  Not at /tmp, /var/tmp, /run, /dev, /proc or
  /sys, nor where only directories are below, nor for an overlay with layers in
  that directory: those, and what else two mounts of one directory may show
  differently for a mount that `mounts` doesn't list, are in `only_seen_at`
  (since 2026-12-26; docs/design/holt-json.md).  Files under a second mount of a
  btrfs subvolume no restore puts back: `dump` warns of them ("/mnt/photos has 3
  files hidden under a mount. Unmount it and back up again."), as root on Linux
  5.12 or newer (x86_64, aarch64, riscv64, loongarch64), unless fstab has both that
  mount and another that shows the files.
  Where the backup is the system's own
  partitions (KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core, ZimaOS,
  SteamOS), `dump` refuses (exit 3) when another disk is mounted over one of
  them: the backup would have that disk's files as the system's.  An fstab
  or crypttab tag (`LABEL=`, `PARTLABEL=`, `UUID=`, `PARTUUID=`), or
  udev's /dev/disk/by-label (by-partlabel, by-uuid, by-partuuid) link of
  one, that two or more filesystems or partitions hold names the one the
  source had mounted (at the entry's mount point, where more than one is),
  else the one it had open or assembled, else the one udev's link pointed
  to, as libmount and systemd take it, else the first found; `ambiguous`
  beside `resolves_to` lists them (`devices`), says why (`picked_by`:
  `mounted`, `in_use`, `udev_link` or `first`) and gives the link looked
  for (`link`, none where udev makes none: a LUKS header's label), and
  load's plan has a `duplicate_name` Note of it.  One filesystem on several
  devices (a multi-device btrfs, an md array, each member its own; a
  cloned disk's copy is another), a layer under another of them and a
  classic LVM snapshot beside its origin aren't two.
- `storage.dmcrypt` (only when /etc/conf.d/dmcrypt has more than
  comments): OpenRC's dmcrypt service's volumes, read line by line as
  dmcrypt reads them but never run.  `entries` are in crypttab's shape
  (`name`, `device` from `source=`, `key_file`, `resolves_to`), so load
  makes and re-keys them as crypttab's, with dmcrypt's own `type`
  (`target` or `swap`), `key_path` and `key_mode` (`key=` split at its
  last `:` as dmcrypt splits it), `key_present`, `header`, `loop_file`,
  `remdev` and `cryptsetup_options`; `other_lines` are those that
  aren't plain settings.  `key_file` is a `reg` key's path; a gpg key
  is `PATH:gpg`, and a key on `remdev=`'s removable device `PATH:REMDEV`
  (crypttab's `path:device`), which load asks --key-file for.  A
  `swap=` with no `key=` is dmcrypt's random-key swap (`-d
  /dev/urandom` unless its `options=` say otherwise), left to the
  restored dmcrypt.  load refuses an entry whose device the layout
  doesn't restore (or, for a `target=`, that wasn't open when the dump
  was made), whose key file wasn't there or isn't in the backup, a key
  mode dmcrypt refuses (only `gpg` and `reg`), and a detached header or
  loop file.
- `storage.sys_tz_minuteswest` (Linux, the running system only): the
  kernel's time zone, minutes west of UTC, as `hwclock --systz` set it.
  Linux's vfat keeps FAT's local-time stamps through it unless the mount
  says `tz=UTC` or `time_offset=`, so load mounts a restored vfat/msdos
  filesystem with the source mount's own `tz=`/`time_offset=`, else with
  `time_offset=` from this (`tz=UTC` when it is 0, whatever the rescue's
  own time zone), and its files come back with the source's on-disk
  stamps. An older dump without it: nothing added. fstab's `auto` counts
  when the source had vfat/msdos mounted there.
- `keyboard` (every platform, `src/keyboard.rs`): the console's keymap in
  the system's own name (`console`), the X11 default (`xkb`), the layout in
  XKB's names (`canonical`, from `xkb` or the console's name by a table),
  where a disk passphrase is typed at start-up and in which layout
  (`boot_prompt`: the initramfs builder's keymap rule for a container
  under / or /usr, GRUB's own prompt for one under /boot, the console's
  map for one the running system opens (`system`), FreeBSD's loader
  (GELIBOOT), OpenBSD's boot (/'s volume); a key file (crypttab's, or
  for / `cryptkey=`, `rd.luks.key=`, mkinitcpio's /crypto_keyfile.bin),
  random keys or `noauto` ask nothing), each
  container at each prompt that asks it (`prompts`: its kind, name, UUID
  and device, the prompt and its layout, so two prompts in different
  layouts are told apart; holt-json.md's open question 34), and
  with `dump --keyboard-desktop` (not with `--disk`) the users' own
  desktop layouts (`desktop`: KDE, GNOME's dconf, Xfce, sway, Hyprland,
  COSMIC; no user named; at most 16 lists of 8; their files opened
  without following a final link or waiting on a FIFO).  `at_setup` is
  always null: the backup tool's.  Haiku's binary `Key_map` isn't read.
- `time` (every platform, `src/tz.rs`): the zone's Olson name and how it
  was found (`zone_from`: a link, a hint file, a copied file matched with
  the zoneinfo tree), its TZif file's POSIX rule, the offset and
  abbreviation when the dump was made, and whether the hardware clock
  keeps UTC or local time (`rtc`, `rtc_from`).  Files only; nothing run.
  The stick shows the machine's times in this zone (`stick --json`
  passes both sections on).
- `storage.backup_sources`: the filesystems a whole-system backup reads,
  each at the path fstab mounts it (`path`) and where the running system
  has it (`from`), aliases left out; `storage.physical_root` is the one at
  `/`.  On ostree `/` is read from /sysroot and `/home` from /var/home
  (openKylin's custom-mode `/srv` from /var/srv, where systemd mounts it
  through the deployment's `srv -> var/srv` link).
  A mount that another one hides isn't one: its files can't be read there
  (older dumps than 2026-12-24 have it all the same).
  A raw volume or partition is one of them too (`fstype` `raw`, no `from`):
  its bytes as a sparse image at `path`, which the backup makes; a raw
  volume's SHA-256 may go beside it (`path` and `.sha256`, as `sha256sum`
  prints it), which `load` then checks it by.  With `--repo`, `load`'s plan
  first looks for every image in the snapshot; `--accept-empty VG/LV` lets a
  raw volume without one come back empty, but for one that load makes
  something on (a LUKS container, LVM, md, ZFS, a btrfs over other devices
  too), which must be dumped and backed up again.  The rescue stick's backup makes
  these images itself.
  Any other without a `from` (ABRoot's other root, the datasets of a ZFS
  boot environment that isn't booted, openKylin's backup LV at fstab's
  `noauto` /backup) is mounted at `path` for the backup as
  its `mount` says, read-only: by its `command` where it has one.
- On illumos `storage.backup_sources` are the mounted ZFS datasets, and those
  of each boot environment that isn't booted, at `/var/run/bko-be/NAME`.  Run
  the dump; then for each of the latter, parents first, `mkdir -p PATH` and
  run its `mount.command` (`bko-holt zfs-mount -r DATASET PATH`), or without
  one `mount -F zfs -o OPTIONS DEVICE PATH`; back up; unmount deepest first.
  A boot environment mounted elsewhere has no source (the dump warns), and
  the dump records the datasets of every one that isn't booted as not
  mounted.  Zones' boot environments that aren't mounted have none either.
- `storage.dm_devices`' `raw_volume` (`src/qubes.rs`): an LV whose bytes the
  backup takes (`image`, `why`).  With `activated`, the LV wasn't active
  (Proxmox's stopped guests, whose autoactivation is off): `dump` activated
  it read-only to read it (a thin one plainly, its device then set read-only
  by `blockdev`, as a thin pool's table can't be) and let it go, so the
  backup must activate it too.  Stopped by Ctrl-C, SIGTERM or SIGHUP, `dump`
  lets such LVs go before it ends; what a killed one left active, the next
  one lets go (its record: `/run/bko-holt/dump-lvs.*`), or names in a
  warning where it can't, unless a guest uses it by now.  An LV that was
  active, with a filesystem that nothing mounts (a running container's) or a
  LUKS container, array member or ZFS pool that nothing has open here (a
  running virtual machine's), is
  named in a warning: no backup of files has it.  LVs that may be in use on another machine (a lock type, a cluster's
  group, one `/etc/pve/storage.cfg` gives as shared) or that aren't plain
  thin, linear or striped ones stay as they are, with a warning; `load`
  refuses a layout with an LV nothing read unless `--accept-empty VG/LV`
  lets it come back empty.  A filesystem on an LV that was active but mounted
  nowhere (a running container's), only in part, or hidden, is refused too, on
  the source's own disk, until `--accept-empty VG/LV` names each; what an
  earlier restore made there looks the same, so a second one asks again.
  A guest's volume group straight on an active LV, with no LV of its own
  active, makes that LV raw too.  On a system whose backup is its own
  partitions (KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core), such an image
  is all that a backup has of a data disk: where a filesystem was mounted
  beside the LV, or a ZFS pool imported, `load` refuses that disk, as it would
  come back empty, until `--leave-out-disk` names it; the image isn't written
  then (`src/load/unbacked.rs`).  What nothing had mounted or open on another
  LV there (a filesystem, a closed LUKS container, a member of an md array)
  `load` refuses only on the source's own disk, until `--accept-empty VG/LV`
  or `--leave-out-disk`.  A pool on the system's own disk, wholly or
  with one device, can't be left out: `load` refuses it, on new disks too,
  until `--accept-empty` with one of its devices has it made empty (one that
  `load` can't make, as on plain dm-crypt, it refuses for that).  A partition of your own on the system's disk
  (KDE Linux, Tiny Hat, Ubuntu Core) isn't in the backup either, mounted or
  not: it comes back empty, `dump` warns of it, and `load` refuses to erase it
  on the source's own disk unless `--accept-empty` names it, whatever its type
  (another system's ESP too, one in LUKS, on LVM or on md, and a LUKS
  container that wasn't open); there it takes the partition's name too, or
  that of a container, LV or array on it, for all that is on that.  A
  filesystem there of a type that `load` can't make (UFS, erofs) is refused on
  any disk, as on other systems, and `--accept-empty` lets it be left empty.  What
  nothing here recognises (BitLocker, ReiserFS, HFS+) has `unrecognised` in
  its entry then, with the name udev or its mount has for it (`type`, or
  null), which a blank partition hasn't.  (A partition of swap's or a reserved
  type has it only where udev names what is there; closed LUKS on one is
  refused too, unless crypttab opens it for swap.)  Beside SteamOS's `load`
  only warns of one, and refuses a type that it can't make (`src/load/apart.rs`).  On any system but
  SteamOS a partition, an md array, an open LUKS container and a whole disk
  without a partition table have `unrecognised` too, where udev names what is
  on it (BitLocker, ReiserFS) and nothing had it in use: `dump` warns that no
  backup has that, and `load` refuses to erase it on the source's own disk
  until `--accept-empty` names it.  A whole disk needs no target, so only a
  restore of another disk onto it is refused.  An NTFS or exFAT (Windows'
  partition) that nothing had mounted is warned of and refused in the same way:
  `load` doesn't make those, and leaves their place empty.
- What no backup of files has of an imported ZFS pool: its volumes (a Proxmox
  virtual machine's disk) and the datasets that nothing had mounted, or that
  another mount hid.  A restore destroys the pool and makes it anew, so onto
  the pool's own disks `load` refuses (exit 4), and names each, until
  `--accept-empty POOL` (or a device of the pool) gives up all of it, or
  `--accept-empty POOL/DATASET` that one and what is below it.  A restore of
  a Proxmox server in place, from a script too, needs that.  Copy the volumes
  off first (`zfs send`; vzdump).  Not refused: a blank or other disk, a
  dataset of 256 KiB or less, a clone with next to nothing of its own (a note
  names those), a dataset that FreeBSD's or MidnightBSD's dump knows to be empty
  (no files, 1 MiB at most; if its snapshots hold more than that, a note says
  about how much, though not of a pool's own dataset in an older dump),
  and swap (`src/load/zfslost.rs`).
- `boot`: which loader boots the machine and why (`loader.evidence`), the
  UEFI boot entries with device paths decoded, tied to partitions and kept
  raw (`load_option_hex`), the ESPs' files, GRUB's config, grubenv,
  /etc/default/grub and debconf answers, systemd-boot's entries, kernels and
  initramfs, the kernel command line, and the versions of the packages
  behind all of it.  A systemd-boot entry (`boot.systemd_boot.entries`) is
  an object of its `key value` lines; its `options` lines are joined with
  spaces, as systemd-boot joins them, and when it has more than one
  `initrd` line `initrds` lists them all in order (`initrd` is the last
  one's, as before, often the initramfs after a microcode image).
  Where rpm gives no package list there is no `packages`, but
  `packages_error` (why), and the initramfs generator is found by its own
  program.
- `boot.initramfs.encrypt_key`, with mkinitcpio only: the key file its
  `encrypt` hook opens the `cryptdevice=` container with by itself, when
  FILES lists it (/crypto_keyfile.bin, or `cryptkey=rootfs:PATH`'s PATH):
  `file`, `present` (there at the dump) and each `cryptdevice=` of the boot
  entries' command lines (not /proc/cmdline).  pearOS's Calamares
  writes crypttab's key field as `none` while the container has the key
  file's keyslot; `load` gives that keyslot back as it does crypttab's key
  file's, beside a new passphrase, for the one container under / a
  `cryptdevice=` names by its device whose source header had two keyslots
  or more.  Not written for `sd-encrypt`, a
  `cryptkey=` on a device, or with no `cryptdevice=`.
- `boot.initramfs.dracut_key`, with dracut only: a key file dracut's
  `install_items` carries into the initramfs (/crypto_keyfile.bin, or
  `rd.luks.key=`'s path when it names no key device) for the containers
  the boot entries name by `rd.luks.uuid=` or `rd.luks.name=UUID=`:
  `file`, `present`, `luks_uuid` (each UUID, `luks-` taken off) and,
  with the file there and the dump run as root (not under --sysroot),
  `opens` (each UUID whose LUKS device the dump found and crypttab gives
  no key as load reads it, by the open mapping's name or `UUID=`, nothing
  tried there; a key file that isn't plain, a link on its path, empty or
  over 8 MiB, is tried nowhere, null and a warning: true where the
  dump's one read-only test of the file there, `cryptsetup open
  --test-passphrase --verbose --key-file=FILE DEVICE`, the same that
  `content.key_files` records, opened a key slot no token holds, false
  on its exit 2, null where it tried and the answer isn't known, a dump
  warning saying why).  dracut's configuration is read as
  dracut reads it (/etc/dracut.conf, then /etc/dracut.conf.d and
  /usr/lib/dracut/dracut.conf.d sorted together, /etc shadowing).
  MocaccinoOS's Calamares writes crypttab's key field as `none`, puts
  /crypto_keyfile.bin in the LUKS1 root's second keyslot and in
  `install_items`; `load` gives that keyslot back as for `encrypt_key`,
  for each container under / so named that `opens` says the key file
  opened; with `opens` false or null, or no `opens` (an older dump, no
  root), a note and none.
  Where `content.key_files` names the file too, that keyslot goes back
  as the record says (its number, its cost): one keyslot either way.
- `boot.initramfs.mocaccino_dracut`, on MocaccinoOS (os-release's
  `ID=mocaccinoos`, which wins over its /etc/gentoo-release): whether
  /usr/bin/mocaccino-dracut is there; `load` remakes its
  /boot/initramfs-TYPE-ARCH-K with it.  `boot.initramfs.mocaccino_dracut_conf`,
  with /etc/mocaccino-dracut.conf there: which of mocaccino-dracut's
  variables it names (`source` where it sources a file or runs eval; null
  when unreadable); `load` refuses one that can move or rename the images.
  Its generator is `dracut`, and `boot.packages` are luet's (`luet search
  --installed --quiet .`, as root, on a private copy of luet's database:
  luet opens it read-write).
- `boot.gentoo`, on Gentoo only: `chost` (the CHOST most packages were
  built for) and `split_usr` (/bin not a link into /usr); with
  installkernel's `bls` layout, `bls` (the ESP the entries were read on,
  `machine_id`, `entry_token`, and each entry's kernel, version (its
  directory's name; the entry's own where only that has modules, with
  `version_by_entry: true`), token, initrd and its size, and whether its
  modules are there); and
  `generic_uki: true` when a distribution kernel has USE=generic-uki.
  `boot.initramfs.ugrd`, when /etc/ugrd/config.toml exists: its
  `[cryptsetup.NAME]` containers in crypttab's shape (`key_present` too),
  so load re-keys them as crypttab's; `key_type` is the container's own
  or the top-level `cryptsetup_key_type`, and a container with one
  (gpg's) needs --key-file.
- `boot.ostree`, on an ostree system (Fedora's atomic desktops, Bazzite,
  Aurora, openKylin): the booted deployment, every deployment, the loader entries
  and the deployment each leads to, composefs's and the repository's
  settings, bootupd's state file, whether `update-initramfs` writes under
  /boot/ostree (`update_initramfs_ostree`), grubenv's boot counting keys,
  and bootc's image; on openKylin, the backup sources' mount points the
  physical root lacks (`mount_points_absent`: /data, which the installer
  makes in the deployment only).

### DragonFly on a GPT disk

DragonFly numbers a GPT's slices from 0, by their entries: entry 1 is
`vbd0s0`, entry 2 `vbd0s1`.  (An MBR's are `s1` to `s4`.)  `dump` and `load`
use those names; `number` in the dump is the table's, from 1.  On a GPT disk
bko-holt looks for a disklabel64 on every slice, whatever its type, as the
kernel does.  A UFS or HAMMER2 with no disklabel64, on the slice itself, is
restored too.

- **UEFI or BIOS:** `sysctl machdep.efi_map` tells.  Both start from a GPT
  disk; BIOS needs the hybrid MBR and boot0 that gpt(8) describes, which come
  back with the table.  `disklabel64 -B` writes boot1 and boot2.
- **The ESP:** one that wasn't mounted is kept in the dump and written back
  as it was, its `EFI/BOOT/BOOTX64.EFI` too.  A mounted one that fstab has a
  line for, at that mount point, is made anew and gets its files from the
  backup; one mounted by hand is refused (see "What is mounted" below).
  Unmount it before you dump and back up:
  DragonFly 6.4.2 often misreads files on a mounted FAT filesystem (zeros in
  place of some of their data), so the backup may have damaged ones.  `dump`
  and the plan warn of a mounted one.
- **The firmware's boot entries:** `dump` has them (`boot.efibootmgr`) when
  the kernel module `efirt` is loaded.  `load`'s boot stage makes those for a
  loader on a restored ESP again, but not for `EFI/BOOT`, which needs none.
  A rescue system started by BIOS can't: the stage then prints a warning with
  the command to run later.  `--no-nvram` leaves them out.  Without `efirt`
  the dump has none: `dump` and the plan say so, unless an ESP has
  `EFI/BOOT/BOOTX64.EFI` (`boot.efi_fallback`).
- **Names by serial number** (`/dev/serno/...`) in fstab or loader.conf are
  restored as they were.  Another disk has another serial number, so the plan
  warns that they must be changed.
- **An older dump:** one by a bko-holt that couldn't read such a disk yet
  (before 2027) lacks the disklabel64 and has the wrong names.  `load` refuses it: dump and back up
  again.  If the system has nothing in use on that disk, you can leave it out
  (`--leave-out-disk`).
- **A hybrid MBR** must have its 0xEE entry first.  If it doesn't, DragonFly
  uses the MBR's partitions and not the GPT's, and `dump` and `load` refuse
  the disk.
- **Another disk size:** as on an MBR disk, `--fit` and `--fit-largest`
  change nothing here.  A bigger target keeps the source's sizes; a smaller
  one is refused.

### What is mounted on DragonFly

On any DragonFly disk, MBR or GPT, a filesystem that is mounted when you dump
has its files in the backup.  `load` must be able to make it again and mount
it, or those files would go into the filesystem above it.  So `dump` warns,
and `load` refuses the layout, when a filesystem is mounted:

- from anything but a partition in the dump: a whole disk, a
  `/dev/mapper`, vinum, ccd or LVM volume, a disklabel32, or a HAMMER1; or
- from a partition that no line of `/etc/fstab` mounts at that place, such as
  an ESP mounted by hand.  Unmount it, or give it a line, then dump and back
  up again; or
- from another HAMMER2 PFS than fstab's line for that place names.  A name
  without a label means `BOOT` for a partition `a`, `ROOT` for `d`, and `DATA`
  for any other.

**A backup drive** that was mounted for the dump is refused by the same rule.
Unmount it for the dump, or leave it out at the restore with
`--leave-out-disk DISK`.  `load` accepts that only for a disk that the system
itself isn't on, and that doesn't have the only EFI system partition of a
system that starts by UEFI.  If the backup has files from it, they go into the
filesystem above, and the plan says so.

A backup drive on an opened volume (LUKS, LVM) can be left out only if the dump
has that volume as a disk, such as `mapper/NAME`; `dump`'s warning then gives
the flag.  One that was mounted by another name, such as `/dev/VG/LV`, can't be
left out: unmount it for the dump.

CDs, null mounts, and network and memory filesystems don't count.  For an
image file's device (`vn`), a FUSE filesystem, and swap that can't be made
again, `dump` and the plan only tell you.  A FUSE filesystem may be on a disk
(ntfs-3g), but its mount doesn't show that.

**When you restore on DragonFly,** `load` finds the disks under an opened
`/dev/mapper` volume (LUKS, LVM) with `dmsetup`, and those under a HAMMER2 on
several volumes, and never writes to them.  If it can't tell which disk
something in use is on, it refuses every target.  That is so for a mounted
HAMMER1, for anything on a ccd or vinum volume, and for a HAMMER2 mounted by its
label alone (`@DATA`): mount that one by its device's full name.

## What load does

`bko-holt load --help` lists the stages and flags.  `plan` (the default)
makes every check and prints every command the writing stages would run;
`status` says what's on the target disks now, read from the disks, and which
stage is next.  It looks at tables, file systems and mounts, not at every
file: files that somebody changed or deleted after the restore, or damage
that leaves a file system's identifier as it was, aren't seen.  On NetBSD,
OpenBSD and DragonFly, a restored disk may show nothing that is the source's;
`status` knows it by what this session's stages noted; every other run needs
`--erase` for it, which wipes only where a stage makes something anew.  The
writing stages, `partition`, `assemble`, `format`,
`mount`, `restore`, `boot` and `close`, run those commands with `--commit`
(without it they print them), and read the disks back after each stage to
see it took.  `--through close` with `--repo` is a whole restore.
`--only open` (never `--through`) opens what `assemble` made after a
reboot, making nothing: each md array, LUKS container, volume group, pool,
GELI provider and softraid volume, read back first as the layout's, so a
resume goes on with `--only mount`, `restore`, `boot` and `close`
(docs/design/holt-json.md, J14).
After a restart load no longer knows whether the copy had ended.  So once
`--only open` has run, the restore stage counts as not done when `--repo` is
given: it copies what is missing, and `--through close` can't go on to the boot
stage with files missing.  `status` says that there is no record of the copy.
Nor does load know which backup it was: give the same `--snapshot` again.  A
newer backup's files would come beside those that only the older one has; load
warns of it.

A boot stage that fails or is stopped leaves the rescue system's own /dev,
/proc, /sys and /run mounted in the restored tree.  The restore stage doesn't
copy into them: it stops, and says to run `--only close` and `--only mount`
first (with `--only open` between them where the disks have LUKS, RAID, LVM
or ZFS).  Where a container could not be opened again once closed, because its
only key was load's temporary one, it gives the `umount` command for those
folders instead.

One load that writes runs at a time on a machine, whatever its target disks:
a second one is refused before it writes anything ("another bko-holt load is
running").  A plan and `status` can run beside it.

A target disk pulled out while a load runs: load says so within seconds.
On UFS the copy then fails.  A ZFS pool waits for its disk, though, and the
copy with it: it can't even be killed, so the system must be restarted (with
the power button if need be), and the restore started again.

A partition, volume or whole disk that fstab, the mounts or `backup_sources`
name, with nothing on it that the dump recognised (GEFS, ReiserFS, UDF:
`content` is null), can't be made again: `dump` warns of it and `plan`
refuses the layout before anything is written.  `--accept-empty DEV` (sda3, sd0d, or VG/LV;
never `/`) restores without it: it gets no filesystem and isn't mounted, and
what the backup has under its mount point goes to the filesystem above.  A
data partition, LV or md array nothing names only gets a note: it comes back
empty.  Floppy, CD, loop and memory devices, and a whole disk only a `noauto`
fstab line names, aren't judged (`src/load/unrecognised.rs`).

A LUKS2 container whose header metadata the dump couldn't read (its content
has `json_error`) can't be made as it was: `plan` refuses to make it anew
(`luks_unread`), and `--accept-luks-defaults DEV` (sda3, or VG/LV; every
stage the same) makes it with cryptsetup's defaults, noting that the source's
cipher, key size, keyslot cost, tokens and persistent options aren't kept.
Its data offset and sector size are worked out from the sizes of the device
and of the container opened on it, so what was in it fits; where the dump
doesn't show them, the flag is refused too.  A header the dump kept is
written back as ever, without the flag: load reads its metadata from the
kept file, and only where that can't be read either does the flag make the
container anew, without the kept header (`src/load/luksunread.rs`); never
on Ubuntu Core or GNOME OS, whose TPM and recovery keys open only the
source's volume key.  Where GRUB reads /boot from the container, its
passphrase's keyslot is PBKDF2.  A kept header with a LUKS2 requirement no
cryptsetup restores (`opal`, `offline-reencrypt`) is a problem too
(`kept_header_requirement`).

A LUKS container that load makes anew gets one passphrase's keyslot
(`--key-file`'s, or the one asked for) and one for the restored key file it
knows (crypttab's, the initramfs's or one the dump found).  Where the source
had more keyslots than that, a second passphrase's for one, the plan has a
note (`luks_keyslots_lost`): how many there were, how many come back, and that
any other passphrase or key file has to be added again on the restored system
(`cryptsetup luksAddKey`, with `--pbkdf=pbkdf2` where GRUB reads /boot from a
LUKS2 one).  A LUKS2 token's keyslot isn't counted, unless the token only marks
a passphrase's (deepin's, `luks2-keyring`); a LUKS1 one clevis bound is, as the
dump doesn't record luksmeta, which says so.  Where crypttab has a key file, no
`--key-file` is given and no passphrase is asked for, an older note stands
instead: only the key file's keyslot comes back (its code in `--json` is
`other`).  A LUKS2 header kept by `dump --keep-luks-header` brings them all
back, but for one with a requirement that load refuses (above).

Where crypttab's key file came before the passphrase in the source's header,
the new passphrase's keyslot still costs what the passphrase's did there, not
what the key file's did (docs/design/layload.md, "Keys follow the original system").

LVM refuses to make or activate some volume groups again: an exported one, the
second of two with the same name, and one with a physical volume bigger than its
device.  `dump` warns of such a group, and `plan` refuses the layout.  Both say
what to do on the source before you dump again.  If the source is gone, `--leave-out-vg NAME` (of
two with the same name, the UUID; every stage the same) restores everything but
that group.  What it was on is made and left blank.  The plan, and close at the
end, say what is missing and what the backup has of it.  The boot stage gives
the group's lines in /etc/fstab and /etc/crypttab `nofail`, so that the system
starts without them.  `load` refuses the option for a group that it can make,
and where the system needs the group, such as for its / or /usr
(`src/load/leftvg.rs`).  The rescue stick's menus offer it too, with the next
images.

A volume group whose LVM metadata the dump couldn't read on any of its PVs
(a PV's content has `metadata_error`) isn't in `storage.lvm`: `dump` warns of
it, and where a filesystem in it was mounted, `plan` refuses the layout and
names the PV and the reason.  Dumps made before number-like names (`100`,
`2024`) were read lack the groups that have one: dump and back up again.

A filesystem the source had mounted where no fstab line mounts anything (a
mount by hand, a `.mount` unit), on a device load formats, is mounted at
its `backup_sources` path for the restore too, read-write whatever the
source had, with the source mount's options that decide how its files
are stored or that the mount needs (btrfs subvol=, compression and
nodatacow; a FAT's names, owner and masks; XFS nouuid and its external
log; f2fs compression); the restored fstab stays the source's, without
it.  A device load doesn't write (the backup drive, a network or memory
filesystem) is left as before; one it writes but makes no filesystem on
(NTFS, exFAT, `--accept-empty`, a raw image), a bind mount of only a
directory (with the rest mounted nowhere, `load` refuses to erase that rest on
the source's own disk unless `--accept-empty` names it), or a btrfs
subvolume the dump doesn't list, gets a note; a
filesystem mounted whole at two paths is restored at the one that holds
its files only, the other left out of the restore, but for what was mounted
below it (`src/load/unlisted.rs`).  It isn't left out where something is
mounted below it and it may have files that the backup has nowhere else: the
note names the places in doubt, and the copy takes space on the target.  Where it is
left out, the note names the places that only it showed, if any.
A line of fstab at whose place nothing was mounted at the dump isn't mounted
for the restore either (but `/`, an ESP and what the boot stage needs): what
the backup has there goes into the filesystem below, and a note says so.

A filesystem that another mount hid at one place (a second disk mounted
over /srv, with fstab's line for the first at /srv/data), but that was
mounted at another one too, where the backup read it, is mounted at that
one for the restore, and at its hidden place what was seen there, whatever
fstab has at the two: every file goes back onto the filesystem that it
came from.  The restored fstab stays the source's, so the restored system
mounts it where fstab says.  Where the boot stage needs what fstab has at
the hidden place (/boot, an ESP, /usr, /etc), that is mounted there too,
with its own files.  What was seen there is left out of the restore then,
and a WARNING names the disk that comes back without it, and says how to
have it there again.  One that --reformat makes another type is mounted
only where fstab has it: a note says what goes where, and how to have its
own files on it again (`src/load/elsewhere.rs`).

When the plan is done, `load` has a last look at it: at each place where the
backup has files of a filesystem that the format stage makes anew, and at where
the restore puts those.  Where they go back onto it from none of these places,
or go onto another one, a WARNING says so, unless another note does, with where
they are in the backup; nothing in the plan changes for it
(`src/load/landing.rs`).

On an ostree system (a dump with `boot.ostree`) the tree is fstab's, as on
any other: the physical root at the target, with /boot, the ESP, /home and
/var beneath it (the mount stage leaves out fstab's `ro`, on every system).
Its boot stage regenerates nothing and runs no chroot: /boot, the ESP and
/ostree come back as they were.  It checks that each loader entry's kernel,
initramfs and deployment are in the restored tree, makes the UEFI entries,
writes its log with /var/log's SELinux label, and puts the atimes back
(`src/load/ostree.rs`).  Version 1 refuses composefs `verity` or `signed`,
required fs-verity, BIOS boot, and an fstab without `/` or without a
separate /boot; and LUKS and LVM, except on openKylin, which makes its own
initramfs under /boot/ostree: there the container and the volume groups
are made again with the source's UUIDs, cipher (SM4 too) and key size, and
the initramfs restored as it was opens them by a passphrase, its crypttab
and keyscript inside it.  A crypttab key file, a TPM2, FIDO2 or PKCS#11
token, mkinitcpio's encrypt-hook key file, a crypttab device not named by
`UUID=`, `PARTUUID=`, `PARTLABEL=`, `LABEL=` or a logical volume's path,
or no cryptsetup-initramfs is still refused there.  A mount point the
source's physical root lacked (`mount_points_absent`) is made for the
restore and removed again by the boot stage.  With `MODULES=dep`
(openKylin's initramfs.conf; conf.d's files count as mkinitramfs reads
them), that
initramfs has the drivers of the source's disk only, so a target on
another transport (NVMe to virtio-blk, say), or one whose transport can't
be told, is refused (docs/design/openkylin.md, "bko-holt support").

On any system, a LUKS cipher that isn't AES (SM4, serpent, twofish,
adiantum) on a disk being restored is tried on the rescue first: the
partition stage makes, opens and closes a throwaway container of that
cipher, key and sector size in /run/bko-holt before it writes a disk, and
stops there if the rescue's kernel or cryptsetup can't use it (LUKS2 with
integrity: a note, no probe).

On illumos, the boot environments that aren't booted come back from their
backup sources: each mounted at `/var/run/bko-be/NAME` under the target for
the restore (`zfs-mount`, or `mount -F zfs` for a legacy one), and unmounted
first by the boot stage, which warns of one the backup held nothing for and
removes the mount points.  They are full copies, not clones, and no snapshot
is remade; plan says how much more room that takes, and refuses it where it
clearly doesn't fit.  What a backup has under `/var/run/bko-be` is restored
only into the boot environments mounted there, whatever the layout given says
of them, and the restore stage mounts again what the boot stage has unmounted.
A bko-holt (or rescue image) from before this knows none of it: with a backup
that has them, it puts their files into the booted one's own `/var/run/bko-be`,
gigabytes that its tmpfs hides, so restore such a backup with a newer one.
`--no-inactive-bes` (at every stage) leaves them out of
the restore: they come back empty, as one does that the dump has no source
for (mounted elsewhere or locked then, or an older dump).  When the bootfs
isn't the booted one (`pkg update` or `beadm activate`, not rebooted yet),
format makes the booted one the bootfs, and the boot stage the other again
once it has seen its files there.

On FreeBSD and MidnightBSD, `load` writes the restored system's `zpool.cache`
anew, as a start needs it for a pool that `/` isn't on.  FreeBSD can delete that
file on a UFS and report no error, so ZFS writes it in the rescue system first,
`load` checks that it names each new pool, and then copies it.  If it isn't right
`load` tries once more, and then fails (exit 1) and says what to do: run the
step again, or start the restored system and import the pool there.  Without the
file, that system stops at its start (single-user mode) if a line of fstab needs
the pool, and otherwise starts without the pool's files.  If there is
no such file that it can write, though the source had one (it isn't in the
backup, or it is a link, or its folder leads outside the restored system), `load`
warns.

On FreeBSD and MidnightBSD, `load` refuses (exit 4, `securelevel`) before it changes
anything if the rescue system's `kern.securelevel` is above 0; a plan says it too.
The kernel then loads no modules (GELI's, for instance) and clears no `schg`,
`sappnd` or `sunlnk` flag, so the restore could stop with the disks erased.  Start
a rescue system that doesn't raise the level, and run `load` again.  This holds for
every layout, also one that might not need any of that.  A run of later stages only
(`mount`, `restore`, `boot`, `close`) isn't refused.  If the level is raised during
the restore and a step can't clear a flag, the step says how to go on: start a
rescue system that doesn't raise it, and go on from `--only open`; or, where a key
file unlocks a disk, volume or dataset, run the whole `load` again, as its temporary
key was only in memory (unless you gave that key with `--key-file`).

A file or folder of the source can have a flag that stops a write or a deletion
(`schg`, `uchg`, `sappnd` or `uappnd`), or a deletion alone (`sunlnk` or
`uunlnk`); `ls -lo` shows it.  On FreeBSD and MidnightBSD `load` clears it for a
moment where it must, and sets it again, also when the write failed or you press
Ctrl-C: on `zpool.cache`, on GELI's metadata backups (`/var/backups/*.eli`,
`/boot/*.eli`) and their folder, and on the top folder of a UFS that had no
`.snap`.  If it can't set a flag again, a warning names the file and gives the
command for the restored system.  If the power goes or the step is killed while
a flag is cleared, run `load` again (for the GELI backups `--only boot` is enough).
It then sets the flags of the GELI backups and their folder, as it noted them first
(in `.bko-had` in that folder, gone at the end).  If a value in that note is damaged, a
warning says that the flags may not be the source's.  Missing lines aren't noticed: the
flags they had stay off, and nothing says so (no power cut in our tests did that).
`load` can't know the other flags, as the dump doesn't have them: those of
`zpool.cache` and of a UFS's top folder. Nor does it know the flags of the GELI
backups' folder if the cut came just before the note was on the disk, or just after
it was deleted; it can't say so then. Set the flags by hand on the restored system,
for instance `chflags schg /etc/zfs/zpool.cache`. The time of the GELI backups'
folder isn't the source's after a cut.
Four things differ:

- A GELI backup is named after its provider.  If the new provider has another
  name, `load` renames the restored file and writes the new metadata into it.  So it
  keeps its mode, owner, ACL, extended attributes, flags and other names, and the
  folder its flags and times.  If the file can't be renamed, `load` writes a new
  one with its flags, and deletes the old one.  If the source had two for one provider, one stays, with
  its own flags, and the other is deleted.
  - If the backup is a link and its name changes, the new one is a plain file (mode
    600), and the link is deleted.  A warning names the file that it led to, if that
    still has old metadata.  A link whose name stays is written through.  But if it led
    to a backup in the same folder that gets another name, it becomes a plain file too, and
    a warning says so.  After a cut it can stay and lead to nothing, and then a warning
    says that.
  - `load` does `/var/backups` first, and `/boot` last.  This matters for a link to a backup
    in the other folder, if that backup gets another name:
    - A link in `/boot`: `load` finds the backup by its new name.  The link's provider gets
      a plain file of its own in `/boot`, and the link is deleted.  It doesn't matter whose
      backup it led to.  A warning names the link, and that backup by its new name.  But if
      another provider's backup has the old name now, nothing is said.
    - A link in `/boot` with an absolute path (such as `/var/backups/ada0p4.eli`) leads out
      of the restored system while `load` runs.  So it stays, and its provider gets no new
      backup in `/boot`.  A warning names the link, but not that provider.
    - A link in `/var/backups` whose name stays: the backup in `/boot` still has its old name
      when `load` does the link, so the link stays, and leads to nothing in the end.  Its
      provider has no backup in `/var/backups`.  A warning names the link and the provider.
  - Each provider that had a backup of its own always has a whole old or a whole new one
    on the disk, also if the power goes.  Run the boot stage again after that.  But if
    another provider's link leads to that backup, it can hold the other's metadata, as
    `load` writes through the link.  With a link in `/var/backups` to one in `/boot`, that
    is so until `/boot` is done.  With a link in `/boot` to one in `/var/backups`, it stays
    so after each whole run, and a warning says it.
  - The disks can have other names when you run the boot stage again (after a restart of
    the rescue system, with another `--map`).  `load` finds the backups that the earlier
    run wrote by what is in them, and renames them.  None stays under an earlier name,
    with two exceptions.  If the source's backup had a second name in that folder,
    `load` can't tell that from the earlier one: it keeps both, and a warning names them
    (but not if one of them is the provider's name now).  And if the second run was cut
    and the third has other names again, a name of the second can stay, which isn't
    said.
  - In a second run, a provider that had no backup can get one, if an earlier run gave
    another's backup its old name.  That needs other names than before, or a backup of
    the other that is one file with the same name in both folders.  A warning says that
    this is a new file.
  - A backup keeps its file on each run, and with it the mode, owner, flags and ACL,
    whether its name stays or changes.  There are two exceptions, where the folder looks
    just as it does after a run with other names.  Then what is in the backup comes
    first: the file goes to the provider whose metadata it has (or only loses the name, if
    that one has another file there), and the other one gets a new file (mode 600).  A
    warning names each file whose mode, owner, flags and ACL may not be the source's.
    - The first: the source had one file for two providers, by a second name (a hard
      link) in the other folder, for instance `/var/backups/ada1p4.eli` and
      `/boot/ada0p4.eli`.  This happens in the first run too, with no name changed.
      Then each of the two has a right backup, unless a link leads to that file as well.
      If the power goes just while the name in `/boot` is deleted, the file can lose its
      flags in `/var/backups`, and that isn't said.
    - The second: a link in `/var/backups` led to another provider's backup in `/boot`, a
      run was cut between the two folders, and the next run gives the link's provider
      another name.  If that is the other provider's old name (`ada0p4` and `ada1p4`
      become `ada1p4` and `ada2p4`, or are swapped), the other provider has no backup in
      `/boot` after that, so none at all if it had only that one.  Nothing says so.
  - If two providers' backups in one folder are one file by a second name, and at least
    one of the names changes, the second provider gets a new file (mode 600).  A warning
    says so.  If the names change again in a third run, the shared file can lose its
    flags, and nothing says so.
  - If a run is cut, and a backup has a link or a hard link to it (also the provider's own,
    from the other folder), a file can lose its flags after the next run, have another
    provider's mode, owner and ACL, or be a new one (mode 600).  A warning doesn't always
    say so.  What is in it is right, except where another provider's link leads to it.
  - Two providers' backups can be one file: by a link that stays, or by a second name in
    the same folder.  Then, where both names stay, one of them has the other's metadata.
    After `/var/backups` and `/boot` are both done, `load` reads each backup that has a
    new provider's name, and warns of each that isn't that provider's.  The next run leaves
    that as it is, and warns again: write the backup again as the warning says.  Nothing
    can be deleted in a folder that has the flag `schg`, `uchg`, `sappnd` or `uappnd`
    (`ls -ldo` shows it).  The warnings say so: first run `chflags 0 FOLDER`, and set the
    flags again afterwards.
  - `load` doesn't warn where a provider has no backup at all, as it can't know whether
    the source had one.
  - An empty or damaged file counts too: the provider that has its name, before or
    now, gets a new backup.
- A link that leads out of the restored system while `load` runs is left as it is,
  and a warning says so: an absolute link does, as it leads into the rescue
  system then.  That holds for a GELI backup, and on the way to `/var/backups`,
  `/boot`, a `.snap` or a `zpool.cache`.  Such a link that stays in the restored
  system is followed.  A `.snap` or `zpool.cache` that is a link itself is always
  left as it is.
- `newfs` makes a `.snap` in the top folder of each UFS, and `load` removes it
  where the dump says that the source had none.  One with something in it (made on
  the source between the dump and the backup) stays as the backup has it, and a
  warning says so.
- `load` clears no flag for the copy of its own log in `/var/log/bko-holt`.  If a
  flag or anything else stops that copy, `load` warns and goes on.  What is there
  then can be from an earlier restore, or a part of this one's.

On FreeBSD and MidnightBSD, a backup of the running system has the ZFS
datasets that are mounted, and `load` mounts each where the source had it:
one with mountpoint=legacy that fstab mounts, a jail's, one mounted by hand
or by `bectl mount`.  Not in the backup, and so:

- A dataset that isn't mounted (canmount=noauto, a key that isn't loaded, a
  boot environment that isn't the running one) comes back empty.  `dump`
  warns of each that holds files, by name, and `load`'s plan says it again.
- Snapshots, clones, holds and bookmarks: what was a clone comes back as a
  dataset of its own, and needs the room of one.  So does a file whose
  blocks were shared with another's (`cp`, where ZFS shares blocks: the default
  from 2.3).  Where that may be more than the pool has, `dump` warns, and
  `load`'s plan says it.
- What another mount hid, mounted later at the same place or on a directory
  above it: it comes back empty.  `dump` warns of it, and `load` says it.  (A
  nullfs hides too, but not one of the place itself.  `load` mounts what a
  nullfs hid all the same, and the nullfs' files go into it.  A partition with
  a nullfs of its own place on it, and no line in fstab, isn't mounted: its
  files go into the file system below, and a note says so.)
- What a ZFS volume holds, other than a UFS that the source had mounted, by
  /dev/zvol/VOLUME or by its label (/dev/ufs/NAME): the volume comes back
  empty, and `load` says so.  A UFS that wasn't mounted, but is in fstab, is
  made again empty.  Not made again: a partition table on a volume, and what
  is on its partitions.
- `.zfs` of a dataset with snapdir=visible: a backup that goes through it has
  the files of every snapshot again.  `load` leaves them out.

Onto the pool's own disks, `load` refuses to erase the datasets and volumes of
that list, one problem for each pool, until `--accept-empty` names the pool, or
the dataset or volume (`load`'s part on what no backup has of a pool, above).
Another boot environment too, if it has more than 1 MiB of its own: `bectl
create` makes one that has nothing of its own, which only a note names.

An encrypted dataset with a key of its own looks for its key file
(`keylocation`) where the source's did.  If the key file in the backup isn't
the key given with `--key-file`, the boot stage warns.

`quota`, `refquota`, the quotas for users, groups and projects (the default
ones of ZFS 2.4 too), and what `zfs allow` permits are set once the files are
there.  Files can take more room
than on the source, where they were written before `compression` or `copies`
was changed: a quota they are over already isn't set, and `load` says so.
A cache device, hot spare or part of a mirror that was dead or empty when the
dump was made is left out of the new pool, and said; a hot spare that was
standing in for a dead device takes its place for good.  A device counts as
dead too when it was offline or gone and its name is of a disk or partition
with something else on it now: nothing is ever made there.  A raidz with a
dead device, and special, dedup and draid vdevs, are refused before anything
is erased; `dump` warns of that too.  A property whose value came with `zfs
receive` keeps the value, but as one set on that dataset (`zfs get` then says
"local", not "received").  A file system of an older ZFS `version` is made at
the newest.  One whose `xattr` was never set gets the default of the system it
is restored with (attributes in the files' own records, or in directories):
the files and their attributes stay the same.  `xattr=on` means directories in
ZFS 2.2 and older, and comes back as `xattr=dir`; in 2.3 and newer it means the
files' own records (`sa`), and stays `on`, which a rescue system with ZFS 2.2 or
older would take for directories.  Properties set on a pool's
devices (`zpool set PROPERTY=VALUE POOL DEVICE`) aren't set again; `dump` names
them.

On OpenBSD, a root in a softraid CRYPTO volume (bioctl's full-disk
encryption) is made again on its chunk's new partition: `bioctl -c C` with
the source's KDF rounds and a new passphrase (asked for twice, or
`--key-file`), the volume's own MBR (`fdisk -iy`) and the source's
disklabel and DUID; its partitions are named by that DUID, and installboot
runs on the volume.  `--key-file NAME=FILE` (NAME: the dump's device, e.g.
sd1, or its DUID) is copied with mode 0600 and a final newline, as bioctl
wants.  Close leaves the volume attached (`bioctl -d` would clear the
bootable flag installboot set) and, if the target stays busy with no file
open, unmounts it with `umount -f`.  Other softraid levels and key-disk volumes are dumped,
and refused by `load` (`docs/design/openbsd-crypto.md`).

Each target disk must be at least as big as its source, with the same
logical sector size.  `--fit-largest PCT` takes one a little smaller or
bigger: per disk, the largest partition contracts or expands by at most PCT
percent (1 to 50) and everything else keeps its size, identifiers and all.
Nothing is resized in place; `load` remakes the filesystems anyway, so the
fit only chooses other numbers, once, before anything is erased, and `plan`
prints what it changed.  It's for Linux layouts, one filesystem, LUKS or LVM
on the partition, and it refuses the shrink unless the dump's own figures
show the data still fits with room to spare (`src/load/fit.rs`,
`docs/design/layload.md`); a btrfs whose live system the dump measured is held
to the check below instead.  `--fit SRC=PCT` does the same for one source
disk, by at most PCT percent (1 to 99), and `--fit SRC=fill` without a cap:
the largest partition fills a bigger disk, or shrinks as far as the data
lets it on a smaller one.  A disk's own `--fit` wins over `--fit-largest`.
`--fit SRC=fill-lv` is fill on a bigger disk whose largest partition holds
LVM (on it, or inside LUKS on it): the new extents all go to one logical
volume, the root's (else the largest), and its filesystem grows with it.

On Linux, and for ZFS on FreeBSD and MidnightBSD, `load` also holds what the
live system needs to what a btrfs or ZFS pool made here can hold
(`src/load/space.rs`).  `dump` records how much each
btrfs subvolume and ZFS dataset holds, in 60 seconds at most
(`src/btrfs_sizes.rs`).  Where files that were compressed on the source can't
fit a disk where nothing compresses them, `load` refuses before it erases
anything; but only if the backup's own list of files says so too, and never
for a dump without the figures.  Reading that list takes 2 minutes at most; if
it isn't done then, `load` warns and goes on.  `--no-space-check` makes the
refusal a warning.  Copies whose blocks the source shared (`cp` on btrfs, or
on ZFS, the default from 2.3; a ZFS clone) are written out in full, so a system
that has many may not fit a disk of the same size.  It warns too when the live
system may not fit, and names the btrfs snapshots that may be missing at the
end: they alone never stop a restore.  Not looked at: a ZFS pool on whole
disks, without partitions; and that warning leaves out the datasets with
`dedup` on, as how much they will share here isn't known.

## Reporting a bug

```
sudo bko-holt report-bug                       # the last load run, found by itself
sudo bko-holt report-bug --stderr errors.txt   # with an archiver's saved error output
sudo bko-holt report-bug -- layout.json --map vda=/dev/sdb   # a load run of your choosing
```

writes `bko-report-DATE.txt` to attach to an issue
(https://github.com/mchobbit/backotter/issues/new/choose): the versions of
bko-holt, restic-bko, rustic-bko, the image (`.disk/backotter.json` on the
image's root, its boot volume or, on Linux, `/cdrom`), the OS and kernel;
this system's dump; the last `load` run, which `load` records in
`/run/bko-holt/last-load.json` (`/var/run/bko-holt/` on systems other than
Linux; command line, exit status, error output), with the layout it loaded,
its plan and Problems and the target disks' status; and that directory's
`log/load.log` and `/var/log/bko-holt/`.  `load` and `dump` point at it when
they fail.

It's redacted unless `--no-redact` (`src/redact.rs`).  Every hostname,
machine-id, UUID and GUID (ZFS's too), serial number and WWID, label, user
name (from /home, /run/media and Ubuntu's USERDATA datasets), key-file path,
MAC address, e-mail and IP address, MBR disk signature, hostid, repository
(its server, login name and folder too), password-file and ssh-key path, and the server and login name in a
network mount, a URL, `USER@HOST:/PATH`, a network root or a restic or ssh
message (`src/redact/shapes.rs`) gets a pseudonym, the same one in every form
it takes: upper and lower case, with and without dashes, md's colon form,
device-mapper's doubled dashes, GPT's mixed-endian bytes inside EFI load
options and boot code.  Sizes, offsets, feature flags, partition and
filesystem types, kernel device names, models, pool, VG and LV names and the
topology stay, and so do names that identify no one (installers' default
hostnames, labels such as EFI or swap0); the command prints both lists.  The
password in the run's repository address is `REDACTED`, and so is every
argument but the flags' names and the `.json` layout where `load` refused
them, `--no-redact` or not.  It then searches the finished text, whatever it
learned, and names on the terminal, not in the file, what still looks like an
e-mail or IP address.  Compressed parts of boot code (GRUB's core.img) are
left as they are.

The plan in the report is the redacted layout's own, checked against the
original's: mapped back through the pseudonyms it must be the same, byte for
byte.  Disks that `load` recognised by WWID or serial are given to the redacted
layout with `--map`, as the report says.  Where a target already holds the
layout's own partitions, `load` knows them by the real identifiers only, and
the report has the original's plan, redacted, and says why.  The exit status
and the target disks' status are always the original's, redacted.
`src/scenarios.rs` checks that for every fake system, and
`tests/redact_dumps.rs` for real dumps:

```
BKO_HOLT_DUMPS=/bkoscratch/holttest1d/r3all cargo test --test redact_dumps -- --nocapture
```

## Recovery keys

`src/recovery.rs` makes and reads a repository's recovery key: 12 words
from BIP39's English list (`src/bip39-english.txt`, bitcoin/bips' file as
it is), chosen at random (128 bits from the system's random source and
BIP39's 4-bit checksum).  The words, in full, lower case and one space
apart (`recovery::password`, a form that must never change), are the
password of a second repository key (`rustic key add`): no cryptography of
our own, and nothing derived from the passphrase.  `recovery::check` reads
them as people type them back (any case and spacing, the first 4 letters
of each word) and names what's wrong by position: an unknown word with
suggestions, the wrong count, or a checksum that doesn't fit.  Nothing uses
it yet.  `bko-recovery-words` tries it by hand; it is built with bko-holt
but not shipped (the images take `bko-holt` alone):

```
bko-recovery-words new
bko-recovery-words check aban abil able ...   # or the words on standard input
```

## Building

No dependencies; builds offline with Rust 1.95 or later (rustup's: Debian 13's
own, 1.85, is too old):

```
RUSTFLAGS='-C llvm-args=-unroll-runtime=false' cargo build --release
# target/release/bko-holt (and bko-recovery-words)
```

Don't leave that flag out: Rust before 1.100.0 has a fault that can silently
make a wrong program (Rust issue 164297), and the flag stops it.  Our build
scripts add it themselves.  All about it, and when it may go:
`docs/rust-fault-164297.md`.

The shipped Linux binary is built on Chopin by
`testvm/holttest1d/build-holt.sh linux` with rustup's 1.95.0, named in
`RUSTUP_TOOLCHAIN` (`HOLT_RUST_TOOLCHAIN` changes it), never the host's
rustup default: a host whose default changes (Chopin's reinstall reset it)
still builds the same.  1.95 is also the oldest Rust that bko-holt promises
to build with (`rust-version`).  Without that
toolchain it stops and says how to add it (`rustup toolchain install 1.95.0
--profile minimal`).  The other systems build with their own packaged Rust,
1.95 or later, but for Haiku, whose newest is 1.94.1: `build-holt.sh haiku`
passes cargo `--ignore-rust-version` until HaikuPorts has 1.95.  So the code
must not use anything newer than 1.94.1 yet: gate:holt and gate:rescue
check that too (their `haiku` step).

`testvm/list-decisions [NAME]` lists the design decisions marked in the
source (`DECISION(name)`), of every program here.

## Tests

On a Debian 13 machine (the tests say so and fail anywhere else):

```
cargo test
```

- Unit tests (`src/`): every parser on synthetic bytes, on real data from
  BackOtter's hosts (Chopin's EFI variables, the debian13-zfs guest's
  `zpool.cache` and vdev label in `tests/fixtures/`), and whole fake
  systems (`src/scenarios.rs`: a directory tree for each machine's /sys,
  /proc, /dev, /etc and /boot and image files for its disks, laid out as
  the supported systems' installers and BackOtter's test guests lay real
  ones out, through the full dump, redaction and plan: boot setups, stacks
  of LUKS, LVM, md, ZFS and btrfs, and the systems with a boot arm of their
  own, as the list of supported systems above has them).  `src/load/`: argument parsing, the layout
  contract, disk mapping and its refusals, `--fit-largest`'s arithmetic and
  refusals (`src/load/fit.rs`, over every scenario's layout as well), and the
  commands each stage would run, on fake rescue systems; ostree's
  boot-stage check and log labeller run on fake restored trees
  (`src/load/ostree.rs`).
- `tests/realtools.rs`: images made by mkfs.*, mkswap, cryptsetup, sfdisk
  and sgdisk, read by both bko-holt and blkid, dumpe2fs, xfs_db, btrfs,
  cryptsetup and sfdisk; and `--fit-largest`'s own numbers, by applying the
  sfdisk script and mkfs commands it plans to smaller images and reading the
  result back (f2fs and NILFS2 too, so it needs f2fs-tools and nilfs-tools).  A missing tool fails its test
  (`BKO_HOLT_ALLOW_MISSING_TOOLS=1` skips instead).  Needs util-linux,
  e2fsprogs, xfsprogs, btrfs-progs, dosfstools, exfatprogs, ntfs-3g,
  jfsutils, cryptsetup-bin, gdisk and xorriso.
- `tests/cli.rs`: `dump`'s arguments, exit codes, the Debian 13 gate, and a
  dump of the machine running the tests checked against `lsblk` (run it as
  root too: then our own superblock reading is what's checked).
- `tests/load_cli.rs`: `load`'s arguments and exit codes;
  `tests/json_cli.rs`: the `--json` protocol as a program (docs/design/holt-json.md).
- `tests/golden_plans.rs`: `load`'s plan of every dump in the corpus
  (`tests/corpus/GUEST/src.json`, redacted dumps of BackOtter's test guests)
  against the plan kept beside it (`plan.txt`), and five invariants each
  plan must keep (`tests/common/invariants.rs`).  A change to load that
  changes a plan fails it: `BKO_HOLT_GOLDEN=report
  BKO_HOLT_PLANS_OUT=DIR` writes the new plans and what differs to DIR,
  `BKO_HOLT_GOLDEN=bless` rewrites the plans that differ (on Linux, in the
  same commit as the change), and `tests/corpus/README.md` says how the
  corpus was made and how to read a difference.  Its tests are named
  `golden_*`: GateTest2 runs the rest with `cargo test -- --skip golden_`
  and these on their own, in report mode.  `tests/plan_json.rs` holds each plan's `--json`
  document (`plan.json`) the same way (`BKO_HOLT_JSON_GOLDEN=bless`).
- `tests/bs2_plan.rs`: BackShot2's tier 0 (docs/design/backshot2.md), each
  drifted layout planned and held to the same invariants; a no-op unless
  `BS2_PLAN_JOBS` names a file of jobs (results to `BS2_PLAN_OUT`).
- `tests/corpus_build.rs` (ignored by default): builds the corpus from raw
  dumps, `BKO_HOLT_CORPUS_RAW` to `BKO_HOLT_CORPUS_OUT`, on the host that
  holds them (`tests/corpus/README.md`, "Rebuilding it").
- `tests/readme.rs`: this README's list of supported systems against
  `src/osrel.rs`, and that it names each command.
- `src/recovery.rs`: BIP39's published test vectors (128-bit entropy), round
  trips, abbreviations, every problem by position, and what a one-word
  mistake can get past; `tests/recovery_cli.rs`: `bko-recovery-words`.
- `src/redact.rs`, `src/bugreport.rs`: the redaction, and the report.
  `tests/redact_dumps.rs` checks real dumps when BKO_HOLT_DUMPS names a
  directory of them (each `src.json` under it; BKO_HOLT_DUMPS_ALL=1 takes
  every `*.json`).
- `tests/root_stack.rs` (ignored by default): builds md RAID1 + LUKS2 + LVM
  + ext4/XFS and a ZFS mirror on loop devices and checks the dump against
  mdadm, cryptsetup, lvs and zpool; and that `dump --disk` of a disk in use
  has what was last written to its ESP.  It changes the running system, so it
  runs as root in a throwaway guest: GateTest2's layer gate:holt-root does
  that (`testvm/test2/gate/holt-root.sh`).  By hand, a `vm-run --snapshot
  --memory 3072` of testvm's debian13-zfs, with the test binary and
  `bko-holt` copied in and mdadm, cryptsetup, lvm2, xfsprogs and dosfstools
  installed:

  ```
  BKO_HOLT_NEED_ROOT=1 BKO_HOLT_BIN=/root/bko-holt ./root_stack-* --ignored --test-threads 1
  ```

  `BKO_HOLT_BIN` also lets `tests/cli.rs` and `tests/load_cli.rs` run
  outside the build tree.
- `tests/suite.rs`: the suite itself.  Every ignored test says why, in one
  of these forms: `ID: ...`, an open bug it pins (`docs/audit-ledger.md`'s
  id, or OtterGrind2's `og2 KEY`), so it fails until the bug is fixed, and
  then loses its `#[ignore]` (GateTest2 runs these too, and FAILs when one
  passes or its id has no open row there); `root only: ...`; `needs BKO_...`
  or `run by ...`, run by hand.  `cargo test --test suite -- --show-output`
  lists them, each with its kind, name, file and reason.

A test that can check nothing where it runs (not root, a tool or a file that
isn't there) passes, but says so in one line on standard error, which cargo
shows whatever the test's result (`tests/common/skip.rs`):

```
BKO-HOLT-TEST-SKIPPED: load::codes::tests::the_spec_lists_every_code: .../docs/design/holt-json.md isn't here
```

A gate that has what a test needs makes that a failure:
`BKO_HOLT_NEED_SPEC=1` says docs/design/holt-json.md is there
(`the_spec_lists_every_code`), `BKO_HOLT_NEED_ROOT=1` that the tests run as
root with what the root-only ones need (`kernel_flags_cleared_as_root` of
`src/load/unflag.rs`, which isn't ignored, needs inode flags on `$TMPDIR`'s
filesystem).  The root-only ones, for a throwaway guest (`--ignored
--test-threads 1`; gate:holt-root runs them all, and that one):

| test | needs, beside mount, losetup and udevadm |
|---|---|
| `md_luks_lvm_stack` (`tests/root_stack.rs`) | sfdisk, mdadm, cryptsetup, lvm2, dosfstools, e2fsprogs, xfsprogs; md, dm-crypt; 2 GiB in /var/tmp (sparse) |
| `offline_dump_past_the_disks_cache` (`tests/root_stack.rs`) | sfdisk, dosfstools, e2fsprogs, unshare, blockdev; 64 MiB in `$TMPDIR` (sparse); its last part a kernel that makes loop devices of 16 KiB blocks |
| `zfs_mirror_pool` (`tests/root_stack.rs`) | zfsutils-linux and the zfs module; 1 GiB in /var/tmp (sparse) |
| `mdsb::tests::superblock_read_past_the_cache` | nothing more |
| `ovlorigin::tests::decodes_on_the_lower` | `$TMPDIR` on a filesystem with file handles (ext4, btrfs, XFS) |
| `ovlorigin::tests::open_tree_sees_beneath` | the same |
| `ovlorigin::tests::restored_btrfs_end_to_end` | btrfs-progs, e2fsprogs; btrfs, overlay; 384 MiB in `$TMPDIR` |
| `scenarios::zimaos::zimaos_check_past_the_disks_cache` | blockdev |
| `source::view::tests::mounted::layers_are_one_read_only_directory` | unshare; overlay |

`BKO_HOLT_TEST_TMP` moves the tests' scratch files (default `$TMPDIR`);
`SOURCE_DATE_EPOCH` fixes the report's timestamp.

Whole machines are tested by `testvm/holttest1d/` (HoltTest1D).

## License

GPL-3.0-or-later (`LICENSE`, a copy of the top-level one, so the crate builds
from `holt/` alone).  The binary carries the text: `bko-holt --license`.
