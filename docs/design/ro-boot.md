# Booting the stick writes to no disk but itself

Status: approved by the user 2026-12-05 ("Approve", as drafted).  Built
and tested the same day (see "As built").  The shipped image changes at the
next full Linux image build.

The Linux rescue image changes the internal disks of the machine it boots
on, before the user has agreed to anything.  stick-backup.md's Q13 found
it: "EXT4-fs (nvme1n1p1): recovery required on readonly filesystem ...
recovery complete", 2.4 s into boot.  So on a machine that crashed, the
stick replays its journals before `bko-stick-backup` or `bko-realworld-1a`
can refuse them, and before any restore is confirmed.

## Where it happens

casper 26.10.2, in the initrd `slim-base-layer.sh` makes.  `mountroot`
calls `find_livefs` once a second for up to 60 s.  `find_livefs` walks
every disk in `/sys/block` but loop, ram, fd and md.  Every one of them is
a "nice device" (its `DEVTYPE=disk`), dm-* included.  For each partition,
then the whole disk, `check_dev` reads its type and, if `is_supported_fs`
says yes, runs `mount -t TYPE -o ro,noatime` to look for `casper/*.squashfs`
and the casper UUID.  `is_supported_fs` (casper-helpers) says yes to
ext2/3/4, xfs, jfs, reiserfs, vfat, ntfs, iso9660, btrfs and udf.

A read-only mount still writes:

- ext3/4 replays a dirty journal and clears `needs_recovery`.  It also
  cleans up the orphan list when that's set.
- XFS replays a dirty log.
- btrfs replays a log tree (left by an fsync before a crash).

Only a block device that is itself read-only stops them.  Casper's own
comment in `find_cow_device` warns about exactly this, for the
persistence search.  The medium search was never limited the same way.

The same initrd has three udev rules that act on internal disks:

- 64-md-raid-assembly: `mdadm --incremental` assembles every md array (and
  IMSM/DDF containers).  A dirty array then resyncs.
- 69-lvm: with no systemd in the initrd, it runs `lvm vgchange -aay`
  directly.  The activated LVs are dm-* disks, so `check_dev` mounts them
  too.
- 69-bcache: `bcache-register` attaches a cache, which replays its journal
  and writes dirty data back to the backing disk.

The live system (base + layer) runs the same three rules again, plus:

| Unit | What it writes |
|---|---|
| e2scrub_reap.service, at boot | `e2scrub_all -A -r`: lvremove of leftover `*.e2scrub` snapshots in the machine's VGs |
| e2scrub_all.timer, weekly | LVM snapshots of mounted ext4 LVs |
| fstrim.timer, weekly | discards on mounted file systems |
| xfs_scrub_all.timer, weekly | online scrub of mounted XFS, with repair where the file system asks for it |
| mdadm-last-resort@.timer | starts a degraded array 30 s after it appears |
| systemd-pstore.service | moves the firmware's crash records (EFI pstore, ACPI ERST) to /var/lib/systemd/pstore, in RAM, and deletes them from NVRAM |
| systemd-hibernate-clear.service | deletes the EFI variable `HibernateLocation`, so a hibernated system's systemd initrd no longer finds its image |

The last two write NVRAM, not a disk; they are listed because they also
change the machine.

Checked, and nothing to do:

- casper's swap (`casper-bottom/13swap`): it swapons every `/dev/[hsv]d*`
  swap partition unless the user name is `ubuntu-server`.  It is that name
  today only because our `.disk/info` is the stock one.  Q13's boot shows no
  swap.
- ZFS imports are already masked (`build-backotter-layer.sh` MASK_UNITS).
- systemd-gpt-auto-generator: the root is an overlay, not a block device.
- systemd-tpm2-setup (a persistent SRK in the TPM) and the pcr services:
  `ConditionSecurity=measured-os`.  As far as I know, a kernel that GRUB
  boots doesn't meet it; a UKI that systemd-stub boots does.  Not tested
  on a machine with a TPM.
- udisks2 isn't installed.  multipathd, open-iscsi, lvm2-monitor and
  blk-availability don't write at boot.
- casper's persistence and log partitions: off, because of `nopersistent`.
  `10driver_updates` and `20iso_scan` run only when their kernel options
  are set.

## The fix

Recommended, in two parts.  Both ship in the next full Linux image build.

**1. The initrd looks at no disk but the live medium.**  The medium is
ISO 9660: partition 1 of the stick (amd64, and arm64 with
`partition_offset=16`), or a whole CD.  The kernel's isofs is read-only,
so a probe mount of it can't write.  `is_supported_fs` becomes:

```sh
is_supported_fs(){
    [ "${1}" = iso9660 ]
}
```

Every other file system on every disk is still identified (`fstype`,
`blkid` read) but never mounted.  `13swap` becomes a no-op, so swap
doesn't hang on the user name.  The three udev rules are masked in the
initrd: empty files with the same names in `etc/udev/rules.d`.

`make-img.sh` does this to the slim's initrd.  It appends a small newc
cpio after it (padded to 512 bytes): the patched casper-helpers, the
no-op 13swap and the three masks.  The kernel unpacks concatenated
archives in order, and later files replace earlier ones.  Checked on
Chopin with slim-20261120's kernel and initrd: an `/init` appended this way
is the one that runs.  The padding matters, because the initrd is
83306719 bytes and a cpio header must start on a 4-byte boundary.  The build takes
casper-helpers from the slim's own initrd (`unmkinitramfs`).  It fails if
`is_supported_fs` isn't the 9-line function above.  It also fails if
`check_dev` stops calling it before its mount.  So a new casper can't
silently undo the fix.

The patch could live in `slim-base-layer.sh` instead, which makes the
initrd.  But then only a new slim would carry it: the image round reuses
`server/slim` (slim-20261120).  `make-img.sh` reaches the next round
with no new base.

**2. The live system assembles, activates and trims nothing on its own.**
The layer gets the same three udev masks:
`stick/layer/etc/udev/rules.d/{64-md-raid-assembly,69-lvm,69-bcache}.rules`,
comment-only files.  These are also the files make-img.sh puts in the
initrd, so there is one copy.  `MASK_UNITS` gains e2scrub_reap.service,
e2scrub_all.timer, fstrim.timer, xfs_scrub_all.timer, systemd-pstore.service
and systemd-hibernate-clear.service.

Since 2027-01-02 the layer has more tools for whoever sits at the console
(rescue-tui.md, "More tools"), and keeps what they bring from acting by
itself.  So `MASK_RULES` has five names, and `ro-boot-udev-masked` looks for
all five:

- 85-hdparm.rules, and hdparm's sleep hook (removed): they send a power
  setting to the disks.
- smartmontools.service (`smartd`): it watches the disks.
- 70-nvmf-autoconnect.rules, nvmf-autoconnect.service,
  nvmefc-boot-connections.service and nvmf-connect-nbft.service: they attach
  NVMe disks over a network.

These are masked in the layer only: the initrd has none of those packages, and
still gets the first three masks alone.

Nothing on the stick relies on what's masked:

- bko-holt creates its arrays and VGs itself, activates with
  `vgchange --activate y`, and only stops arrays it finds.
- bko-stick-backup and bko-realworld-1a refuse md, LVM and bcache.
- A user in the shell can still run `mdadm --assemble --scan`,
  `vgchange -ay` or `zpool import`.

### Not chosen

- **Mount the candidates with `ro,noload` (ext*), `ro,norecovery` (XFS),
  `ro,nologreplay` (btrfs).**  It needs an option per file system type.
  It also misses the ones casper probes without such an option (jfs,
  reiserfs, ntfs), and it still mounts the machine's file systems.  As I
  understand ext4, `noload` doesn't stop its orphan cleanup, which writes.
- **Probe only the boot device** (`live-media=` by label or partition
  UUID, from GRUB).  casper falls back to the full scan when that device
  is late or missing, so it narrows the problem without closing it.  And a
  label is shared by the whole stick and its partition 1.
- **Make every internal disk read-only at block level** (a udev
  `blockdev --setro` rule, as forensic live systems do).  This is the
  strongest, but every tool that writes would need `--setrw` first:
  bko-holt load, bko-rescue, a user's `mount` in the shell.  It changes
  the stick's behaviour far beyond this bug.

## Tests

`testvm/realworld/ro-boot-qemu.py`, new.  It runs on the farm through
pick-host and cmp-run.sh.

1. Seed: the stick builds a "zoo" on a blank 2 GiB internal disk:
   - a dirty ext4 (`xfs_io -x -c 'shutdown -f'`) and a dirty XFS
   - swap
   - a dirty md RAID1 with ext4
   - an LVM VG with a dirty ext4 LV
   - btrfs with a log tree
   - bcache in writeback with dirty data
   - an exported ZFS pool

   Then it crashes with sysrq-o.
2. Boot the stick to its shell, under UEFI and BIOS, with a copy of that
   disk.  Wait 60 s and power off.  The whole disk's sha256, and each
   partition's, must be unchanged.

Q13 of `stick-backup-qemu.py` then dirties the data ext4's journal before
the stick boots: in its seed boot, `shutdown -f` and an abrupt power-off,
instead of debugfs from the booted stick.  It must be refused by name,
with the partition byte-identical.

The seed crashes with sysrq-b and `-no-reboot`, not sysrq-o.  A power-off
runs md's reboot notifier, which marks every array clean.

Measured on the current image (dev.20261201.bf65165), before the fix, on
Chopin, run 20261205-195841.  UEFI and BIOS changed the same 4 KiB blocks.
Every write was already there when SSH came up; none came in the next 60 s
or at power-off.

| Partition | Holds | Changed | Why (console) |
|---|---|---|---|
| p1 | ext4, journal dirty | 2 blocks | `recovery required on readonly filesystem ... recovery complete`, 2.4 s |
| p2 | XFS, log dirty | 553 blocks | `Starting recovery` / `Ending recovery` |
| p3 | swap | no | `swapon --show` empty |
| p4, p5 | md RAID1, active at the crash | its superblock, each | `not clean -- starting background reconstruction`, `resync of RAID array md127` |
| p6 | LVM, ext4 LV dirty | 2 blocks | VG autoactivated, then `EXT4-fs (dm-0): recovery required ...` |
| p7 | btrfs, log tree | 28 blocks | `start tree-log replay`, generation 9→10 |
| p8, p9 | bcache, writeback, dirty | 769 and 9 blocks | `Caching nvme0n1p8 as bcache0`, `journal replay done`, the dirty data written back |
| p10 | exported ZFS pool | no | no pool imported |

Every write happened in the initramfs, at 1.8-2.9 s.  The ext4 inside the
md array was not replayed: casper skips md devices, so only the array's
resync wrote.  e2scrub_reap ran without a VG snapshot to remove.  The
timers were armed, but none fired.

### As built (2026-12-05)

The fix is as proposed above, with these differences:

- `lsinitramfs` can't list the whole new initrd.  Its zstd stops at the
  bytes after the compressed archive, so the build lists the appended
  archive itself with `cpio -t`, from its offset.
- The archive has no "." entry, which would set the initrd root's mode.
  Its directories are 755 and its files carry the slim initrd's mtime, so
  the same inputs make the same bytes.
- `cpio` and `initramfs-tools-bin` join the Linux host tools: img_inputs.py
  `HOST_TOOLS_LINUX`, img_seed.py, img-seed-host.sh, img-speed.md §3.2.  So
  every host's Linux base digest changes once.  All six hosts have
  cpio 2.15+dfsg-2 and initramfs-tools-bin 0.148.4.
- The layer's checks also die if a rule mask is missing (`MASK_RULES`).
- boot-test.py's `stick/linux/checks.sh` now checks every booted image too:
  `ro-boot-units-masked`, `ro-boot-udev-masked` and `ro-boot-initrd`.  I
  added them after the proof below.  All three pass on a rebuilt
  dev.20261205 in all four boot modes.  The initrd check's text appears
  once in that image and not at all in dev.20261201.bf65165.

Proof, all on Chopin with a private image built from this tree
(dev.20261205, the layer and `make-img.sh --test`; no `images/` set
touched):

- ro-boot-qemu.py, run 20261205-200718: under UEFI and BIOS, all ten
  partitions and the whole disk have the same sha256 at the shell, 60 s
  later and after power-off.  No line on the console about recovery,
  replay or resync.  No array, VG, bcache or swap came up.
- boot-test.py: uefi-secureboot, uefi, bios and the CD all pass.
- Q13, dirty before boot:
  - On the current image (dev.20261201.bf65165) it fails: the boot
    replays the journal, so `bko-stick-backup` finds the file system clean
    and backs it up (exit 0).
  - On the new image it passes: the journal is still dirty after boot,
    the run is refused naming the partition, and the stick, the internal
    disk and the data disk hold no writes.
- Not tested: arm64.  The same code path runs there, on Bigfoot's slim.

## Two sticks (2026-12-05)

Found on real hardware the same day: with two BackOtter Linux sticks
plugged in, the firmware booted stick B's loader (UEFI BootNext), but the
system had stick A's ISO mounted at /cdrom.  `bko-stick-backup` takes the
stick from /cdrom, so it would have grown partition 4 on A and written the
backup there.  `bko-realworld-1a` and BackShot1 read their config from
/cdrom's BACKOTTER the same way.

### Why

Every build carried the stock ISO's identity: ISO 9660 UUID
`2026-10-11-00-23-25-00`, and `.disk/casper-uuid-generic`
`5f037186-…`, the same value as the slim initrd's `conf/uuid.conf`.  So:

- **GRUB.**  Ubuntu's signed `grubx64.efi` has a memdisk config.  It
  takes `/boot/grub` on the partition it was loaded from as its prefix.
  The EFI partition has no `/boot/grub`, so the config runs
  `search --file --set=root /.disk/info`.  That takes the first disk with
  the file, any BackOtter or stock Ubuntu stick, and reads that disk's
  menu, kernel and initrd.  GRUB lists UEFI disks by device path, so a
  disk on a lower PCI slot or USB port comes first.  BIOS GRUB is rooted on
  BIOS drive 0x80, the booted disk, and never searched.
- **casper.**  `find_livefs` mounts the first ISO 9660, in `/sys/block`
  order, whose `.disk/casper-uuid-*` matches the initrd's.  Every stick
  matched.  And `check_dev` skips an ISO 9660 whose UUID it has tried
  already (`$tried`): an older stick booted beside a newer one, the newer
  first, found no live file system at all (seen in QEMU).
- GPT GUIDs already differed per build: xorriso draws them at random.
  Only byte-identical copies share them.

### The fix (make-img.sh, "Which stick boots")

1. **Each build has its own identity.**  The marker's `image_id` goes
   into `.disk/casper-uuid-generic` and into the appended initrd archive's
   `conf/uuid.conf`.  So casper's own search accepts only sticks of this
   build.  The GPT disk GUID is set to the image_id as well
   (`-boot_image any gpt_disk_guid=`), and xorriso derives the partition
   GUIDs from it.  The ISO 9660 UUID is the build's time
   (`-volume_date uuid`, its last two digits from the image_id).
   md5sum.txt is updated.  The build dies unless the ISO has exactly one
   `.disk/casper-uuid*` and the initrd exactly one `conf/uuid.conf`, and
   checks the GPT disk GUID and the ISO 9660 UUID of the result.
2. **GRUB roots on its own stick.**  The EFI partition (appended
   partition 2, also the UEFI El Torito image) gets `boot/grub/grub.cfg`.
   So the prefix exists and the memdisk config never searches.  That file
   takes the disk from `$root`, the EFI partition GRUB was loaded from
   (`$cmdpath` is empty in Ubuntu's GRUB, under UEFI and BIOS), roots on
   that disk's ISO 9660 (`,gpt1`, else the whole disk, whichever has
   `.disk/backotter.json`), exports `bko_boot_disk`, and sources its
   `boot/grub/grub.cfg`.  If this stick has no ISO 9660 with the marker,
   it searches as the stock config does; if that finds nothing, it reads
   `$cmdpath/grub.cfg` as the stock one would, never itself again.
   Nothing else in the partition changes, and no signature covers that
   file, so shim and GRUB boot under Secure Boot as before.  The build
   checks the result: the partition must be byte-identical to the one it
   made.
3. **The menu pins casper, when it can tell.**  `grub.cfg` (UEFI and
   BIOS, amd64 and arm64) takes the booted disk from `bko_boot_disk`
   (UEFI), else `$cmdpath`, else, under BIOS only, `$root`.  When `$root`
   is on that disk, `probe --part-uuid` of the GPT partition GRUB rooted
   on (or, rooted on the whole disk, partition 1 if it has
   `.disk/backotter.json`) gives `live-media=/dev/disk/by-partuuid/<uuid>
   live-media-timeout=30` to every BackOtter entry (since 2026-12-06 the
   two "Back up this PC to this stick" entries of stick-backup-boot.md too:
   their boot is a rescue boot plus `bko.stick-backup`, and writes nothing
   before bko-stick-backup's `YES`; and the two "Restore this PC from this
   stick" entries of stick-restore-boot.md, shown only when the stick's
   partition 4 holds `restorable.json`: `bko.stick-restore`, nothing
   written before its `ERASE`, partition 4 only ever mounted read-only).  An older stick's
   GRUB, which searched and found this menu on another stick, gives no
   booted disk: no `live-media=`, so bko-stick-lib refuses.  If anything
   else is missing (a CD, no GPT, probe fails), the entries boot as before,
   without them.  A CD under BIOS is GRUB's `hd16` or higher (BIOS drive
   0x90 and up, GRUB's own test for a CD); a pin needs `hd0` to `hd15`
   (since 2026-12-06, "CD boots" below).  Under UEFI a CD is `cd0`, which
   never matched.  `regexp`, `probe`, `part_gpt` and `test` are built into
   Ubuntu 26.10's signed `grubx64.efi` (read from its module list), and
   the Secure Boot boots below pass.  BIOS GRUB loads them from the ISO's
   `boot/grub/i386-pc`.  (A first version handed over to the booted disk's
   menu by `$cmdpath`; with `$cmdpath` empty it could never run, and
   pinned the other stick's own partition instead.  It is gone.)
4. **casper takes live-media= first.**  `find_livefs` tries `LIVEMEDIA`
   first, skipping the UUID check, and autodetects only once its try count
   reaches `LIVEMEDIA_TIMEOUT`.  But casper 26.10.2 never sets
   `LIVEMEDIA_TIMEOUT` from the command line.  So the appended archive adds
   `conf/conf.d/backotter-live-media.conf`, which init sources before
   mountroot and which sets it from `live-media-timeout=`.  The archive
   also carries a copy of `scripts/casper` with one line changed: it
   asks `check_dev` only when `LIVEMEDIA` exists (`[ -e ]`, since
   2026-12-06, "CD boots" below), and mounts `readlink -f` of it.
   Mounted by the by-partuuid link, /proc/self/mountinfo names /cdrom's
   source `/dev/disk/by-partuuid/…`, and `bko-holt stick` takes the disk
   from that name.  The build dies
   unless that line, the `LIVEMEDIA_TIMEOUT` test and init's conf.d loop
   are there exactly as expected.
5. **Sticks of one IMG become distinct.**  Every stick written from the
   same IMG has the same PARTUUIDs, so `live-media=` can't tell two of them
   apart.  `bko-stick-backup`'s first run, which writes the GPT anyway to
   add partition 4, gives the stick new disk and partition GUIDs (`sgdisk
   -G`, in the same sgdisk call, inside the sector 0 save and restore).
   GRUB reads the PARTUUID at each boot, so the next boot pins the new
   one.  For the rest of the boot, `$RUN/moved-partuuids` maps the old to
   the new, and `one_stick` takes the boot's old `live-media=` through it.

### The guard (bko-stick-lib, `one_stick`)

`find_stick`, used by both `bko-stick-backup` and `bko-realworld-1a`
before anything is written, now refuses, naming what to unplug (device,
model, size, serial), when:

- `live-media=/dev/disk/by-partuuid/X` is on the command line and /cdrom's
  partition isn't X (nor X's new name since `sgdisk -G`).  The system came
  up from another stick than the one booted.
- Another disk has a partition with /cdrom's PARTUUID.  That is an
  identical copy (two sticks written from one IMG, neither run yet), and
  which of the two /cdrom is can't be told.
- There's no `live-media=` (an older image, an older stick's GRUB, or
  GRUB couldn't tell), and another disk carries a BackOtter image: an ISO
  9660 and a BACKOTTER partition, or an ISO 9660 with
  `.disk/backotter.json`, mounted read-only to look.

A refusal stands for the rest of the boot (`$RUN/refused-two-sticks`,
on /run): unplugging a stick doesn't change which one the system came up
from.  Two identical sticks, refused; the booted one unplugged without a
reboot; the other, which casper may have mounted, must not then be grown.
The message already says to boot again.

A stick of another build is allowed when the pin matches: its own UUID
keeps casper off it.  So is a stick of the same build once either of the
two has had its first run.

BackShot1's `bs1-to-stick`, which points BootNext at the stick from the
installed system, refuses too when more than one disk has a BACKOTTER
partition (or picks bs1.conf's `STICK_SERIAL`).

### Not covered

- Two sticks made before this fix: whichever system comes up is an old
  one, without the guard.  A new stick and an old one are covered both
  ways: a new stick booted comes up as itself; an old stick booted whose
  GRUB lands on the new stick's menu gets no `live-media=`, and the guard
  refuses (Q17).
- Two sticks written from one IMG, both before their first run: the guard
  refuses ("identical copy") until one is unplugged.
- `bko-holt stick` and bko-rescue took /cdrom at its word until
  2026-12-09.  Since then `bko-holt stick --json` holds the stick it found
  to the same guard (`two_sticks_linux` in holt/src/stick.rs: the state
  `two_sticks`, holt-json.md), read from udev's records with no mount, so
  bko-rescue reads no config and writes no restore log or report to a stick
  it can't be sure of; its Two BackOtter sticks message gives bko-holt's
  reason, Retry and Shell.  It honours a shell tool's refusal in this boot
  but writes none of its own (it writes nothing), and the shell's look
  inside an ISO 9660 for `.disk/backotter.json` (a BackOtter CD beside the
  stick, no `live-media=`) isn't made there.
- A CD (or El Torito boot of a stick) beside a second stick: no GPT, so no
  `live-media=`; casper's own UUID search still keeps other builds out,
  but two copies of one build aren't told apart, and the guard refuses.
- `toram`: not tried with two sticks.
- arm64: the same code, untested.  Its `grubaa64.efi` module list wasn't
  read (no arm64 ISO on the build hosts used).  If `regexp` or `probe` is
  missing there, the menu boots as before.
- A stock Ubuntu stick booted beside a BackOtter one may come up as
  BackOtter (its GRUB searches): no `live-media=`, and the BackOtter
  stick is the only BackOtter disk, so the guard allows it; that stick
  then is the one the tools use, which is what the person sees.

### Tests

- boot-test.py `--other-stick IMG2`: a copy of IMG2 with its own GPT
  GUIDs (`sgdisk -G`) and `hostname=bkoothers` in its menu, on
  virtio-scsi in PCI slot 3, before the USB controller (slot 16).  Linux
  numbers it sda, and under UEFI GRUB lists it first.  Under UEFI it has
  boot index 1 (OVMF connects only disks with one) and no `EFI/` on its
  EFI partition, so OVMF can't boot it and boots the stick (index 2).
  `stick/linux/two-stick-checks.sh` checks the order
  (`other-stick-first`), that /cdrom is on the booted stick (by serial),
  that /cdrom's marker is the booted image's, and that the menu was the
  booted stick's (`booted-stick-menu`: `hostname=backotter`, not
  `bkoothers`).  IMG2 may be IMG itself: the same build on a second stick,
  told apart only by `live-media=`.  `--no-esp-menu` boots a copy of IMG
  without `boot/grub` on its EFI partition, as an older stick: under UEFI
  its GRUB finds the other stick's menu, by design, so
  `stick/linux/oldmenu-checks.sh` replaces two-stick-checks.sh and the
  `hostname` and `live-media` checks: the menu was the other stick's
  (`hostname=bkoothers`), it named no partition (no `live-media=`), and
  `bko-stick-backup --dry-run` refuses.  `checks.sh` gains
  `casper-identity` and `config-checks.sh` gains `live-media` for every
  boot.  boot-modes.sh has `uefi-2stick`, `uefi-secureboot-2stick`,
  `bios-2stick` (IMG beside a copy of itself) and `uefi-2stick-oldmenu`
  for an image round, and `cdrom-uefi` (the image as a CD under UEFI, as a
  BMC's virtual media may attach it, beside `cdrom`, its BIOS boot).
  Since 2026-12-06 (the user's "Yes. Add them") img-one.sh's Linux modes
  are `bios uefi uefi-secureboot cdrom uefi-2stick bios-2stick`, so every
  image round boots both; img-lanes.sh's RAM-disk reservation holds their
  second sticks (img-speed.md §9, "Two sticks in the round").  The other
  two-stick modes and `cdrom-uefi` stay out of the round.
- make-img.sh runs `grub-script-check` (grub-common) on both GRUB configs,
  the EFI partition's and the menu, and stops on a syntax error; without
  the tool it warns and builds.  test_arm64_image.py's MakeImgMenu builds
  from a fake ISO with the EFI partition, casper UUID and initrd parts
  make-img.sh checks, and compares the menu and the EFI partition's
  grub.cfg (Linux hosts only).
- stick-backup-qemu.py Q16-Q19 (stick-backup.md).  There both sticks are
  on USB, the other on the lower port with boot index 3, so that it is
  external to the tools and GRUB lists it first.

Results, 2026-12-05 (second round, after an independent review), with
two `make-img.sh --test` builds of this tree, A and B (the Dec 1 layer),
and dev.20261201 ("Dec 1", from before the fix).  boot-test.py on Cage and
Copland, logs in `~/backotter-work/twostick2-wt/logs/` there; the
stick-backup runs on Chopin, in `~/backotter-work/twostick2-wt/runs/`:

- **Control, the bug reproduced with both disks visible:** Dec 1 booted
  beside a copy of itself (Cage, `control-uefi`): the other stick's menu
  (`hostname=bkoothers`) and /cdrom on the other stick.  Under BIOS
  (`control-bios`) GRUB used the booted stick's menu, and casper still
  mounted the other.
- **Fixed, both disks visible, the other first for Linux and GRUB:** A
  beside B (`ab-uefi`, `ab-uefi-secureboot`, `ab-bios`), A beside a copy
  of A with new GUIDs (Copland `same-uefi`, `same-bios`,
  `same-uefi-secureboot`: only `live-media=` tells them apart), and A
  beside Dec 1 (`adec1-uefi`, `adec1-bios`): every one came up from A
  through A's menu, `live-media=` A's partition 1, /cdrom /dev/sdb1.
- **An older stick booted beside A** (`dec1a-uefi`): Dec 1's GRUB found
  A's menu, which named no partition (no `live-media=`); the system came
  up from A, so bko-stick-lib refuses (Q17).  Under BIOS (`dec1a-bios`)
  Dec 1 came up as itself.  Before the per-build ISO 9660 UUID, Dec 1
  beside B didn't boot at all (casper's `$tried`).  `noesp-uefi` (A
  without its EFI partition's `boot/grub`, beside B) is the same case.
- **live-media-timeout= takes effect** (Cage, `timeout-A4`,
  `timeout-A4-badpin`): A with its menu's pin made to name no partition
  reached login in 52 s against 23 s, casper waiting its 30 tries before
  its own search.
- The only other failing checks were `ro-boot-units-masked` and
  `ro-boot-udev-masked` (and Dec 1's `casper-identity` and `live-media`),
  which come from the Dec 1 layer the test builds reused and from Dec 1
  predating the fix.
- stick-backup-qemu.py, run 20261205-224031: Q16, Q17, Q18 and Q1 PASS;
  Q19 PASS in run 20261205-224855 (the first run's one failure was the
  test's own: it counted snapshots on `LABEL=BKOBACKUP`, which both sticks
  had).  Q1, Q2 and Q3 PASS in run 20261205-225255: the stick with its new
  GUIDs boots under SeaBIOS and OVMF, and the next boot's `live-media=`
  names the new PARTUUID.  Q10 (an `--exclude /home` backup, restored
  and booted) PASS in run 20261205-225635.

Third round, 2026-12-05 (after a second review), on Chopin, with a
`make-img.sh --test` build of this tree, A5 (its build ran
`grub-script-check` on both configs), whose Dec 1 layer was given this
tree's `bko-stick-lib`, `bko-stick-backup` and `bko-realworld-1a`, and B5
(the same): boot-modes.sh in `~/backotter-work/twostick3-wt/logs/modes/`,
stick-backup runs in `~/backotter-work/twostick3-wt/runs/`:

- `uefi-2stick-oldmenu`: the other stick's menu (`hostname=bkoothers`), no
  `live-media=`, and `bko-stick-backup --dry-run` stopped with "another
  BackOtter stick is plugged in", naming the booted stick (BKOBOOT).
- `uefi-2stick` and `uefi-secureboot-2stick`: up from A5 through its own
  menu, `live-media=` /cdrom's partition, /cdrom on the booted stick.
- `cdrom-uefi`: boots and passes every check (no `live-media=` check on a
  CD).
- The only failures, in every mode: `ro-boot-units-masked` and
  `ro-boot-udev-masked`, from the Dec 1 layer.
- stick-backup-qemu.py run 20261205-233217: Q16 (now also refused after
  the stick that isn't /cdrom is unplugged), Q18 and Q19 (now also S
  grown beside an ungrown T, and `live-media=` checked against the booted
  stick's partition 1 in every boot) PASS, no failed check.

### CD boots (2026-12-06)

The image built from a7051321 on didn't boot as a CD under BIOS: casper
stopped with "Unable to find a medium containing a live file system",
with or without ro-boot-zoo's disks (found by cb2da703's round test; the
rounds above ran `cdrom-uefi`, never `cdrom`).  Two faults together:

- **GRUB pinned a CD.**  A BIOS boots a CD as a drive from 0x90 up, which
  BIOS GRUB names `hd16` or higher (and `cd0`); `,gpt1` on it reads the
  hybrid image's GPT, so the menu gave `live-media=` partition 1's
  PARTUUID (the GRUB test below removes it, so the name is confirmed only
  that far).  Linux shows a CD no
  partitions, so that device never comes.  Under UEFI a CD is `cd0`, never
  pinned, which is why `cdrom-uefi` passed.
- **casper never searched.**  `check_dev` starts with
  `[ -e "$devname" ] || continue`.  Under the initrd's busybox ash a
  `continue` in a function called inside mountroot's `while` loop (through
  `$(find_livefs $i)`) ends find_livefs at once, before its
  `LIVEMEDIA_TIMEOUT` test and its own search, on every try (the slim's
  busybox 1.38.0; dash and bash go on).  So "after 30 tries casper
  searches" held only for a device that exists: `timeout-A4-badpin` above
  named `/dev/disk/by-partuuid/`, a directory.

The fix, keeping the pin on USB, the guard and each build's identity:

- PIN_CFG gives no `live-media=` under BIOS unless the booted disk is
  `hd0` to `hd15` (GRUB treats a boot drive from 0x90 up as a CD).  A CD
  boots as it did before the two-stick fix; bko-stick-lib, seeing no
  `live-media=`, refuses only when another BackOtter disk is there.
- The patched find_livefs line asks `check_dev` only when `LIVEMEDIA`
  exists, so a pinned device that never comes (any medium) costs
  `live-media-timeout=` tries, then casper searches by this build's UUID
  and bko-stick-lib refuses, /cdrom not being the pinned partition.
- Tests: checks.sh's `cd-unpinned` (a CD: no `live-media=`);
  test_arm64_image.py's `test_live_media_that_never_comes` runs the
  patched and the stock find_livefs under busybox with a `LIVEMEDIA` that
  doesn't exist (HEAD's make-img.sh fails it: no try ever searches).  A
  change to the pin or the casper patch reruns `cdrom` and `cdrom-uefi`
  with the two-stick modes.

Results, `make-img.sh --test` builds of this tree with dev.20261206's layer
(from cb2da703's round test image), boot-modes.sh with the zoo, on Cage and
Czerny, logs in `~/backotter-work/cdfix-wt/logs/` there:

- HEAD's image (dev.20261206, Czerny `head-*`, `head-nozoo-*`): `cdrom`
  fails with and without the zoo (`live-media=` partition 1; 60 silent
  tries, then casper's message); `cdrom-uefi` passes, no `live-media=`.
- The fix (Cage `fixed-20261206-063321`): `cdrom`, `cdrom-uefi`, `bios`,
  `uefi`, `uefi-secureboot`, `uefi-2stick`, `bios-2stick` and
  `uefi-2stick-oldmenu` all pass, no failed check, zoo ok; the CDs reach
  login in 21-22 s, no `live-media=`.
- The casper half alone (GRUB's CD test taken out, Czerny `norule-*`):
  the CD gets `live-media=` and still reaches login, in 50 s (30 tries),
  and only `cd-unpinned` fails.

### On real hardware (2026-12-06)

The Thinkpad (Lenovo A100, UEFI, Secure Boot off) with the round-20261206
image on a SanDisk 128 GB stick (after its first bko-stick-backup run, so
with its own GUIDs) and the BackShot1 stick (a PNY 64 GB, dev.20261201,
before this fix) both plugged in.  Logs on mybig512,
`backshot1/stick-backup-r/20261206-071817/twostick-*`.

- Booted by the firmware's entry for the SanDisk's ESP: GRUB read the
  ESP's grub.cfg with `$root` `hd0,gpt2`, `$prefix` `(hd0,gpt2)/boot/grub`
  and `$cmdpath` empty (a temporary menu put them on the kernel's command
  line), saw both sticks' partition 1 (hd0 the SanDisk, hd1 the PNY), and
  pinned `live-media=` to the SanDisk's partition 1.  bko-stick-backup found
  the stick from the pin, left the PNY and mybig512 alone, and added a
  snapshot: PASS.
- The firmware's one-time boot is not to be trusted with a second stick:
  at power-on it made its own "UEFI: <device>, Partition 2" entries for the
  plugged-in sticks and dropped the entry `efibootmgr -C` had made for the
  SanDisk, and BootNext's number then named the PNY's.  So the PNY's old
  GRUB ran, searched, found the SanDisk's menu first, and booted it with no
  `live-media=`.  casper's per-build UUID still took the SanDisk's
  squashfs, and the guard refused: "another BackOtter stick is plugged in
  ... Unplug the other one", nothing written.  The covered case "an old
  stick booted whose GRUB lands on the new stick's menu", on hardware.
  After a stick's first run (`sgdisk -G`) the entry made before it is stale
  too; read the entry number from `efibootmgr -v` by the ESP's PARTUUID
  just before setting BootNext.

## Other images (survey only)

Since measured, and fixed for FreeBSD, Haiku, NetBSD and OpenBSD:
`ro-boot-other.md` (2026-12-06).  The survey below is as written before.

None of them sets up a mount, swap, fsck or import of an internal disk.
Each roots on the stick by label or DUID, or on a RAM disk, with dump and
swap off.  What's left is OS defaults the builds don't touch.  This is
from knowledge, not tested; each is a follow-up:

- **FreeBSD**: GEOM_RAID is in GENERIC with `kern.geom.raid.enable=1`.
  graid tastes and may rewrite Intel RST/DDF/Promise metadata.
  `rc.d/gptboot` clears `bootonce` and `bootfailed` attributes on any
  disk.
- **NetBSD**: `RAID_AUTOCONFIG` configures autoconfig RAIDframe sets and
  marks their labels dirty.  `rc.d/raidframeparity` (`raidctl -P all`) can
  rewrite parity.
- **OpenBSD**: softraid assembles RAID and CRYPTO volumes (keydisk
  present) at boot.  There is no knob for it.
- **DragonFly**: nothing found (`rc.d/pfi` is already removed).
- **illumos**: nothing found.  Kayak's own miniroot service list isn't in
  the repo.
- **Haiku**: mount_server mounts "previous" fixed volumes and "all"
  removable ones read-write, and the stick keeps that state.  A BFS mount
  replays its journal.

## The RTC (2026-12-23)

chrony's `rtcsync` (in Ubuntu's `chrony.conf`) tells the kernel the clock
is synced, and the kernel then writes the system time to the machine's RTC
every 11 minutes, in UTC.  A machine that keeps its RTC in local time (one
that also boots Windows) comes back from a rescue session with its clock
off by its time zone.  systemd-timesyncd does the same once it syncs, and has
no setting to stop it.

Chosen (the user approved the rescue/stick audit's F20 fix, 2026-12-23):
no `rtcsync`, NTP kept.  `build-backotter-layer.sh` comments `rtcsync`,
`rtcfile` and `rtcautotrim` out of every file in the base's `/etc/chrony`
(`no_rtc_sync`; chrony's directives are case-insensitive), and refuses a
`chrony.conf` that reads settings from outside `/etc/chrony` or a symbolic
link there.  It masks `systemd-timesyncd.service` (MASK_UNITS), and the
report says which.  chrony still sets the stick's own clock: without
`rtcsync` it leaves the kernel's clock marked unsynced, so the kernel never
writes the RTC.  This ships with the next full layer build: a refresh
(`--refresh-from`) keeps its parent's layer (img_inputs.py's C2) and only
notes in its report that the parent still syncs the RTC.

## Follow-ups, not in this change

- The ro-boot test in every image round (`boot-test.py`), so a new casper
  or base can't bring this back unnoticed.
- The BSD and Haiku items above, each needing a boot test first.  The
  user asked for a prompt to start that later; it is below.

### Prompt for the other images (user, 2026-12-05)

```
Make sure booting the FreeBSD and Haiku rescue images never writes to any
disk but the stick itself, the guarantee docs/design/ro-boot.md gave the
Linux image (read it first). Cover NetBSD, OpenBSD, DragonFly and illumos
too where it's cheap.

The suspects, from reading the builds only and never tested (ro-boot.md,
"Other images"):
- FreeBSD: graid (GEOM_RAID in GENERIC, kern.geom.raid.enable=1), and
  rc.d/gptboot clearing bootonce/bootfailed on any disk.
- Haiku: mount_server mounts "previous" fixed volumes and "all" removable
  ones read-write, BFS replays its journal on mount, and the stick keeps
  that state across boots.
- NetBSD: RAID_AUTOCONFIG and rc.d/raidframeparity.
- OpenBSD: softraid's boot-time assembly.

1. Measure first. Extend testvm/realworld/ro-boot-qemu.py (or a sibling) so
   its seeded-dirty internal disk carries each OS's own volumes, seeded by
   that OS's stick or a test guest. For FreeBSD:
   - UFS with SU+J left dirty by a crash after writes
   - one exported ZFS pool and one left imported
   - GELI and gmirror
   - an Intel RST or DDF graid volume, if graid can label one in QEMU
   For Haiku:
   - BFS with a dirty journal
   - a BFS volume recorded as mounted at the stick's last shutdown, on a
     fixed disk and on a USB one
   Keep the Linux disk's ext4, XFS, btrfs, md and LVM too.
   Boot each image the way boot-test.py does for that platform, in every
   mode it supports. Wait a minute at its shell, then power off. Compare
   the sha256 of the whole disk and of each partition, and check that the
   disk's overlay holds no writes. Record what changed and the console
   lines that show why.
2. Write a short design note: what wrote, the smallest robust fix per
   platform, and the alternatives rejected. Wait for my approval before
   building.
3. Build the fixes into stick/<platform>/build.sh. Rebuild the images in a
   private BKO_IMG_DIR on the farm (never move the real images/ sets), and
   rerun step 1: everything unchanged.
4. Propose a regression guard for every image round: boot-test.py attaches
   a pre-seeded dirty disk to every platform's boot and fails if its
   sha256 changes, with the seeded disk kept among the rebuild inputs.

House rules: work on main, no branches, don't push. Every build and test
goes through testvm/pick-host and ~/backotter-work/cmp-run.sh --reserve,
in /mnt/bko-ram. Never pkill or pgrep by name or user. Never run
sync-hosts.sh from a copy: rsync to ~/backotter-work/<name>-wt instead.
Source changes go to High-effort subagents. Don't start an image round.

Done: measured before and after, the note approved, the fixes committed on
main, the regression guard built or proposed.
```
