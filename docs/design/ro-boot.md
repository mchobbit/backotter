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

## Other images (survey only)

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

## Follow-ups, not in this change

- chrony's `rtcsync` writes the machine's RTC every 11 minutes once
  synced, which shifts the clock of a Windows machine that keeps it in
  local time.  It needs a choice: no `rtcsync`, or no NTP.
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
