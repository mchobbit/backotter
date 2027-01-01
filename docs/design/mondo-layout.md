# bko-mondo layout: design

2026-12-22.  `bko-mondo layout` reads a Mondo Rescue backup and writes a
layout for `bko-holt load`, so that the disks can be made again, the files
unpacked and the system booted.  Where it fits: mondo-options.md, "Restoring a
Mondo backup".  The other half, the files, is mondo-unpack.md.  It is a new
subcommand of the crate `mondo/`, which stays without dependencies.

Status: built, in `mondo/src/layout/`.  Layouts put together by hand by these
rules, from the records of three real backups, are planned by `bko-holt load`
without a problem ("What was tried"), and the program makes the same layouts
but for the differences listed there; a test in holt plans the program's.  All
three have made a disk each, and the systems booted ("Restored for real").
Stage 0 of mondo-testing.md came after that, on 2026-12-23: the draft format,
the levels, the grade and the new texts.  It changes no value of a layout; the
three restores weren't repeated for it.  Stage 1, the same day, held the readers
against eleven more real backups and their dumps.  Of the values it changed only
`/etc/default/grub.d` can reach these three layouts, and they stayed the same.
Stage 2 restored eleven backups of whole systems, and the user approved the output
on 2026-12-24 (mondo-testing.md, "Stage 2: what came out").
Stage 3, on the same day, made layouts of btrfs, F2FS and NILFS2, which were refused before
("btrfs", "F2FS and NILFS2").  They are held against dumps, and six such systems were restored
in VMs and started.  The user approved that output on 2026-12-25 (mondo-testing.md, "Stage 3:
what came out").

How sure each fact is:

- **real**: seen in a real backup, all by Mondo 3.2.2 with Mindi 3.0.2.  Three are
  whole: `deb` (Debian 12, BIOS, MBR, ext4, swap), `ubuefi` (Ubuntu
  24.04, UEFI, GPT, ESP, ext4, swap file) and `rlvm` (Rocky 10, BIOS, GPT, XFS
  `/boot`, XFS root and swap on LVM, SELinux).  Eleven are of `/etc` alone, with
  full records, named as our test guests: mondo-testing.md, "Stage 1".  Stages 2 and 3
  added whole ones: "Tests";
- **run**: tried here;
- **source**: read in Mondo, Mindi, util-linux or bko-holt, not run.

Facts with no mark are real or run.

Two facts that shape much of this: the log to read is always
`archives/0.mondoarchive.log`, the last medium's being the fullest; and the
rescue system's defaults can't be had for file system features, since `load`
turns off every feature the layout doesn't list.

## Principles

1. `load` doesn't check a layout.  Two partitions on the same sectors, ext4
   without a journal or a missing UUID all give a clean plan (run).  So
   everything is checked here, before anything is written.
2. What Mondo recorded is used.  What it didn't is worked out, and marked as a
   guess with its source, its reason and what happens if it is wrong.  What
   can't be worked out is asked for.
3. A script or an LVM command from the backup is never run.  It is text to
   parse.  A line that isn't understood stops the run and is shown.
4. The backup is damaged or hostile until proven otherwise.
5. The same backup and the same answers give the same layout, byte for byte.
   There are no random values and no date of the run in it.
6. bko-holt learns nothing about Mondo.  It gets an ordinary layout.

## What the first version takes

ext2, ext3, ext4, XFS, btrfs on one device, F2FS, NILFS2, FAT and swap, on
partitions or on linear and striped LVs; BIOS and UEFI; MBR and GPT; GRUB 2;
x86-64; the systems below.  All else is refused ("Refusals").

The systems are fewer than bko-holt's.  Many of holt's need fields in the
layout that only a live system can give (boot entries, snapshots, stores).  A
layout without them could plan cleanly and not boot.  So `layout` has its own
table, `SYSTEMS`:

| Family | `ID` and major version | Boot files made with |
|---|---|---|
| Debian | debian 12, 13, 14; ubuntu 24, 26; linuxmint 22; zorin 18; neon 24; elementary 8; tuxedo 24; devuan 6; kali | initramfs-tools, `/boot/grub` |
| Red Hat | rocky 10; almalinux 10; centos 10; fedora 44, 45; nobara 44; ultramarine 45 | dracut, `/boot/grub2` |

- Debian 14 has no `VERSION_ID` while it is in testing: then
  `VERSION_CODENAME=forky` counts, as in holt.
- An `/ostree` directory in the file lists means an image-based edition:
  refused.
- A test reads `holt/src/osrel.rs` as text and fails if a row here isn't in
  holt's `SUPPORTED`.  The table itself can't be shared: that file needs holt's
  `sys`.

## Command line

```
bko-mondo layout --media DIR [--media DIR]... [--set NAME=VALUE]... [--output FILE] [--json]
bko-mondo layout --check FILE --media DIR [--media DIR]... [--json]
bko-mondo layout --accept FILE --media DIR [--media DIR]... [--hash HEX] [--json]
```

- The first form makes a layout.  Without `--output` nothing is written: the
  text shows what the layout would be.
- `--check` looks at a layout made before, perhaps edited since.  It writes
  nothing.  It belongs before every `load`, which can't see an edit made after
  the acceptance.
- `--accept` does what `--check` does, shows the open points and asks.  Then
  it marks the file as accepted, and only then `bko-holt load` takes it ("The
  gate").
- `--hash` accepts without asking, for a program that has shown the points
  itself.  With a terminal on stdin it is refused, exit 2: there someone can be
  asked.  No text of this program prints a line with `--hash`.
- A question needs a reader: the points are shown where the user can see them,
  on stdout if it is a terminal, else on stderr.
- All three take every medium, in any order, as `unpack` does.  All of
  `unpack`'s refusals about media hold here too: a backup that can't be
  unpacked shouldn't cost anyone a disk.

| Exit | Meaning |
|---|---|
| 0 | the layout is good and nothing is open: no guess in it, or it is accepted |
| 1 | FILE couldn't be written |
| 2 | bad arguments |
| 3 | refused; nothing was written |
| 4 | the layout is good, but points are open: it needs the user's acceptance.  Or `--output` wrote nothing, by `BKO_HOLT_NO_COMMIT` |

These are `unpack`'s numbers.  **4 is the usual end of the first form**: no
Mondo backup records an ext or XFS feature list, so nearly every layout has a
guess.  `--check` ending with 0 is the only sign an unattended restore may go
by.

**The file.**  `--output` never replaces anything: a FILE that exists is
refused [`output`].  It is written to a new file beside it (`O_EXCL`, 0600),
synced, and put in place with `renameat2(RENAME_NOREPLACE)`, or `link` and
`unlink` where the file system lacks that.  `--accept` replaces FILE the same
way, after checking that its bytes are still those that were read.  A FILE
that is a symbolic link is refused.  `BKO_HOLT_NO_COMMIT` means that no form
writes: the text says so.  `--accept` ends with 4 then, since the file is still
a draft, and so does `--output`, also when nothing is open: there is no file.

So the only file of another is the one with a name like
`.bko-mondo-layout.PID.0`, left beside FILE by a run that was killed.  An
accepted file keeps its owner and mode.

**`--set`** gives an answer or overrules a value.  It takes a closed list of
names, not any path in the JSON: what follows from the value is then worked
out again from it, and nothing can be set that isn't checked.

| Name | Value |
|---|---|
| `vda.table` | `gpt` or `dos` |
| `vda.id` | the disk GUID, or the MBR signature as 8 hex digits |
| `vda.sectors`, `vda.sector-size` | the disk's size in sectors; 512 or 4096 |
| `vda2.start`, `vda2.sectors` | in the disk's sectors |
| `vda2.type` | a GUID, or an MBR type as `0x83` |
| `vda2.uuid` | a partition's GUID on GPT (not the file system's UUID) |
| `VG/LV.extents` | an LV's size, where `/etc/lvm/backup` is missing |
| `boot.entry` | a directory in `EFI/`, such as `ubuntu` |
| `boot.generator` | `initramfs-tools` or `dracut` |
| `boot.disk` | the disk GRUB's boot code goes to (BIOS), such as `vda` |
| `vda1.fs-uuid` | a file system's UUID, in the form of its type; `VG/LV.fs-uuid` too |
| `os` | which system it is, `ID:VERSION` as in os-release (`debian:12`), where the backup has no os-release that says it.  Only one that `layout` takes |
| `vdb.use` | `yes` or `no`: make a disk that would be left out, or leave one out.  `no` is refused for a disk that has part of the system.  For one that is left out anyway it is the yes to that, and there is no open point.  `yes` brings the other disks of its volume group too |

An answer that differs from what the backup says is an open point,
[`overruled`], with both values.  One that only fills a gap is listed under
"Given by you".

Where a guess can be answered with `--set`, the open point says so, with the
name and a value ("change it:" on the page).  Behind it is `(used now)` if that
is the value in the layout, a form to start from; without it, it is the other
one there is, `gpt` for `dos`.  A test gives each of them back and sees that it
is taken, and that the layout is the same with the first kind and another with
the second.

A name twice, an unknown name, a device the layout doesn't have, an answer that
nothing asks for (`boot.disk` on UEFI) or a value of the wrong form is exit 2.
So is one that can't be: `vda.table` against an exact log, whose types mean
nothing in the other table, or places that overlap.  With something missing as
well, that comes first: `needs_answer`.  Anything else can be changed in the file with an
editor, and `--accept` then shows the change.

## What is read

`Media::open` first, as for `unpack`.  Then:

| What | From | Limit |
|---|---|---|
| `tmp/mondorestore.cfg`, `tmp/mountlist.txt`, `tmp/i-want-my-lvm`, `etc/fstab`, `etc/mke2fs.conf`, `etc/raidtab`, `BOOTLOADER.MBR` | `images/all.tar.gz`, in the pass that is made anyway | 1 MiB each; one that is longer is `Unreadable` and changes nothing for `unpack` |
| the log | `archives/0.mondoarchive.log` of the last medium, gzip by its first bytes | 1 GiB unpacked, read by line; 4 MiB kept a section |
| names | every `filelist.N`, and the big files' names from their slice 0 | as in `unpack`; only names a filter wants are kept |
| small files of the system | the sets their names are in | 1 MiB each (`grub.cfg` 4 MiB), 256 files, 32 MiB together |

The small files: `/etc/fstab`, `/etc/os-release` and `/usr/lib/os-release`,
`/etc/hostname`, `/etc/crypttab`, `/etc/mdadm.conf` and
`/etc/mdadm/mdadm.conf`, `/etc/raidtab`, `/etc/mke2fs.conf`, `/etc/default/grub`,
`/etc/default/grub.d/*.cfg`, `/etc/kernel/cmdline`,
`/etc/selinux/config`, `/etc/initramfs-tools/conf.d/resume`, each
`/etc/lvm/backup/*`, `/etc/lvm/devices/system.devices`, `/boot/grub/grub.cfg`
or `/boot/grub2/grub.cfg`, `/boot/loader/entries/*.conf`, and on the ESP
`EFI/*/BOOTX64.CSV` and `EFI/*/grub.cfg`.  Of the loaders on the ESP
(`shim*.efi`, `grub*.efi`, `BOOTX64.EFI`, `bootmgfw.efi`; 16 MiB together,
beside the 32) only the size and the SHA-256 are kept.

- The file lists say which sets to open.  Reading a dozen files takes 8 to 311
  ms that way; walking every set of a star backup took 51 s.
- Names are compared whole.  `*/grub.cfg` would also find the example in
  `/usr/share/doc`.
- A path in two sets: the later one, as `unpack` restores it.
- `/etc/os-release` is a symbolic link on most systems, and what it leads to
  is in another set.  Links aren't followed; both paths are asked for.  A link,
  makes the second one count.  So does a first one that can't be read or isn't
  there, but that is a guess, [`os_release_copy`]: a system made from another
  one (KDE neon) can have that one's file in `/usr/lib`.  One that is there and
  isn't understood is refused.  Where neither has an `ID`, or the first isn't
  understood, the user can say it, `--set os=ID:VERSION`: [`os_answered`].  What is
  known besides is said with it, in this order: the name in that os-release, then
  `/etc/debian_version`, `/etc/lsb-release` and `/etc/redhat-release`, then the newest
  kernel's name, then the ESP.  An answer that the os-release's own name contradicts is
  refused.  The other files only make the open point say "but": a system made from
  another one can have that one's files.
- A hard link has its data under another name of the same set.  star keeps no
  data with it, so the set is read again for that name.
- A set that can't be read is `Unreadable`, never "not there".  Whether that
  stops the run depends on the file: for `/etc/fstab` the records have a copy,
  for `/etc/crypttab` it is a refusal, since it could hide encryption ("Bad
  sources").
- The records' `*.sample` files are Mindi's own, not the system's: ignored.
- `/etc/fstab` comes from the sets, since that one will be restored.  So do
  `/etc/mke2fs.conf` and `/etc/raidtab`, and only if they are in no set the
  records' copy counts.  Mindi never puts a raidtab into `all.tar.gz`: it goes
  into `initrd.img` (source).
- A set without a file list is refused [`unreadable`]: nothing says what is in
  it, so nothing could be called "not there".  So is a list that can't be read.
- What comes after the damage in a damaged `all.tar.gz` is `Unreadable` too.

**Names wanted** (the filter): `/boot/**`, `/efi/**`, `/ostree`,
`/usr/lib/modules/*` and `/lib/modules/*` (the directory itself),
`/etc/lvm/backup/*`, the small files above, `/etc/multipath.conf`,
`/etc/zfs/zpool.cache`, any `.fscrypt`, the marks of encrypted homes
(`homes::mark`), `/usr/bin/dracut`, `/usr/lib/dracut/dracut-init.sh`,
`/usr/sbin/mkinitramfs`, `/usr/share/initramfs-tools/hooks`,
`/var/lib/dpkg/info/dracut.md5sums` and `initramfs-tools.md5sums` beside it,
the packages' databases (`/var/lib/dpkg/status`, `/var/lib/rpm`, `/usr/lib/sysimage/rpm`),
`/usr/lib64/ld-linux-x86-64.so.2` and
`/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2`, those of "Systems with
another's name", the 13 names at the top of the file tree that every system here has
(`TOP`: `/bin`, `/dev`, `/home`, `/lib`, `/lib64`, `/opt`, `/proc`, `/root`, `/run`,
`/sbin`, `/srv`, `/sys`, `/tmp`), and the files that say what system it is beside
os-release (`RELEASES`: `/etc/debian_version`, `/etc/lsb-release`,
`/etc/redhat-release` and those that this one leads to).  A second pass, once fstab is
known, counts the names below each mount point of fstab, the mountlist and, for
what is on a device or a share, `mount result:`, and below `/usr`, `/etc` and
`/var`.  A name counts once, for the deepest of these directories, and
`lost+found` doesn't count.  The big files, those over 64 MiB that Mondo keeps
by themselves, are also counted alone.

An ESP is a directory `boot/efi`, `efi` or `boot` with files in its `EFI/`.
Paths on it are given from its top (`EFI/ubuntu/shimx64.efi`), spelled as they
are and compared without regard to case.  Below `/boot`, `/boot/efi` spelled so
is a mount point, and not the `EFI/` of an ESP at `/boot`.

The file lists don't tell directories from files, and Rocky has an empty
`/boot/efi/EFI/rocky` on BIOS too.  So a name in `EFI/` that nothing is below
and that has no dot in its last part is looked up in its set.  If the set can't
say what it is, it counts as a file.

## The parsers

Each takes bytes and gives a list, or `NotUnderstood` with the line.  None
opens a file or decides anything.  A line ends at LF; a CR before it goes.  A
NUL, or a byte that isn't UTF-8 outside a comment, is not understood.

### mountlist.txt

```
row    = device SP mount SP format SP size [SP id]
size   = KiB | "lvm" | "raid" | "-1"
```

Real:

```
/dev/vda3 lvm lvm 15725568 Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9
/dev/mapper/rl_rocky10--lvm-root / xfs lvm ed2eba30-f65c-4d0c-a038-a32055e08142
/dev/vda2 /boot xfs 1048576 b9bbcd69-0048-4f7c-88f7-078ffceaf78e
```

- A partition's KiB is fdisk's sectors exactly.  Swap is what the kernel can
  use, from `/proc/swaps`: whole pages of 4 KiB, less one for the header.
- The last column is the file system's UUID; for a PV, the PV's UUID; where
  fstab says `LABEL=` the label; where it says `PARTUUID=` perhaps that
  (source).  So it is read together with fstab's line for the same mount
  point, and taken as a UUID only if it has the form for its format.
- The device is a kernel name even where fstab says `/dev/disk/by-uuid/...`:
  Mindi follows the link.
- Rows belong to a device, not to a mount point: two rows can have the same
  one (swap, or a line of fstab written twice).
- The mount point can be another device's.  Mindi looks for the device in fstab
  with `grep -w`, which finds `vg-var` in `vg-var-log` too, and takes the first
  line (source).  So the row's is taken if `mount result:` or a line of fstab
  that names this device has it; else the one `mount result:` has for the
  device; else that line's; and a note, `mount_point`, says so.  This is done
  once, before anything is decided (`fs::put_right`): which disks are needed
  goes by the mount points too.
- So a row can also have `none` with any format, from the line of a swap
  (`vg-data` in `vg-data--swap`: Mindi's own pipeline, run).  From a line with
  `swap` there it gets that as its format too, and off LVM a made-up size.
- A device can have several rows.  One counts: the one that is mounted there;
  of those a directory of the system before one with files in the backup, before
  any other.
- One form is kept apart, as a row that nothing can be made of: `-1`, Mindi's
  sign that it found no size, which every array has unless Mindi wrote a raidtab
  (source; real, `ubuntu26-raid`), and every PV if there is no fdisk ("A size of
  -1").  On an array that is refused by that name.  Anything else with such a row is
  `not_understood`, with the line.
- A file system that fstab mounts in N places, N of 2 or more, as btrfs subvolumes are,
  gets doubled lines.  Of a btrfs they have all that is needed, so each is taken as a
  right row, and which mount point counts is found out elsewhere ("btrfs"); of any other
  type they are `not_understood`.  Real, `fedora44`, whose fstab has `/` and `/home`
  on `/dev/vda3`:

  ```
  /dev/vda3 / btrfs btrfs 13630464
  d3bc6246-cf93-42c2-9da9-362a6826306a    ·
  /dev/vda1 /boot ext4 1048576 3dab6d5f-8eb6-4190-ad83-111223c3758e
  /dev/vda3 / btrfs btrfs 13630464
  d3bc6246-cf93-42c2-9da9-362a6826306a    ·
  ```

  (`·`: the end of a line, after four spaces.)  So there is one such row for each of
  the N lines in fstab, with the word `btrfs` N times; the UUID is on a line of its
  own; and `/home` is nowhere.  With one line in fstab the row is a right one, also
  if that names a subvolume (`debian13`, `subvol=@rootfs`): nothing in it says that
  there is one.  A subvolume that fstab doesn't have is in no record at all
  (`fedora44` has a third, `root/var/lib/portables`).
- Swap that wasn't active has a made-up size: Mindi takes an average, at least
  125000, and says `I'm guessing` in the log (source).  It isn't compared.
- A PV on LUKS is `/dev/dm-0` here, but `/dev/mapper/dm_crypt-0` in
  `i-want-my-lvm` and in fdisk's list (real, `ubuntu24-luks`).
- It lists fstab's lines and the PVs, nothing else.  A BIOS boot partition or
  one of another system isn't in it.  Swap files are left out.
- White space at the end of a line is Mindi's: it leaves the last column empty
  for a file system without a UUID.
- Mount points have fstab's escapes (`\040`).  `image` as a mount point is a
  partition image of `-x`: refused.

**A size of -1.**  Mindi asks `fdisk` for a size, then `df`, and writes `-1` if neither
knows (source).  `df` knows only what is mounted, so a PV has nothing but fdisk.  Real,
`elementary8`, whose system comes without fdisk:

```
/dev/vda2 lvm lvm -1 cskqsN-27ec-VLRe-3liv-pIYg-zplW-UXzkky
```

A disk that isn't there gets one too, if a line of fstab names it by its kernel name:
with `nofail` a system starts without it.  (By `UUID=`, Mindi finds no device and leaves
the line out.)  Either way the partition's size is in no record, and it isn't made up:
refused, `not_understood`.  Which of the two it was, the log's section `Full fdisk info`
tells: with nothing in it fdisk most likely wasn't installed, and with other disks alone
this one most likely wasn't there.  The text says which, and what to do on the old
machine if that still runs: install fdisk, or connect the disk or take its line out of
fstab, and make a new backup.  Without the section it says both.  The files can be
restored by themselves in any case.  If fdisk had the size all the same, the row is
strange in another way, and the text stays "isn't understood".

### The log

The sections looked for, by their exact title, with or without `INFO: ` before
it: `mount result:`, `cat /proc/cmdline`, `cat /proc/swaps:`, `cat
/proc/mdstat:`, `cat /proc/partitions:`, `df result:`, `df -i result:`, `Full
fdisk info`.

```
section = title LF dashes LF *(line LF) end LF         ; dashes: 10 or more "-", nothing else
end     = dashes | "No file /..." | "No pseudo file /..."
```

`mount result:` ends with `No file /etc/raidtab` in all backups we have: Mindi
says that in place of the next section, before the dashes.  In the same way `No
pseudo file /proc/mdstat` stands for that section where the kernel has no `md`
loaded (real: Debian, EndeavourOS).  The kernels of Ubuntu, Mint, Fedora and Rocky
have it built in, and the section with no array in it.

- The log is mostly other text, so a line outside these sections is no
  concern.  Inside one, the section's own parser decides.
- A section that comes twice with the same content is fine.  With different
  content neither is used, and a note says so.
- A section without its end is cut off: not used.  All of these are `Bad`, and
  only a section that isn't there at all is `Absent`.
- More lines are looked for: the last `exclude_paths is now '...'` and
  `include_paths is now '...'` or `include_paths = '...'`, `Excluding paths = '...'` with
  all that was left out, Mondo's own list and the user's, `Using the user-specified
  filelist - FILE - instead of calculating one` (`-J`), and each `Excluding
  DEV from mountlist (due to ...)`.  They only explain to the user why
  something is missing: "Paths that Mondo leaves out".  Of the last 4096 different ones count, none longer than
  4 KiB.
- A log that is missing or damaged is no refusal: "Without a log".

The text is always English: Mindi's `mr-parted2fdisk` sets `LC_ALL=C` before it
runs fdisk (source).  `df`'s header isn't, so its columns go by place.  But one word of
it must be `1K-blocks` or the like, with `1K` or `1024`: with `DF_BLOCK_SIZE`,
`BLOCK_SIZE` or `POSIXLY_CORRECT` set, `df` counts in other units, and all its numbers
would be wrong by a factor.  Then the section isn't used, and a note says so.

`mount result:` is `SPEC on DIR type TYPE (OPTIONS)`, split from the right,
since DIR can have spaces; SPEC ends at the first ` on /`.  In `df` and `df -i`
the first three numbers with a percentage and a path after them are the
columns, so that both ends can have spaces.  `-` is allowed for a number
(`systemd-1` has them): such a row is left out.

So is a row of `df` or `df -i` whose numbers contradict each other: `Use%` isn't what is
used of used and available, rounded up, used and available are more than the whole, or on
XFS and FAT, which keep nothing for root, less.  In all 567 rows of the real logs here the
percentage is exact.  Only a FAT's may be off by 1, since its clusters can be smaller than
the KiB that `df` counts in; and one more is allowed where the share is a whole number,
which a `df` that counts in fractions can round up.  One of them is damaged, and nothing
else has these sizes.  Nor is one of `df` used whose whole is more than the device has.
Both go by the device and the place it is mounted at, since a device can be there twice.
A line of `/proc/swaps` or a mount that is there twice
counts once.

### fdisk -l

A block starts with `Disk DEVICE: SIZE, N bytes[, N sectors]`.  Known lines in
it: `Disk model:`, `Units...`, `Sector size (logical/physical): N bytes / N
bytes`, `I/O size`, `Disklabel type:`, `Disk identifier:`, `Alignment offset:`,
`Geometry:`, a table with its header, `Partition N does not start on physical
sector boundary.`, `Partition table entries are not in disk order.`, `GPT PMBR
size mismatch ...`, `The backup GPT table is ...`, and blank lines.

| Form | Told by | Used for |
|---|---|---|
| util-linux 2.26 and later | `Disklabel type:`, and a `Sectors` column | everything |
| 2.22 to 2.25, MBR | `Disk label type: dos`, `Units = sectors of 1 * N = N bytes`, `Blocks   Id  System` | everything: sectors = end - start + 1.  A `+` after Blocks goes |
| 2.22 to 2.25, GPT | `#         Start          End    Size  Type            Name` | the size, the sector size and the GUID.  Sizes are rounded, and types are named differently |
| before 2.22 | `Units = cylinders of ...` | the size alone.  With GPT, Mindi puts parted's numbers in this form, and they are partly made up (source) |

The systems taken all have 2.38 or later.  The older forms are read so that
they are never taken for the new one.

Rows, after the header of the first form:

```
dos = device ["*"] start end sectors size id type      ; id: 1 or 2 hex digits
gpt = device start end sectors size type               ; type: the rest of the line
```

fdisk's remarks and errors (`GPT PMBR size mismatch`, `The backup GPT table
is ...`, `fdisk: cannot open ...`) come before the block they are about (run),
so they are known anywhere and belong to no disk.

A line that starts with the block's device and doesn't parse, or any other
unknown line, is that disk's `fault`.  So is a line that is missing (units,
sector size, the table's identifier), sizes that don't agree, a partition past
the end of the disk, a number twice, a row of type `ee` in an MBR (a GPT that
fdisk could not read), an MBR type that isn't the one fdisk calls by the name beside it
(`82 Linux`; eleven names are known, as in util-linux 2.41's own table, and any other says
nothing) and a device with two blocks.  A disk with a fault has no
table and no partitions in `Facts`.  It stops the run if the disk is in the
layout, and only then: a printer's card reader must not stop a restore.  A
section with text and no block that can be told is `not_understood` as a
whole, never "Without a log".

`start`, `end` and `sectors` must agree with each other.  Values are in logical
sectors: 1 MiB is sector 2048 with 512 bytes, 256 with 4096.  LVM's text always
counts 512 bytes and `/proc/partitions` KiB.

Tables of other kinds (`sun`, `sgi`) are `TableKind::Other`, and their rows
aren't read.

A block without a table is a `whole_disk` case if the mountlist has the disk
itself, as a PV or a file system.

fdisk also lists LVs with their exact size (`Disk
/dev/mapper/rl_rocky10--lvm-root: 13.39 GiB, 14382268416 bytes, ...`), RAM
disks, and the disk the ISO was being written to.

### GPT type names

fdisk prints a name, never the GUID.  The table is libfdisk's own: 222 names
in 2.41, none of them twice (run, asked through the library).  `parttypes.rs`
has all of them.  The libraries in the three backups (2.38.1, 2.39.3 and
2.40.2) have the same names for the same GUIDs, and fewer of them (run).  2.26
to 2.37 weren't looked at; none of the systems taken has one.  A name that
stood for two GUIDs over time would be `Several` and asked for; there is none
so far.  `unknown`, which fdisk prints for a GUID it has no name for, is asked
for, as `vda4.type`.  A test has the installed `sfdisk` make a partition of
each type in a file and compares the names fdisk gives them.

MBR types are hex in the text and need no table.

### fstab, crypttab, mdadm.conf, raidtab

- fstab: six fields by white space, the last three optional (`defaults 0 0`),
  `#` at the start of a line, octal escapes.  As holt's `mounts::parse_fstab`;
  a test runs both on the same lines.  holt passes over a line it can't use;
  here it is not understood, and so is a seventh field that isn't a comment.
  `/boot/` is `/boot`.  Quotes stay in the first field, as in holt.
- crypttab: any line that isn't a comment is encryption: refused.
- mdadm.conf: a line starting with `ARRAY`, in any case, or with its first
  three letters or more, as mdadm takes it.  Debian's stock file has none.
- `/etc/raidtab`: any line that isn't a comment.

### mke2fs.conf

`[section]`, `name = value`, `name = {` ... `}`.  Needed: in `[defaults]`
`base_features`, `blocksize`, `inode_size`; in `[fs_types]` the same names and
`features` for the type and for the size class.  The value of a list is split
at commas and spaces.  `^name` takes a feature away, as mke2fs does it.  Of a
name twice in one group the first counts, as in mke2fs.  `;` starts a comment
too.

### os-release, /etc/default/grub, hostname, the kernel command line

- os-release: `NAME=value`, with the quoting of the shell, but nothing is
  expanded.  As holt's `osrel::parse`.  A line that is no assignment is not
  understood.
- `/etc/default/grub`: the same.  Values with `$` are kept as text: `load`
  wants `GRUB_DISTRIBUTOR` and knows the common forms.  A command without its
  end (`` `lsb_release -i ``) is not understood: the line is cut off.
- the command line: words by spaces, `"` around a value or a whole word, as the
  kernel does it.
- `BOOTX64.CSV`: UTF-16, the low byte first, with or without its mark
  (`ubuefi`'s has none).
- `mondorestore.cfg`: a key twice with two values is not understood.

### /etc/lvm/backup/VG

LVM's text format, read by holt's own `parse_config` and `vg_summary`, moved to
a file that both crates use ("What moves in holt").  Real, `rlvm`: names as
`rl_rocky10-lvm`, sizes in sectors of 512 bytes, comments after values,
`creation_time` in each LV.  Newer files also have `device_id`.

`vg_summary` leaves out what it doesn't know, which is right for a dump and
wrong here.  So `lvm::backup` walks the parsed text itself first:

- one volume group, its name the same as the file's;
- every segment has `type = "striped"`; anything else is `lvm_segment`, with
  the LV and the type.  A thin pool brings LVs without `VISIBLE` (`lvol0_pmspare`,
  `pool00_tmeta`): its group is refused for the pool, not for them (real,
  `rocky10-thinlvm`);
- `stripes` has `stripe_count` pairs; `segment_count` is right; each PV named
  exists; with more than one stripe `stripe_size` is a power of two from 4 KiB
  to an extent, as LVM wants it;
- a key or a flag of the group, a PV or an LV that isn't known is not
  understood, nor is a group with a `lock_type`;
- the group has `READ` and `WRITE`, and each LV `READ` and `VISIBLE`: into a
  read-only group nothing can be restored, and a hidden LV is a part of another.
  An LV without `WRITE` is fine: `load` makes it read-only at the end.  So are a
  PV without `ALLOCATABLE` and a group without `RESIZEABLE`;
- names of PVs, too, are in LVM's letters, and no id is there twice;
- what LVM always writes is there: `seqno`, `max_lv`, `max_pv`,
  `metadata_copies` and the time of the file; of a PV its `device`; of a volume
  or a group both `creation_host` and `creation_time`, or neither.  A line that
  is lost would else be a value that is lost;
- `max_lv` is 0 or no less than the volumes that can be seen, as LVM itself wants it;
- segments follow each other without a gap, their stripes are on extents the PV
  has, and no size overflows: `vg_summary` multiplies without looking.

An LV with another segment type is only named (`VgText::odd`), and nothing else
of it is checked but its id and the sum of its extents.

### i-want-my-lvm

Only a cross-check.  Its sizes are whole percents of the group (`-l 89%VG`), or
extents where that would be 0 (source): enough to see that an LV is far off,
which is `lvm_stale`.  And it can lack LVs: with a `-` in the group's name,
Mindi loses the `lvcreate` lines and writes `WARNING - cannot find LV file
lvm/root` instead (`rlvm`).  Three kinds of line count: `# lvm vgcreate VG ...
PV...`, for the group, the extent size and the PVs, `# echo y | lvm lvcreate
... -l N -n LV VG`, and `(mkfs -t foo /dev/VG/LV or something like that)`,
which names every LV and isn't lost.  Lines starting with `# echo y | lvm` or
`# lvm` with an unknown verb are not understood; the rest is talk.  A thin pool is in
the list of `mkfs` like any volume, and nothing here says that it is one.  Where lvm2
isn't installed there is no such file.

### grub.cfg and loader entries

Not parsed as a language.  Words are looked for at the start of a line:
`insmod NAME`; `search ... --fs-uuid ... UUID` and `search.fs_uuid UUID ...`
(the ESP's small `grub.cfg`); `linux`, `linux16`, `linuxefi` and `options` with
their words; `set kernelopts=`; `set lang=`.  They give:

- UUIDs and `root=`, `resume=`, which must be ones the layout has;
- `part_msdos` or `part_gpt`, checked against the table's type;
- `luks`, `luks2`, `cryptodisk`, `mdraid09`, `mdraid1x`, `btrfs`, `zfs`: a
  reason to refuse.

All of it counts only from before the first `menuentry` and from that entry,
since os-prober writes later ones for other systems.  The first entry can't be
left out: `deb` has `insmod part_msdos` nowhere before it.  It ends at a line
that is only `}`, or at the next entry.  `blscfg` is an entry too: on Red Hat's
family this system's own are in files, so the first `menuentry` is os-prober's,
or somebody's in `40_custom`.  What `10_linux` writes about this system's
`/boot` stands before `blscfg` (seen in `rlvm`).  The part of a script called
`...os-prober` never counts: who wants the other system at the top of the menu
gives it a lower number than `10_linux`.

The boot stage makes `grub.cfg` again, so this is a cross-check, but for two
things: a UUID that no other record has ("File systems"), and the language, the
first `set lang=` before the first `menuentry` (letters, `_`, `@`, `.`, at most
32).  Without it `load` makes the menu in English (run).  That the language is
lost, not that there was none, shows in `insmod gettext`, which only a menu in
some language has, and in a file that ends before its first `menuentry` or
`blscfg`: [`not_known`].

On btrfs one question goes to all entries, but for `os-prober`'s: which subvolume each names
for this `/`, or that it names none ("btrfs").  An entry for another root device doesn't
count.

The versions of the kernels on its lines `linux` are taken too, from the part
that `10_linux` made, since `30_os-prober`'s are of another system.  Those that
aren't in the backup are [`kernel_missing`].

## Where each value comes from

Order of trust:

1. **record**: Mondo's records (`mountlist.txt`, `mondorestore.cfg`, the MBR);
2. **file**: a file of the system, from the sets;
3. **log**, checked against one of the first two;
4. **log** alone;
5. **derived**: worked out from the above;
6. **default**: a usual value;
7. **user**: `--set`, which wins over all.

1 and 2 don't compete.  Where they say the same thing they must agree, or it
is `records_disagree`, with both values.  So must fdisk's list and `/proc/partitions` in the
log on the partitions' numbers: an extended or a BIOS boot partition is in no other record.
Only a number that each has and the other lacks is one; a partition more on one side alone
isn't.  5 is a guess if it could be wrong
though the sources are right, and 6 always is.  In the table a guess has its
name in brackets.

### Disks and partitions

| Value | From |
|---|---|
| which disks | those a mountlist row or a PV is on, but for data disks that aren't in the backup ("Disks left out").  Others are left out, with a note |
| `name` | the kernel's (`vda`).  Only a name inside the layout: the user picks the target with `--map` |
| `size_bytes`, `logical_sector_size` | log: fdisk, checked with `/proc/partitions` |
| `model`, `serial`, `wwid` | null.  Only fdisk's `Disk model:` is recorded, and it goes to the `mondo` block to help the user find the disk.  In the layout itself it could make `load` match a disk by it |
| `partition_table.type` | log: fdisk, checked with `grub.cfg` |
| `disk_signature` | record: `BOOTLOADER.MBR`, bytes 440 to 443, the lowest first (`6fbfc5db` is `db c5 bf 6f`), for the boot disk; else log: fdisk.  Both must agree, on an MBR disk only: on GPT they are 0 or left over |
| `disk_guid` | log: fdisk, made lower case |
| `first_usable_lba` | derived, on GPT always: 2048 (256 with 4096-byte sectors), or the lowest start if that is less.  Without it sfdisk refuses a partition that starts before 1 MiB (run) |
| `number`, `start_lba`, `sectors`, `bootable` | log: fdisk.  The size must be the mountlist's.  Logical partitions have no gap in their numbers: sfdisk gives them the next one each |
| `type` | log: fdisk; for GPT through the name table |
| `uuid` of a GPT partition | not recorded.  Left out, so it is new, unless `PARTUUID=` needs it ("References") |
| `partlabel`, `attributes` | not recorded, left out: no name, and no attribute is set.  The note `not_recorded` says so |
| `boot_code.kind` | `grub2` on the BIOS boot disk, below.  Null elsewhere |

**The BIOS boot disk** is the record's `bootloader.device`, if it is a disk
with `GRUB` in `BOOTLOADER.MBR`.  Mondo takes the first disk that has GRUB in
its MBR (source), which could be an old one.  So the sector at byte 0x5c of
the MBR, where GRUB's core starts, must be right for it: on GPT the start of a
BIOS boot partition of that disk, on MBR 1 (`rlvm` 2048, `deb` 1).  If it
isn't, or the device is no disk of the layout, the disk of `/boot` is the
guess [`boot_disk`].

That number is the same on every MBR disk, so it proves little.  If the
recorded disk isn't one that `/boot` is on (its partition's, or any PV's of its
group), there are two that could be right, and `boot_disk` is open too.  The
disk of `/boot` is taken if GRUB's core has room on it, else the recorded one;
the other is named, with the `--set boot.disk=` that takes it.  The record
alone doesn't make a data disk needed then.

GRUB's core needs room: on GPT the first BIOS boot partition, which is the one
GRUB takes, has at least 62 sectors of 512 bytes, as many as there are before a
first partition at sector 63 on MBR.  Else it is `bios_boot`.

A partition is made for each row fdisk has, also for those Mondo
didn't save, since the numbers must stay.

A disk in the mountlist that fdisk has no block for, while it has others, is
`disk_unreadable`: a volume group may lie across it.  So is a partition the
mountlist has and the disk's table lacks, a table of another kind than MBR and
GPT, a group of which no record names a disk, and records by which no disk at
all is needed.  Places that can't be (a
start past the disk's end, two at one place) are the log's fault, not this
program's: `not_understood`.

**Disks left out.**  A disk is needed if it holds `/`, `/boot`, the ESP,
`/usr`, `/var` or `/etc`, any file system with files in the backup, the BIOS
boot code, or a PV of a group with one of these.  Disks that share a group go
together, and swap alone doesn't make a disk needed.  A disk that isn't needed
but has a mountlist row (a data disk excluded with `-E`, say) is left out: to
make it would erase a disk of the user's for nothing.  That is an open point,
[`disk_left_out`], with the disk, its size and its mount points.  If fstab has
no `nofail` or `noauto` for one of them, it says that the restored system waits
for it at boot, and to put `nofail` into that line before the first start.
Their fstab lines stay, with `resolves_to` null.  `--set vdb.use=yes` makes the
disk, empty.  A whole disk without a table (`whole_disk`) can be left out, but
not made.

### File systems

| Value | From |
|---|---|
| `type` | record: mountlist, checked with fstab (`auto` agrees with anything) and `mount result:` |
| `uuid` | record: the mountlist's last column; else fstab's `UUID=`; else, for `/`, `root=UUID=` in a command line; else, for the file system with `/boot`, the one in `grub.cfg` or in the ESP's.  The value of a `PARTUUID=` or `PARTLABEL=` in fstab's line isn't one, whatever its form.  The one in `grub.cfg` isn't taken if fstab has it at another mount point.  None found: a new one, made as LVM's below, [`fs_uuid`].  But if some reference has a UUID that no device has, that may be it: `needs_uuid`.  Recorded, but in the mountlist alone, and GRUB's files look for another on the file system with `/boot`, which nothing has: [`fs_uuid`], with that one as the answer.  One UUID on two devices is `records_disagree` |
| `label` | record or fstab, where `LABEL=` is used.  Otherwise null: a label nothing refers to is lost, and is listed as such.  One of FAT that mkfs.fat refuses (run) is not understood: ``* ? . , ; : / \ | + = < > [ ] "``, a space at its start, or a letter outside ASCII |
| ext: `features` | file, [`ext_features`]: below |
| ext: `block_size`, `inode_size` | file: `mke2fs.conf`, part of the same guess.  Not a block size that `df` rules out: "Block sizes", below.  Then 1024, and that is no guess any more: from log.  A block is at least a sector of the disk, of an LV the biggest sector of its disks: mke2fs refuses a smaller one (run) |
| ext: `inodes` | log: `df -i`.  Without it, or if they would take three eighths of the device, left out, [`ext_inodes`] |
| ext, XFS: `blocks`, `block_size` | derived: the device's size through the block size.  For XFS that is 4096, or the largest that `df` leaves possible (part of [`xfs_features`]).  `load --fit` and an XFS under 300 MiB need both |
| ext, XFS: `free_blocks` | log: `df`, total less used.  Without it left out, and `load` won't shrink the file system |
| ext: `reserved_blocks` | log: `df`, below.  Else left out: mke2fs's 5% |
| XFS: `features` | derived, [`xfs_features`]: below.  The rest is left to mkfs |
| FAT: `fat_bits`, `sectors_per_cluster` | log: `df`, below; else 32 for an ESP of 64 MiB or more (260 MiB with 4096-byte sectors), [`fat_bits`]; else left out |
| swap: `page_size` | 4096: x86-64 has no other.  Its size is compared with `/proc/swaps`, if it was in use |

`content` is always written, null where nothing is known: a missing key makes
`load` skip the mkfs without a word (run).

**Reserved blocks.**  `df`'s total less used less available, in blocks, less
what the kernel keeps for itself: the smaller of 4096 and 2% of `blocks`, on a
file system with `extent` (known, not tried without).  That gives the real
12492, 172198 (`deb`) and 199923 (`ubuefi`).  With nothing available it can't
be told, and is left out.  So is more than half of the blocks, which tune2fs
refuses (run).

**Block sizes.**  `df` prints KiB, and what the kernel tells it is counted in blocks: how
many there are, less the file system's own tables, how many are free, and how many of
those a user may have (ext4's and XFS's `statfs`; a quota is counted in blocks too).
So each of the three numbers is a multiple of the block size, whatever the tables take
and however old the superblock is.  A number with an odd count of KiB means blocks of
1024 bytes; one that is only even means at most 2048; and so on.  It says which sizes
are impossible, never which one it was: a file system with 1024-byte blocks has three
numbers that all look like 4096 once in 64 times.  One digit in the log with one wrong
bit makes a number odd, too, so one odd number alone proves nothing: two of the three must
be.  Therefore:

- ext: the usual size of `mke2fs.conf` stays, unless it is impossible.  Then it is 1024,
  the only other one that mke2fs takes by itself.  With two odd numbers it is no guess.
  With one, or with one that is even and no multiple of 4, it is, and the point says that
  `df`'s numbers hint at smaller blocks but don't prove them;
- XFS: 4096, or what `df` leaves as the largest.  Still a guess;
- FAT has its own arithmetic, below;
- no `df`, or a row whose numbers contradict each other: as before.

Where the size stays a guess, the open point says what goes by it: the numbers of
blocks, the groups of blocks and inodes, the first block and the room to grow.  Seen on
`debian13-old`: `/boot` had 1024-byte blocks, made by an older system, and `df` says
988,715 KiB, of which 823,051 are free.  Of the 30 ext and XFS rows in real backups that came with a dump, all agree
with the rule.

**FAT.**  mkfs.fat's own arithmetic, done for FAT12, FAT16 and FAT32 with each
cluster size from 1 to 128 sectors, with and without its alignment (`-a`), on
all sectors and on whole tracks of 16, 32 and 63.  What gives the total `df`
shows, to the KiB, could be it.  If all of these are of one kind, that is it,
from: log; the cluster size too, if there is only one.

Nearly right isn't enough: a FAT32 has almost the total of a FAT16 with
clusters half as big.  8926 file systems were made with mkfs.fat 4.2, in 74
sizes from 64 MiB to 20 GiB (run).  With any `-F`, `-s`, `-g` and `-a` none of
7580 came out wrong, 2330 of them as unknown; every FAT32 with mkfs.fat's own
cluster size was told, and of the FAT16 three in five.  With another number of
FATs, reserved sectors or root entries (`-f`, `-R`, `-r`), which leave no trace
in the log, 48 of 1346 got the wrong kind and 71 the wrong cluster size.
`ubuefi`'s is right.  Below 64 MiB the answer isn't used, nor with 4096-byte
sectors, where this wasn't tried.

The arithmetic, in sectors: 32 reserved for FAT32, else 1; two FATs, the
smallest with room for all clusters and two more; but for FAT32 32 for the root
directory; each rounded up to a cluster, if aligned.  FAT12 has at most 4084
clusters, FAT16 from 4085 to 65524.  FAT32 can have any number: with fewer than
65525 mkfs.fat only warns (run), and Linux and blkid go by the boot sector.

**ext features.**  `base_features` and the type's `features` of the backup's
own `mke2fs.conf`, with `^` taking away.  For `deb`, `ubuefi` and `rlvm` that
gives the 14 features holt calls `EXT4_BASE`, and they are the real ones of
`deb` and `ubuefi`.  Then:

- a name not in the list this program knows goes, with a note
  (`feature_dropped`), which names each with its file systems.  Fewer features can
  always be read;
- a file whose list mke2fs refuses, or whose file system would then be of
  another type, isn't believed: the usual list.  ext4 has `has_journal` and
  `extent`; ext3 has the journal, ext2 has none, and neither has more than the
  six of ext2; `resize_inode` needs `sparse_super`, `64bit` needs `extent`,
  `orphan_file` needs `has_journal`, `metadata_csum_seed` needs `metadata_csum`
  (run, with 1610 lists);
- `metadata_csum_seed` goes on the file system GRUB reads, unless
  `BOOTLOADER.VER` proves GRUB 2.12 or later.  On `ubuefi` that file is empty: "Not
  decided", below;
- `orphan_file` goes if the oldest kernel is before 5.15;
- without a `mke2fs.conf`: `EXT4_BASE` for ext4.  ext3 is the base and
  `has_journal`, ext2 the base alone.

The open point calls the list usual only if it is.  It is a guess since the file
describes the mkfs of that release, not the one that made the disk.  It also says that
Mondo records none of the other settings, such as what the kernel does after an error
(`tune2fs -e`), or for XFS stripes, the size of directory blocks and `imaxpct`: the new
file system has the usual ones (`judge::ORDINARY`).  Block size by mke2fs's size classes: under 3 MiB
`floppy`, under 512 MiB `small`, else none.  Debian 12's `small` has 1024-byte
blocks, Ubuntu 24.04's doesn't.

**Not decided: what else tells the features.**  Nothing of this is built.  The two
newer features, `metadata_csum_seed` and `orphan_file`, came into `mke2fs.conf` together,
with e2fsprogs 1.47.0 of February 2023, and on every real system so far a file system that
an installer made has both or neither.  What the records have of them:

| Sign | What it tells |
|---|---|
| `mke2fs.conf` names both | right on 9 real systems; wrong on `debian13-old`, whose disk an older system had made |
| it names neither | right on 5; wrong on `elementary8` and `mint22`, whose disks another system's mke2fs made |
| `BOOTLOADER.VER` | empty in 16 of 20 real backups: Mondo asks `grub2-install`, and Debian's family has `grub-install` |
| `plainmount.mod` in GRUB's directory | GRUB is 2.12 or later.  In all 18 real backups with such a GRUB, in neither of the two with 2.06.  The names are among those that are read already |
| the kernel, the system's version, the date of the backup | nothing: they are of today, not of the day of the mkfs |
| a file with inode 12 (afio only) | no `orphan_file`: with it, mke2fs keeps that inode for itself.  But afio cuts the number of a file with one name to 16 bits, so it is certain only where the file system has fewer than 65,536 inodes, as a small `/boot` |
| the time of `/lost+found` | the day of the mkfs.  Before February 2023 neither is possible.  It is in the sets, which `layout` doesn't read |

The best rule would be: keep `metadata_csum_seed` also where `plainmount.mod` proves
GRUB 2.12.  Of the restored systems six had it on the file system that GRUB reads, and
five of them lost it: `debian13-4kn`, `devuan6`, `kali` with either kernel, and
`ubuntu26-uefi`.  There the rule would be right.  The sixth is `elementary8`, whose
`mke2fs.conf` hasn't got it.  The risk is small: where the rule is wrong (`debian13-old`),
the file system gets a feature that the installed GRUB and kernel can read.  Only the
GRUB of another, older system on the same machine couldn't.
`orphan_file` is as `mke2fs.conf` has it, and a wrong one does no harm with a kernel of
5.15 or later.  It would change what is made on Debian's family, so it needs a comparison
and the user's approval.  Mondo doesn't record that file's size: `layout` won't give one,
and `bko-holt load` chooses it, 512 blocks from 8 GiB on (layload.md, "The size of ext4's
orphan file").

**Too small.**  What can't be made on its device is `fs_small`: ext on under
128 blocks, XFS under 16 MiB, swap under 40 KiB, FAT under 64 KiB (run; mke2fs
makes some smaller ones, but not with every number of inodes).

**XFS features.**  holt's `XFS_PROFILES`, the row for the oldest installed
kernel, unchanged and for `/boot` too.  For `rlvm` (6.12) that is the source's
real list on both file systems.  A kernel before 4.19 is `kernel_old`.

**Installed kernels**: each `/boot/vmlinuz-V` with a `/usr/lib/modules/V`.
Names whose V doesn't start with a number, a dot and a number aren't kernels
(`vmlinuz-0-rescue-...`).  They are listed by number: 6.12.0-55 before
6.12.0-211.  The running one is `BOOT_IMAGE` in the command line.  If that
doesn't name one of them, the newest is taken for it: [`running_kernel`], which names
every other one that may have been it.  So it is where the name there is no kernel's
version, as in Red Hat's rescue entry (`vmlinuz-0-rescue-...`), or damaged.  If a newer
one than the running one is installed, a note says that the restored system may start that
one (`newer_kernel`): GRUB's menu begins with the newest as a rule, and which kernel ran is
no setting that comes back.  A kernel that the command line, GRUB's menu or a file in
`/boot` names, and that
lacks its image or its modules, isn't in the list: [`kernel_missing`].  Modules
alone say nothing: a removed kernel often leaves some behind.

### btrfs

Built on 2026-12-24 (`layout/btrfs.rs`, `layout/mkfs.rs`).  Four such systems were restored
in VMs that day and started (mondo-testing.md, "Stage 3: what came out").  What is said of a
restore here was written before, from bko-holt's plan and from knowledge, where it doesn't
say "seen".

**What a backup has of it.**  Mindi 3.0.2 writes nothing about subvolumes (source).  Mondo
looks for files by their names alone, with `opendir` and `lstat`, and never at the device
they are on (`open_and_list_dir` in `libmondo-filelist.c`, source).  Real, `debian13-sv`, a
backup of everything:

| On the old machine | In the backup |
|---|---|
| a subvolume that fstab mounts, or that somebody mounted by hand | its files, at the place where it was mounted |
| one below `/` that nothing mounts (`srv/nested`, `.snapshots`) | all of its files, in an ordinary directory |
| a snapshot that a directory leads to (`.snapshots/1/snapshot`) | all of it once more, 36,512 names.  Subvolumes in it are empty directories |
| one that no directory leads to (`@old`) | nothing |

So the third kind takes room, as files of its own: mondo-unpack.md, "Hard links".

**Which subvolumes are made**: those that some record names, for a place or as `/`.  The
records are fstab (`subvol=`, `subvolid=`; of two the last counts, as for the kernel: below),
`mount` in the log, `rootflags=` in the kernel command line of the log, and in GRUB's and
the loader's files, there of each entry for this `/`, but not of what `os-prober` found.
One with a `$` in it is GRUB's to fill in, and says nothing.  `mount` doesn't mark a comma in
a name: only what `mount` itself writes after it is cut off (`user=ann`, `_netdev`, `x-...`).
A subvolume gets its old ID, if a record has it.  All records are held against each other:

| What they say | |
|---|---|
| one path with two IDs, or one ID with two paths | refused, `records_disagree` |
| an ID below 256 that isn't 5, the top level, or from 2^48 on, which the kernel gives none (its source); a name of more than 255 bytes | refused, `not_understood` |
| fstab has another subvolume for `/` than every loader's file | refused, `records_disagree`: it would start one without files |
| only some entries of the boot menu have another one for `/` | [`subvolume_differs`], `start`: these entries find no system |
| at a place something else was there than what is mounted for the restore: another subvolume, another file system on top, something further up that hid the place, or nothing of the btrfs | [`subvolume_differs`], `loss`: the files go into the one that is there for the restore, by fstab mostly, since `load` and the restored system mount that.  It names both, and where the files of the other one are.  If the backup has files of two that go into one, it says that they are mixed, and that of two with one name the one stays that comes later in the backup |
| one has only an ID in every record that knows it | [`btrfs_names`]: it is made as `subvolid-258` |
| fstab names none for two places, and two different ones were there | refused, `btrfs`: only one can be the default |

**Two names on one line.**  The kernel takes the last `subvol=` or `subvolid=` of a line, and
cleans the path (`./@home`, `@h//u`); `load` takes the first `subvol=`, before any
`subvolid=`, and cleans less.  So the layout's line has only the one that counts, as `load`
reads it, with the note `fstab_twice` where there were two.  The backup's own `/etc/fstab`
stays as it is.

`load` numbers subvolumes from 256 on, and makes and deletes one for each ID that it
passes over, 4096 in a row at most.  Not more than 65,536 in all are asked of it here: from
the first one that would need more, the layout has no IDs.  One that can't get its ID gets
another, and so does each one after a gap of more than 4096, counted without the snapshots
that `load` doesn't make; `btrfs_lost` names them all.  If fstab or a loader's file goes by
the ID of any of them, it is refused, `btrfs`; and so it is if one for which the layout has no
ID has to be the default subvolume.

**The default subvolume** is what a mount without `subvol=` shows.  Mondo doesn't record it
at all, so it is always an open point, [`btrfs_default`], with the ID that is set:

| What is known | Value | Level |
|---|---|---|
| a loader's entry for this `/` names none, whatever the others and the log's command line have: with that entry this decides whether the system starts | where `/` is | `start` |
| fstab names none for a place, and the log shows which one was there | that one | `differs`: it can have been changed since.  With such an entry too: `start` |
| the same for `/`, but the log lacks the mounts or the command line, and no loader's file names one | where `/` was | `start` |
| fstab names none for a place, and nothing says which one was there | the top level | `start` for `/`, else `differs` |
| fstab names one for `/`, but no command line does | that one: the kernel most likely found it as the default | `start` |
| only the log's command line names none, and `/` was where fstab has it | that one | `differs` |
| each place is named | the top level, as mkfs has it | `differs` |

**What no record has** is always the open point [`btrfs_lost`].  It lists the subvolumes that
are made, with their IDs, and says that any other one comes back as a directory, or not at
all; that a snapshot comes back as one more copy; and that quotas, read-only subvolumes,
`chattr +C` and what files shared are gone.  Where no record has the top level mounted, it
says that what lay in that beside the subvolumes is gone too: files there, or a directory
such as Timeshift's `timeshift-btrfs`.  A mount of it below `/run`, as Timeshift and desktops
leave behind, doesn't count: Mondo saves nothing of `/run`.  Fedora's `root/var/lib/portables` is such a
subvolume, empty, and nothing names it (real).  A label that no line of fstab or command
line has is lost, with the note `no_label`, as for every file system (real,
`fedora44-uefi`: `fedora_fedora44-uefi`).  Compression isn't in that list: the mount
options have it for all files that are written, and the attribute lists have the property
`btrfs.compression` of single files (real).  That is the setting: which files are packed
goes by the kernel that writes them, and differed after each restore onto a btrfs with
compression (seen; mondo-testing.md, "Stage 3: what came out").  The UUID that the btrfs's
device has of its own, beside the file system's, is new each time too; nothing in fstab or
GRUB goes by it.  Neither is an open point.

**The top directory.**  If nothing mounts the top level, no record has its mode, owner and
times, nor those of directories in it that lead to a subvolume.  They are as `load` makes
them, new.  That isn't an open point: nobody sees them on the running system.

**How it is made**: [`btrfs_features`], what mkfs.btrfs turns on by itself.  That goes by the
release of btrfs-progs, which no record has.  Each is made for the kernel of its number, so
the number of the oldest installed kernel stands for it.  A kernel from elsewhere, such as
from backports, can be newer than the system's btrfs-progs, and the open point says so.

| btrfs-progs | Features |
|---|---|
| any | `extended_iref`, `skinny_metadata` |
| 5.15 or later | `no_holes`, `free_space_tree`.  The latter goes by `space_cache`, as below |
| 6.19 or later | `block_group_tree` (btrfs-progs' own documents).  Not on Ubuntu's family, whose btrfs-progs are older than its newest kernels |

With `space_cache=v1`, `space_cache` or `nospace_cache` the kernel doesn't mount a btrfs that
has the free space tree (its source).  So the tree is made or not by what `mount` shows, else
by the options in fstab and, for `/`, in `rootflags=`: without it as soon as one line has the
old way, since with `space_cache=v2` the kernel makes the tree by itself.

Nodes have 16 KiB, sectors 4 KiB, the checksum is crc32c, metadata are there twice, and data
once, or twice if `df` counts half of the device.  Of the dumps of our 15 guests with btrfs
that show their kernel's version, two (`biglinux`, `void-musl`) have a kernel 6.18 beside newer
btrfs-progs, and `block_group_tree`, which this rule leaves out: an older kernel's btrfs, which
each newer one reads.  Neither is among the systems that are taken.  Under 109 MiB, or 229 MiB
with the data twice, is `fs_small`: mkfs.btrfs 7.3 makes none on less (run, on a plain file).

**One device.**  Which devices belong to a btrfs no record says.  It is refused, `btrfs`,
wherever one shows more than one: `device=` in fstab, the mounts or a command line; two
devices with one UUID; another device for the same place in `mount` or `df` than in the
mountlist; `df` with more room than the device has; GRUB's module for btrfs, where no other
record has one.  Where another one can't be ruled out it is [`btrfs_devices`], `loss`: `df`
with less room than the device has; no list of the disks; or a disk, a partition or a volume
that nothing in the backup knows.  btrfs asks for no type, so each partition counts, but for
an ESP, GRUB's (BIOS boot, PReP), Microsoft's reserved one, an extended one with others in it,
and one of LVM's type that LVM's file names.  What fdisk's list lacks `/proc/partitions` can
have.  A btrfs on LUKS or RAID is refused for that.

**Mounted by hand.**  A subvolume that somebody had mounted, without a line in fstab, has
its files in the backup at that place.  `load` mounts what the layout's `backup_sources`
lists, but not each: it passes over a place where the files get into the subvolume anyway, or
that the backup has them from twice (`unlisted_btrfs` in holt/src/load/unlisted.rs).  The
layout decides by the same rule, in the order of the places, and has only those in the list
that `load` mounts: `unpack` looks for each, and would stop with the disks already erased.
A place that `mount` lists several times counts once, by its last line.  What is mounted
later at a place, or further up, hides what was there, and Mondo saw only what was on top.

| Where it was | | |
|---|---|---|
| at a place where no other mount shows it (`@x` at `/srv/x`) | mounted for the restore; the restored system doesn't | the note `mounted_by_hand` |
| at its own place in a subvolume that is mounted (`@rootfs/srv/nested` at `/srv/nested`) | not mounted; its files go into it all the same | the note `mounted_by_hand` |
| elsewhere, and it can be reached at its own place too, or is mounted there: a nested one or a snapshot at `/mnt/nested`, `@x` beside the top level at `/mnt/top`, a directory of a nested one bound somewhere, `@home` at `/mnt/h` | not mounted.  If its own place could be seen, the backup has its files twice: from there they go into it, from the second place they become plain files in the one above | the note `mounted_twice`, or [`not_mounted`] if they are many or big, as for a bind mount ("fstab and mounts") |
| the same, but its own place was left out of the backup, or was hidden: `@rootfs/var/www/html` at `/var/www`, which itself hides `/var/www/html`; `@rootfs/srv/n` at `/mnt/n`, with something else at `/srv` | the subvolume gets none of its files.  The backup has them from the second place alone, where they become plain files | [`mount_empty`], `loss`, which names both places and what hid the one |
| somewhere that shows another subvolume for the restore than it did: the top level at `/mnt/top`, with something else on `/mnt/top/@x` | mounted, and the files go into what is there now | [`subvolume_differs`], `loss`, as above |
| a snapshot at Snapper's place (`.snapshots/N/snapshot`) that `load` doesn't mount | not made as a subvolume: `load` makes those from a restic repository alone.  Its files come back in directories | [`subvolume_differs`], `loss` |

Hard links between the two copies become copies.  What the backup has comes back in each
row, but for one case: where the files of two subvolumes go into one, only the later of two
with one name stays.  What was hidden during the backup isn't in it, and the point says so.
With such a list `load` also passes over a line of fstab with `noauto` whose place
had nothing mounted, and what was there goes into the file system above, as it was.  If that
line names a snapshot of Timeshift's (`timeshift-btrfs/snapshots/NAME/@`) and nothing that is
mounted shows it, `load` doesn't make it, and the layout hasn't got it: [`mount_empty`].  A line
without `noauto` it would pass over too, if nothing said that it was mounted.  So the layout's
`mounts` has each of those, also where the log hasn't: `load` mounts it, as `unpack` expects, and
what was there goes into that: [`subvolume_differs`].  Such a row stands before the first one
whose place is below its own, as a start of the system would mount it: what is listed later and
further up, `load` takes for what hid the place, and doesn't mount that.  A subvolume with
a comma in its name that `load` would have to mount is refused, `btrfs`: it does that with
`subvol=`, which the comma ends.

Not right yet: a place that really was hidden during the backup, by a later mount further up or
at the same place.  Today's `load` may not mount it, and `unpack --layout` then stops with
"isn't mounted", with the disks already erased.  Mounting the place by hand helps.  The rest is
checked against bko-holt's own plans on named machines.  On random ones that check fails, nearly
always for these places: mondo-testing.md, "Random machines".

mondo-unpack.md, "Two more systems", has what becomes of the mount point.  Another file system
that was mounted by hand stays `not_mounted`.

**A swap file** on btrfs works only with the attribute `chattr +C`, which no archive has.  It
comes back with its contents and can't be used: [`swap_file`], `loss`, with the command that
makes it anew.

**GRUB's own block.**  GRUB from 2.14 on keeps some of its variables in the first MiB of a
btrfs, where no file is, and `grubenv` says so (`env_block=512+1`).  A new btrfs has nothing
there, and GRUB would complain at each start.  So the layout has an empty `grub_env_block`,
which `load` writes, and [`grub_env`] says that what was in it is gone.  With another place,
or a `grubenv` that can't be read, none is made, and it says that.  Seen in the dumps of
three guests; none of them is among the systems that are taken.

### F2FS and NILFS2

Mondo records nothing of how they were made.  Mindi finishes with either as `/`, and its
mountlist has an ordinary row (real, `mint22` and `zorin18`).

| | F2FS | NILFS2 |
|---|---|---|
| how it is made | [`f2fs_features`]: blocks of 4096 bytes and no extra feature, but those that a mount option needs: `compression`, `project_quota` and, for `inline_xattr_size=`, `flexible_inline_xattr`, each with `extra_attr` (from the kernel's source) | [`nilfs2_features`]: blocks of 4096 bytes, or of 1024 or 2048 if `df` shows that; 2048 of them in a segment, unless `df`'s total goes with one other number alone; 5 % of the segments kept free; no features |
| the level | `start` | `start` |
| what is gone | what `encrypt`, `casefold` and the like were used for: in the same point | [`nilfs2_checkpoints`], `loss`: checkpoints and snapshots.  The backup has the files as they were that day |
| at least | 44 MiB (mkfs.f2fs 1.16.0, run) | 16 segments and one block: 128 MiB and 4 KiB with blocks of 4096 bytes, 2048 in a segment (mkfs.nilfs2 2.2.11, run) |

Right on both guests, but neither was made by its installer, so `guesses.tsv` doesn't count
them.  NILFS2 has no extended attributes and no ACLs at all, so none can be missing.  A
smaller `df` than the device allows is said in the same point: the file system is made as
large as its device.

### LVM

| Value | From |
|---|---|
| the group, PVs, LVs, extents, all UUIDs | file: `/etc/lvm/backup/VG` |
| `device` of a PV | the mountlist's PV row with that PV's UUID.  `device = ` in the file is a hint only, as LVM itself says |
| `dm_devices[]` | derived: one for each LV; `dm_name` with each `-` in a name doubled.  `dm-N` from `/proc/partitions` where the size names one LV only, else the next free number in the file's order.  A `dm-N` anywhere else in the log is looked up nowhere but there |
| the LV's content | the mountlist, by `/dev/mapper/NAME` or `/dev/VG/LV` |

The file could be older than the disks.  These must hold, or it is
`lvm_stale`:

- the LVs in the mountlist, in `i-want-my-lvm` and in fdisk's list are all in
  it;
- each LV fdisk lists has exactly that size, and its percent in
  `i-want-my-lvm` is right;
- each PV of a group has its row in the mountlist, and `dev_size` is that
  row's size.  In KiB, rounded down: a partition can have an odd number of
  sectors;
- `pe_start` is at a whole sector of the disk and behind LVM's own label (the first 4 KiB),
  it and all extents fit into `dev_size`, and no extent is used twice.

If no LV's size could be compared with anything, the file may be old without a
sign of it: [`lvm_unchecked`].  `i-want-my-lvm` compares only where it has a
number of extents (`-l N`): a percent is rounded.  An LV that nothing mounts is made and left
empty: "Left out".

**Where the room begins.**  `pe_start` is in this file alone.  `load` makes the group with
the number as it is: `pvcreate` puts the first extent there, and everything lies as far
from it as before.  So with a wrong one that fits all files come back, and only their
place on the disk is another.  That is why nothing else can show it.  It was tried:

- the size of the partition only bounds it from above, by what is left behind the last
  extent.  `rlvm` has nothing left, `elementary8` 3 MiB;
- the number of extents only tells it to one extent, 4 MiB: LVM takes as many as fit.
  Of the numbers that one flipped bit makes of 2048 and that fit, none is caught so, on
  any of 17 dumps;
- LVM's usual is 1 MiB, since version 2.02.73 of 2010, and every real group here has it.
  Another one can be right: an older LVM, `--dataalignment`, a disk that asks for more.

So 1 MiB is taken without a word, and any other has an open point, [`lvm_start`], with the
number.  It is of the level `differs`: slower at worst, where it isn't at a block of the
disk.

**Without the file** (the group's name is known from the mountlist, but no
backup file, or a damaged one): names from the mountlist and `i-want-my-lvm`,
sizes from fdisk's list, the extent size from the `vgcreate` line, LVs laid one
after the other, linear, on the PVs in order.  UUIDs are new.  These are
guesses: [`lvm_layout`], which says for each volume from which extent of which
device it goes, and [`lvm_uuids`], which has the time, host and version LVM will
show too.  The other fields are what `vgcreate`
would give: status `RESIZEABLE, READ, WRITE` for the group, `ALLOCATABLE` for
a PV, `READ, WRITE, VISIBLE` for an LV, no flags, `pe_start` 1 MiB, `pe_count`
what fits after it, `stripe_count` 1, `creation_host` `bko-mondo` and time 0.  `load` copies a field that is missing
into LVM's text as empty.  An LV without a size is asked for as
`VG/LV.extents`, with what the percent comes to as the offer.  A whole disk as
a PV is found by the file's hint.  New UUIDs aren't random but the start of a SHA-256 over the
backup's identity and the name, in LVM's letters: principle 5.

### fstab and mounts

`storage.fstab` has every line, as holt writes it.  `resolves_to` is the
kernel name (`vda2`, `dm-0`) and is what `load` mounts by:

| Spec | Resolved by |
|---|---|
| `UUID=`, `/dev/disk/by-uuid/` | the content's UUID; FAT's without regard to case |
| `LABEL=`, `/dev/disk/by-label/` | the content's label, from the mountlist.  In a link's name each `\xNN` is a byte |
| `/dev/vda2` | the name.  The new disk may have another: [`device_name`], or a note with `nofail` or `noauto` |
| `/dev/mapper/NAME`, `/dev/VG/LV`, `/dev/disk/by-id/dm-name-NAME` | the LV |
| `PARTUUID=`, `/dev/disk/by-partuuid/` | below |
| `PARTLABEL=`, any other link in `/dev/disk/by-id/`, `/dev/disk/by-path/` | the mountlist row of that mount point |
| any other link in `/dev/disk/` | not at all |
| swap file, network, tmpfs, `/dev/sr0`, bind and the like | null, rightly.  `/dev/srv/home` isn't one of these: with one more `/` it is an LV, whatever its group's name begins with |

**A line that can't be resolved** gets null.  `load` only notes that, and what
belongs there would land in the file system above.  So for `/`, `/boot`, the
ESP, `/usr`, `/var` and `/etc`, and for any mount point with files in the
backup, it is a refusal, `reference`.  For the rest it is a note with `noauto`
or `nofail` (a USB disk), else the open point [`mount_missing`].  Both give
Mindi's reason, if the log has one.  With `noauto` or `nofail` **and** files, at a
place that isn't one of the system's own, it is that open point too, at the level
`loss`, if nothing was mounted there by the log's list of mounts, the mountlist
and `df`: then the files were on the file system above.  Without that list it can't
be told whose they are, perhaps an encrypted disk's, and it stays a refusal.  For a
swap the open point has the UUIDs of the swaps that no line names: it may be one of
them.  If the line is null because its disk or volume group isn't made,
`disk_left_out` has its path.

The other way round: what the mountlist, `mount result:` or `df` has mounted,
with files in the backup, and `load` doesn't mount, is [`not_mounted`].  The
files go into the file system above, where there may be no room for them.  One
that was empty, or left out of the backup, isn't mentioned.

- A disk or a volume that no line of fstab has.  A tag in the wrong case
  (`uuid=`) is such a line: `mount` doesn't know it either.
- A share, whether fstab has it or not: by its type (`nfs`, `cifs`,
  `fuse.sshfs`, `9p`, `virtiofs` and the like, `tables::share`) or by a source
  like `box:/srv` or `//box/srv`.  `load` mounts none, and once the system does,
  what was restored there is hidden below it.
- A second place: the same device is mounted at its own place too, or fstab has
  the line, with `bind` or `rbind`.  Mondo saves its files twice, once from each
  place.  `load` binds nothing, so the second time they are written into the
  file system above and take their room there, and later the bind mount hides
  them: that isn't harmless.  But the snap of Firefox has such a mount on
  every Ubuntu, with a few dictionaries in it.  So it is `not_mounted` only from
  1000 names below that place on, or with one big file there (virtual machines
  are ten files and 500 GiB); with less it is a note, `mounted_twice`.  A second
  copy of the whole EFI system partition has a note of its own, `esp_twice` (mondo-unpack.md,
  "The ESP twice"); a directory of it that is bound somewhere is `mounted_twice`.  `df`
  doesn't list bind mounts: without `mount result:` fstab's lines are taken to
  have been mounted.

**On top of what fstab has** (2026-12-25).  Something else can have been mounted at a
place where fstab has a file system of its own: another device, a tmpfs, a share, another
directory by `mount --bind`.  Mondo saw only what was on top, but `load` mounts what fstab
has.  So the files from there go into that file system, and what was in it itself isn't in the
backup.  `not_mounted` says both, once for each such place: what was there, by the log, and
what fstab has.  It is `stop`, as the rest of `not_mounted`: what was on top can have been
larger than the file system that its files go into.  Of a btrfs `subvolume_differs` says it
("btrfs").  The same goes for:

- something mounted further up, such as a tmpfs on `/srv` where fstab has `/srv/data`;
- something that was there instead, with fstab's own not mounted at all, as with `noauto`.

If the one below was to be seen at another place too, the text says that the backup has only
what was to be seen there.  If the backup has no files from the place, `mount_empty` is there
already, and its reason names what was on top.

`df` goes first: it has numbers only for what can be seen, and `-` for what is hidden
(`df -aT`, coreutils 9.7, run).  Where it has no numbers for the place itself, the order in
`mount result:` decides; and without that list what `df` has further up, if fstab hasn't got
it there.  Nothing is claimed where that would be wrong or isn't known:

- the same device a second time, or a directory of its own bound over it;
- what stands for a mount that is made at the first look (`autofs`, systemd's automounts);
- an overlay, gocryptfs or mergerfs that names the place itself as its source: it shows the
  files below it;
- a device under a name that can be any device's (`/dev/disk/by-uuid/...`, `/dev/root`);
- what is mounted over `/`: programs that run already don't see it, though `mount` and `df`
  both list it (run, in a user namespace);
- two records that contradict each other about a device of the layout: that is
  [`not_known`], as before;
- a `noauto` line that `load` leaves out, on a machine with a btrfs subvolume that was mounted
  by hand ("btrfs"): the files go into the file system above.

If fstab's own wasn't mounted and nothing else was either, the files were in the file system
above, and go into fstab's own too.  Of that only [`not_known`] tells, as a mount whose
options aren't in the log.  With `noauto` Mindi leaves such a one out of the mountlist, and it
is [`mount_missing`].

With neither `mount result:` nor `df` nobody can say whether something was
mounted by hand, and `not_mounted` says that; and without any list of the disks,
that there may have been more of them.  Not looked at: file systems that
show the files of others (overlay, mergerfs), and those in a file (`/dev/loop`,
snaps).
A swap that no line uses is a note, `swap_unused`.

**Against Mondo's copy.**  Mondo keeps a copy of `/etc/fstab` among its
records.  If a line, or the order, isn't the same in both, the file in the
backup is used, and [`fstab_differs`] shows the lines that only one of them has,
each with the device it means.  Nothing else can tell that a mount point or an
option is wrong.  A copy that can't be used is named in the note `not_read`.

A line that is there twice for the same device is used once, with a note,
`fstab_twice`.  With two devices the one in `mount result:` is right; without
it, `records_disagree`.  One line with two subvolumes has the same note
("btrfs").

A type in fstab agrees with a device's if it is the same; `auto` with any; a
list (`vfat,ext4`) with each in it; `msdos` and `dos` with vfat; `ext4` with
ext2, ext3 and ext4.  `refuse::type_agrees` is the one table for this.

`storage.mounts` gets the rows of `mount result:` that are on the layout's
devices, with their options: dracut writes the root's atime option into the
initramfs, and `load` takes it from there (run).  `storage.swaps` gets each
line of `/proc/swaps` with its type: with `resume_offset=` in the command line,
written as `boot.cmdline.storage.resume_offset`, `load` tells the user that
hibernation into a swap file must be set up again (run).  What `mount result:`
and `/proc/swaps` don't have, though fstab or the mountlist does, is
[`not_known`]: which options were in force, and whether that swap was in use.  A row whose
device isn't the one that `df` has at that place, or else the mountlist, is left out, and
[`not_known`] has both: one of them is damaged.

### References

Every `UUID=`, `LABEL=`, `PARTUUID=` and `/dev/...` in fstab, the command line,
`/etc/kernel/cmdline`, the loader entries, `/etc/default/grub` and `resume`
is looked for in the layout.

- `root=` not found is a refusal, `reference`.  One that names another device
  than fstab's line for `/` is `records_disagree`.  fstab's lines: above.
- `rd.lvm.lv=VG/LV` and `rd.lvm.vg=VG`: the root's must be there, or dracut
  won't activate it; else `reference`.  Others not found: a note.
- `root=/dev/vda2`, a kernel name: [`device_name`].  An LV's name is safe.
- `resume=` not found, and a UUID in `grub.cfg` that no device has: a note,
  `not_found`, with the first 100 of them.  The machine boots without the one,
  and `load` has the other written anew.
- MBR `PARTUUID=SIGNATURE-NN` is checked against the signature and the number.
- GPT `PARTUUID=` isn't in any record together with its partition.  In fstab
  the mount point gives the partition, of several swaps the row with the same
  value in its last column, in `root=` the partition of `/` does;
  the GUID is then written as that partition's `uuid`, from: file.  Placed
  twice or not at all: refused.
- `PARTLABEL=` the same way, into `partlabel`.
- `/dev/disk/by-id/` and `by-path/` name hardware.  For `root=` or a mount
  point other than with `nofail` or `noauto`: an open point [`hardware_name`].
- `/etc/lvm/devices/system.devices` can name a PV by its device (`rlvm`:
  `/dev/vda3`).  On a disk of another name LVM then looks for the PV by its id
  (known, not tried): a note, `lvm_devices`.

### Boot

| Value | From |
|---|---|
| firmware | record: `boot-type` |
| loader | `grub`.  BIOS: record, `bootloader.name`.  UEFI: the ESP's files; Mondo writes GRUB there whatever it is (source) |
| `via_shim` | `shimx64.efi` in the chosen directory.  Without it, but with `mmx64.efi` or a line for it in `BOOTX64.CSV`, it was there: [`efi_shim`] |
| `grub.dir` | names: `/boot/grub2` or `/boot/grub`, the one with a `grub.cfg` |
| `grub.grub_cfg.lang` | file: `grub.cfg` |
| `grub.default_grub` | file, only `GRUB_DISTRIBUTOR` and `GRUB_ENABLE_CRYPTODISK`: what `load` reads.  A tab in it becomes a space.  `/etc/default/grub.d/*.cfg` go over it, in the order of their names, as `grub-mkconfig` and a dump have it.  With one that can't be read, or isn't understood and has the key in it, that key is left out: [`not_known`] |
| `initramfs.generator` | names: dracut has `/usr/bin/dracut` or `/usr/lib/dracut/dracut-init.sh`; initramfs-tools has `/usr/sbin/mkinitramfs` or `/usr/share/initramfs-tools/hooks`.  `update-initramfs` proves nothing: dracut's package has one too, and `ubuefi` has `dracut-install` without dracut.  On Debian's family dpkg's own list must name the package too, and decides between the two: Ubuntu 26.04 has dracut, and `initramfs-tools-core` with `mkinitramfs` beside it.  Without it, [`generator`].  Both there, or not the one in `SYSTEMS`: dracut before initramfs-tools as in holt, [`generator`].  Neither: `needs_answer`.  On Red Hat's family only dracut counts: `load` runs no other there.  An answer for one that isn't installed, while the other is, is `usage` |
| `initramfs.resume` | file: `RESUME=` in `conf.d/resume`; without the file null, and with one that doesn't say null too, [`not_known`] |
| `package_db` | names: `dpkg` for Debian's family if `/var/lib/dpkg/status` is there, `rpm` for Red Hat's if `/var/lib/rpm` or `/usr/lib/sysimage/rpm` is.  Another manager's database beside it is a tool's: MX Linux has rpm's too (real).  Without its own the key is left out, never null.  `load` asks for it in one place, `foreign_package_list`: a list of packages without it can be another manager's, and is refused.  No layout has such a list (`boot.packages`), so this changes no command and turns no check off |
| `kernels.installed` | names, above.  Without `BOOT_IMAGE` the newest counts as running, [`running_kernel`] |
| `esps[]` | the FAT file system mounted at `/boot/efi`, `/efi` or `/boot` that holds `EFI/`, with its files: `contents.files[].path`, and for the loaders `size` and `same_as`, the path of another with the same bytes.  Without them `load` installs GRUB as `debian` on any system (run) |
| `efi` | made up: below |
| `os` | file: os-release (`id`, `version_id`, `version_codename`); `machine` `x86_64`, if the backup has that loader; `kernel_release` the running kernel |
| `host.hostname` | file; without it null, [`not_known`] |

An empty `/boot/efi/EFI/rocky` directory exists on BIOS machines (`rlvm`).  So
directories say nothing about the firmware; files do.

**The made-up EFI entry.**  Mondo doesn't record the firmware's boot entries.
Without any in the layout `load` makes none, and the machine may not start
(run).  So there is always one, [`efi_entry`]:

```
"efi": {"boot_order": ["0000"], "entries": [{"number": "0000",
  "description": "Ubuntu", "active": true, "file": "\\EFI\\ubuntu\\shimx64.efi",
  "partition": {"number": 1, "table": "gpt", "device": "vda1",
                "start_lba": 2048, "sectors": 1562624}}]}
```

- The directory: the only one in `EFI/`, apart from `BOOT` and `Microsoft`,
  that holds `shimx64.efi` or `grubx64.efi`.  Two of them: asked for as
  `boot.entry`.
- The file: `shimx64.efi`, else `grubx64.efi`.
- The description: the second field of the line in `BOOTX64.CSV` (UTF-16) for
  that file, at most 64 printable characters; else the directory's name.  On
  `ubuefi` this gives exactly the entry the firmware had.
- Two directories, and `EFI/BOOT/BOOTX64.EFI`: `same_as` tells `load` whose
  copy it is, and another system's is left alone (run).  If a file couldn't be
  read or it matches none, also with `EFI/Microsoft` as the other one:
  [`efi_fallback_owner`].  `same_as` is the first other path with the same
  bytes, on both sides.
- Only `EFI/BOOT/BOOTX64.EFI`: no entry, and an open point [`efi_fallback`]
  says that the machine will start by the fallback path.

## Guesses

| Name | What | If it is wrong |
|---|---|---|
| `ext_features`, `xfs_features` | as above | GRUB or the kernel can't read the file system.  With another block size: every number that goes by it |
| `btrfs_features`, `f2fs_features`, `nilfs2_features` | what each one's own mkfs turns on by itself: "btrfs", "F2FS and NILFS2" | GRUB or the kernel can't read it, or an option in fstab doesn't work |
| `btrfs_default` | the default subvolume | the kernel or the initramfs looks for `/` in the wrong one, or a mount without a name shows other files |
| `btrfs_devices` | the btrfs was on this device alone, where another one can't be ruled out | the files may not fit, and nothing is on two disks any more |
| `btrfs_names` | made up names for subvolumes of which only the ID is known | what names one by its old name doesn't find it |
| `subvolume_differs` | fstab is right, though something else was mounted there | the files are in the other subvolume, or mixed with those of that one |
| `ext_inodes` | mkfs decides | the restore can run out of inodes |
| `fat_bits` | FAT32 | old firmware may not read the ESP |
| `fs_uuid` | a new UUID: the old one isn't recorded.  Or the mountlist's, where GRUB's files look for another | what names the old one doesn't find it |
| `boot_disk` | the disk of `/boot`, or of two that could be right the better one | the BIOS starts another disk's old GRUB |
| `efi_entry`, `efi_fallback` | as above | the firmware doesn't find the system by itself |
| `efi_fallback_owner` | this system's | another system's fallback loader is replaced |
| `may_not_fit` | the files fit on the file systems: "Room" | `unpack` stops for want of room |
| `much_kept` | `df` in the log is right that more than a tenth of an ext file system is kept for root.  mke2fs keeps 5 %, and in the real logs it was 0.05 to 7.4 %.  The value stays | programs find the file system full while there is room; `tune2fs -m 5` makes it right, also later |
| `lvm_unchecked` | `/etc/lvm/backup` is up to date | LVs as they once were; the files may not fit |
| `generator` | two are installed, or not the usual one, or dpkg's list and the program don't agree | the initramfs is made with the unused one |
| `lvm_start` | the volumes begin where `/etc/lvm/backup` says, though that isn't LVM's 1 MiB | they lie elsewhere on the disk, with the same files, and may be slower |
| `lvm_layout`, `lvm_uuids` | no `/etc/lvm/backup` | an LV too small; what names an LVM UUID fails |
| `fstab_differs` | `/etc/fstab` in the backup, not Mondo's copy of it | the system doesn't mount what it needs |
| `running_kernel` | the newest kernel was running.  The text names the others that are installed | only the layout says it wrongly: which one starts is up to GRUB's menu, usually the newest |
| `os_release_copy` | the system is the one that `/usr/lib/os-release` names | bko-holt makes the initramfs and GRUB's menu in the way of another system |
| `os_answered` | not a guess but an answer: the user's `--set os=...`, where no os-release says what system it is.  With what the other files, the kernels' names and the ESP say, for it or against it | the same; and the restored system has no os-release that says what it is |
| `sector_size` | with a log: fdisk's sectors of 4096 bytes are right, though `df` counts smaller blocks on a file system there, which can't be | the partitions aren't where the table says |
| `table`, `disk_id`, `disk_size`, `sector_size`, `starts`, `types`, `bios_boot`, `bootable` | "Without a log" | the machine may not start; on a disk with 4096-byte sectors the partitions aren't where the table says |

One guess is one decision, not one number: `ext_features` covers every ext
file system.  A user who has to read forty lines reads none.  Each has the
paths it covers, and names the value that was used: every new LVM id, every
feature.  So a changed value changes the text, and with it the token.

**Left out** is the other kind of open point: something of the source won't
come back.

| Name | What |
|---|---|
| `part_saved` | a backup of less than the whole system: "Paths that Mondo leaves out" |
| `empty_partition` | a partition on a used disk that isn't in the backup.  It is made, empty.  Not for BIOS boot, PReP and Microsoft reserved, which are made empty by right |
| `empty_lv` | the same for an LV |
| `disk_left_out` | a data disk or a volume group that isn't in the backup isn't made: above.  If a line of fstab without `nofail` and `noauto` names it, the system waits for it at boot and may stop there: `start` |
| `mount_empty` | a file system on a disk of the layout, or a subvolume of a btrfs, with no files in the backup, though fstab mounts it or it was mounted.  The target is erased, and it comes back empty.  The text goes by what the log shows ("Empty file systems"): it may have been empty, or there were files, and whether the user excluded it, or what was mounted on top of it.  If it was empty for certain there is a note instead, `was_empty` |
| `mount_missing` | fstab mounts something that no record has: above.  With `nofail` or `noauto`, and files there: the line stays and does nothing, and the files go into the file system above, `loss`.  Or it mounts a file system that is made empty (`vdb.use=yes`) with its log or its data on another device (`logdev=` and the like): it is made on one, so it doesn't mount until that option is gone from fstab |
| `btrfs_lost` | of a btrfs all that no record has: which other subvolumes and snapshots there were, quotas and more ("btrfs").  Every btrfs has this point |
| `subvolume_differs` | some entries of the boot menu have another subvolume for `/`, which will have no files.  Or the files of one go into another ("btrfs").  Or a snapshot at Snapper's place that was mounted by hand comes back in directories |
| `swap_file` | a swap file on btrfs, which can't be used until it is made anew |
| `grub_env` | what GRUB kept in its own block of a btrfs |
| `nilfs2_checkpoints` | the checkpoints and snapshots of a NILFS2 |
| `kernel_missing` | a kernel that GRUB's menu, the command line or a file in `/boot` names has no image or no modules in the backup: it won't start.  `config-` and `System.map-` count only if no `grub.cfg` names kernels, or one can't be read: on Ubuntu they are of the package with the modules, and stay when the image is removed |
| `no_entries` | GRUB takes its menu from `/boot/loader/entries` (`blscfg` in `grub.cfg`, or `GRUB_ENABLE_BLSCFG=true`), and the backup has no file there.  Nothing makes them again: Rocky's `/etc/grub.d/10_linux` only reads them (read in the real backup) |
| `efi_shim` | `shimx64.efi` was on the ESP and isn't in the backup: with Secure Boot on, the machine doesn't start |
| `efi_grub` | `shimx64.efi` is there, but not `grubx64.efi` or `grub.cfg` beside it: shim has nothing to start.  Or KDE neon hasn't got `EFI/ubuntu/grub.cfg`, or another system that is made from Ubuntu (`ID_LIKE` or `UBUNTU_CODENAME` in os-release) and has a directory of its own has `EFI/ubuntu` without it: the GRUB that Ubuntu signs reads that one (knowledge; seen that neon has both).  On Debian's family `load`'s `grub-install` should put them back; on Red Hat's it doesn't run with UEFI |
| `not_known` | what the machine had and nothing in the backup says, all in one: its name, `GRUB_DISTRIBUTOR`, the language of GRUB's menu, the name of the system's version on Debian's family, `RESUME`, the options of mounts, the swaps in use, how full a file system was and how much of it is kept for root, a FAT's clusters, whose copy a loader is.  Each with the source that would have said it.  `load` has a default for each |
| `not_mounted` | what was mounted, with files in the backup, and `load` doesn't mount: a device that no line of fstab has, a share, a second place with many or big files ("fstab and mounts").  They go into the file system above it, and if they don't fit there, the restore stops halfway.  Or something was on top of a file system that fstab has, there or further up: its files go into that one, whose own aren't in the backup.  Also: that this isn't known |
| `hardware_name`, `device_name` | fstab or `root=` names a disk by its hardware (`by-id`, `by-path`) or by its kernel name.  The new disk may have another name: edit fstab, or the kernel command line, after the restore |
| `no_labels` | SELinux is enforcing, or `/etc/selinux/config` can't be used, has another word, or isn't there on Red Hat's family, and it may be, and the backup was made without the lists of attributes (`xattr FALSE`): the system doesn't start until it is relabelled.  star keeps the labels in its sets in any case, so of such a backup it is said only of the big files, which Mondo keeps by themselves |
| `encrypted_home` | a directory that was encrypted for itself (eCryptfs, gocryptfs, EncFS, CryFS) and open during the backup, or a file system with encrypted directories (`.fscrypt` at its top): the files come back readable.  By `mount result:`; without that by fstab, the mountlist and the names in the file lists, and then the text says "may have been" |
| `not_understood` | lines of a file or a section that decides no place, size or UUID, word for word.  Nothing is taken from such a file: "Bad sources" |

`overruled` is the third kind, `answer`: a `--set` against the backup.  So is
`os_answered`, where the backup says nothing.  The risk of `overruled`
is that of the name: a wrong size, a wrong disk to start from, and so on.

`system_unproven` is the fourth, `unproven`: nobody has restored such a system
from Mondo in a test, or none with such disks ("How well it is tested").

`may_not_fit` is the fifth, `possible`: nothing was guessed, but it can go wrong
("Room").  So is `part_saved` where it isn't certain that something is missing.  It isn't counted in "bko-mondo filled in N things itself", and the page
doesn't say what it was worked out from.

There is one open point of a name, however many disks it is about, but for
`overruled`, `mount_missing` (one for each line of fstab), `not_mounted` (one
for each kind of mount, and one for each place in fstab that had something on top), and
`btrfs_default`, `btrfs_names`, `subvolume_differs` and `mount_empty` of a btrfs (one for each
file system or subvolume).

**Empty file systems.**  `df -i` shows how many inodes are in use.  Some are the file
system's own, so an empty one has a fixed number (run, with mke2fs 1.47.2 and mkfs.xfs):

| | Inodes in use when it is empty |
|---|---|
| ext2, ext3, ext4 | 11, with `/lost+found`.  12 or 13 with `orphan_file` or project quotas |
| XFS | 3, up to 6 with quotas |
| FAT, btrfs | `df -i` has no numbers.  An empty subvolume is never called empty for certain |

With no more in use than that (11 and 3) it was empty, if Mondo looked there at all: that
is a note.  With 12 it isn't said, since 12 can be one file.  And if the directory was
excluded, or nothing tells whether it was, the point stays.  `debian13-old` had such a
`/home`, and the page called its files lost.

### Levels

Each open point has a level, by the worst that a wrong guess leads to:

| Level | Heading on the page | Codes |
|---|---|---|
| `stop` | If one of these is wrong, the restore can stop halfway, with the disks already erased: | `ext_inodes`, `lvm_layout`, `lvm_unchecked`, `disk_size`, `not_mounted`, `may_not_fit`; `overruled` for a size (`vda.sectors`, `vda2.sectors`, `VG/LV.extents`) |
| `start` | If one of these is wrong, the restored system may not start: | `ext_features`, `xfs_features`, `btrfs_features`, `btrfs_default` where it decides which one `/` is, `f2fs_features`, `nilfs2_features`, `subvolume_differs` of the boot menu, `fat_bits`, `fs_uuid`, `boot_disk`, `efi_entry`, `efi_fallback`, `generator`, `table`, `sector_size`, `types`, `bios_boot`, `bootable`, `hardware_name`, `device_name`, `mount_missing`, `fstab_differs`, `kernel_missing`, `no_entries`, `efi_shim`, `efi_grub`, `no_labels`, `os_release_copy`, `os_answered`, `system_unproven`, any other `overruled` |
| `loss` | These will be gone or unprotected after the restore: | `part_saved`, `starts`, `disk_left_out`, `mount_empty`, `empty_partition`, `empty_lv`, `efi_fallback_owner`, `encrypted_home`, `btrfs_lost`, `btrfs_devices`, `subvolume_differs`, `swap_file`, `nilfs2_checkpoints` |
| `differs` | These may differ from the old machine: | `lvm_uuids`, `lvm_start`, `running_kernel`, `not_known`, `disk_id`, `much_kept`, `not_understood`, `btrfs_names`, any other `btrfs_default`, `grub_env` |

`disk_id` is `start` if fstab or a kernel command line has a `PARTUUID=` in the
form an MBR gives, which is made from the disk's id.  `disk_left_out` is `start`
if the system waits for the disk at boot, and `mount_missing` is `loss` if it
doesn't.  `part_saved` is `start` if one of `/bin`, `/boot`, `/dev`, `/etc`, `/lib`,
`/lib64`, `/proc`, `/run`, `/sbin`, `/sys` and `/usr` is missing, or was saved only in part.

`make::LEVELS` is the table, and `layout/levels.rs` holds a second one of code,
level and text (`risk`), each of which some machine of the tests must give.  So
neither a level nor a text can change alone.  A code that is in no table would
be `stop`.

### Room

Restored files can take more room than they took: mondo-unpack.md, "Room".  Mostly it is
hard links, which hold only within one of Mondo's sets.  So a backup may not fit on a
disk of the old size, and `load` has erased that by the time `unpack` finds out.

**What the records tell.**  The number of sets, which sets have names on which file
system (all of `filelist.N` is read anyway), the size of the big files from their slice
0, and by the log's `df` the size of each file system and how much was in use.  Not in
them: the size of any other file, or which names were one file.  So this is a rough
count: 20 MiB for each set whose names are all on that file system, the last one left out
since it can be small, and the big files.  Nine real backups:

| Backup | MiB a set | In use, by `df` | Rough count | The file system |
|---|---|---|---|---|
| `elementary8` | 20.5 | 9.7 GiB | 13.2 GiB | 11.4 GiB: warned, and it doesn't fit |
| `deb`, `ubuefi`, `rlvm`, `debian13-4kn`, `debian13-old`, `devuan6`, `kali`, `rocky10-old` | 18 to 22 | | far below | not warned, and they fit |

**When there is a warning**: only if the rough count is over what the file system holds.
It is the open point `may_not_fit`, "the files may not fit on /", of the level `stop`, with the size, what was in use
and the rough count of each such file system.  It says that they *may* not fit: each set
can hold a few MiB less.  What it holds is what a new file system has for files, at least:
mondo-unpack.md, "What a new file system holds".

It can also be missing where it would be right: if the sets hold a little more than 20 MiB
on the average and the file system is nearly full by this count.  `unpack` doesn't rely on
it.  It counts for itself before it writes, with a margin.

**What to do about it.**  The page has two things:

- `bko-mondo check --layout FILE`, a step of its own before the `load` commands if the
  point is open.  It reads the whole backup, which takes about as long as `unpack` (66 s
  and 75 s for two backups of `elementary8`), and says for each file system whether the files
  fit, and in its last line whether all do.  It counts what the files take, and what
  directories, attributes and the file system's own lists can take at most ("up to ... with
  their directories and attributes", where only that is too much); XFS's inodes, which lie
  among the data; and how many files there are against the layout's inodes.  A file system
  that fstab mounts at two places is one, "/ and /srv/x", with its room once.  If they don't
  fit, or may not, it ends with 7, which nothing else means; 4 is a fault in the backup.  On top of a
  plain `check` the count costs nothing that can be measured (9.4 s and 9.4 s, 24.2 s
  and 24.6 s).  `layout` itself doesn't read the sets, and takes a second or two;
- the words for bko-holt's `--fit` that give the new room of a larger disk to that file
  system.  They have to be in **each** `load` command.

**btrfs, F2FS and NILFS2.**  What they hold is said in mondo-unpack.md, "What a new file
system holds".  Of a btrfs nobody can tell it beforehand: it compresses files, and gives
room to its own tables in large pieces.  So its answer is never that the files don't fit,
and that they do only where even the upper bound fits without an eighth of it, or 3 GiB if
that is less, for those tables.  In between, the page and `check --layout` say that it can't
be told beforehand, and why.  All subvolumes of one btrfs are one place, with its room once.
`--fit` can make all three larger.  A smaller disk is refused by `load` itself, before it
writes: the layout doesn't say how much of them was in use (run, `--fit vda=10`).

**Too few inodes.**  Split hard links need more inodes than the source had.  `load` makes an
ext file system with the number that the layout has, also on a larger disk (`ext_resized` in
`holt/src/load/fit.rs`), so neither a larger disk nor `--fit` helps, and there is no `--set`
for it.  `check --layout` names the way out: a file system made by hand with `mkfs.ext4 -N`,
and `unpack --target` into it.  XFS makes its inodes as they are needed, in up to 25 % of
its room (5 % from 1 TiB, 1 % from 50 TiB on), as `mkfs.xfs` sets it: a layout can't say
otherwise, so more than that is only "too close to say".

bko-holt has two such words (`holt/src/load/fit.rs`), and the page names one only where
it does what is said:

| Words | When |
|---|---|
| `vda=fill` | the file system is on the largest partition of its disk, alone the largest |
| `vda=fill-lv` | it is mounted at `/`, on an LV of a group whose one PV is that partition, in linear segments, and no snapshot has to do with it |
| none | anything else: `/boot` on a partition of its own, `/home` on an LV, two PVs, logical partitions, two partitions of one size, FAT |

And for both an ext or XFS that fills its device to the last block, or a btrfs, F2FS or
NILFS2, since `load` grows no other.  Where there are none the page says so, and names the
other way: `unpack --target` into a larger file system.  `--fit` can also make a partition
smaller and so another larger, but by hand, and the page doesn't try to explain that.
Compared with bko-holt's own `fit_each` on all layouts of the tests (124 file systems, 63
with words): the same answer each time.

### How well it is tested

`mondo.grade` and the line below the system's name say what stands behind the
layout.  `mondo/tests/matrix.tsv` has a row for each guest of each Linux system
that bko-holt restores: whether Mondo can make a backup there, the guest's
disks, what `layout` answers, and the grade.  The program has the file built in,
and the tests hold it to holt's `SUPPORTED` and to the fixtures: a row can be
`proven` only with the records of the backup that was restored.  Since 2026-12-25
there are 20 such rows, of 12 of the 19 systems that `layout` takes and of MX Linux 25
(mondo-testing.md, "In one screen").

| `name` | When | Line |
|---|---|---|
| `proven` | the system has a proven row, and nothing on this machine's disks is new to it | Restores of this system from Mondo backups have been tested. |
| `proven_other_disks` | it has one, but not with such disks | Restores of this system have been tested, but not with disks like these (UEFI, FAT). |
| `proven_other_records` | it has one with such disks, but this backup has no usable list of partitions in Mondo's log.  With other disks too, the line above goes on: `..., and not from a backup without a usable log of Mondo's.` | Restores of this system have been tested, but not from a backup without a usable log of Mondo's. |
| `unsure` | [`os_release_copy`] and [`os_answered`]: whatever the copy or the user says | It isn't sure which system this is, so nothing can be said of tests with it. |
| the same | the version is one that was tested, but the codename isn't that version's (`CODENAMES` in `grade.rs`), on MX Linux too | Its os-release has the version 24.04 with the codename resolute, which don't belong together, so nothing can be said of tests with it. |
| `records` | only its records were tested.  No row has that yet | No Mondo backup of this system has been restored in a test yet; only its records were tested. |
| `modelled` | everything else that is taken | No Mondo backup of this system has been tested.  Keep the old disk until the restored system has started. |

**Systems with another's name.**  Proxmox VE, Proxmox Backup Server, Proxmox Mail
Gateway, TrueNAS and MX Linux have Debian's `ID`.  They are known by files of
their own (`MARKS` and `MX` in `names.rs`): `/usr/bin/pveversion`;
`/usr/sbin/proxmox-backup-manager`; `/usr/bin/pmgversion`; `/data/freenas-v1.db` or
`/usr/local/bin/truenas-grub.py`; `/etc/mx-version`.  For Backup Server and Mail
Gateway, which nobody here has seen (knowledge), also by dpkg's
`proxmox-backup-server.md5sums` and `pmg-api.md5sums`; Backup Server's client
alone is no reason.  All but MX are
`os_unsupported`, with their real name, before the disks are looked at.  MX is
restored as Debian, but has its own rows, so no test with Debian counts for it,
and the line begins with `This is MX Linux, though it calls itself Debian.`

A system is its `ID` and major version: Debian 13 is not Debian 12.  Where the
name in the list has a dot, the number after it counts too: Ubuntu 24.10 is
taken, but it isn't the tested 24.04.  Its disks
are a set of words: BIOS or UEFI, MBR or GPT, logical partitions, 4096-byte
sectors, more than one disk, each kind of file system, swap, LVM, stripes.  A
machine is proven if **one** proven row has all of its words, and LVM is on both
or on neither.  Less than was proven is fine otherwise, since each file system
of the proven one was made, filled and read (but see btrfs, below).  Two rows aren't added up: BIOS
with XFS and UEFI with ext4 don't prove UEFI with XFS.  A row counts for every machine
with its words: `rocky10` was never backed up, but `rocky10-old` has the same words.  In
brackets is what the nearest proven row lacks, or `no LVM`.  A kind of file system without a word is
never proven.

**btrfs, F2FS and NILFS2** were each restored in one way only: `/` on it, and `/boot` on ext4
or XFS.  So these three have more words than one (2026-12-25, `ROOTS` in `grade.rs`).  Their
own word means that `/` is on it, in a row of the matrix too, if that is `proven`.  Each of
these is new to every proven row, and is named so on the page:

| Where it is | On the page |
|---|---|
| GRUB reads `/boot` from it, be it `/boot`'s own or `/`'s | `/boot on btrfs`, `/boot on F2FS`, `/boot on NILFS2` |
| it isn't `/`'s, such as a disk for data | `btrfs elsewhere than at /`, and so for the two others |
| `/` is the top level of a btrfs, no subvolume | `/ in the top level of a btrfs` |

And as with LVM, a machine has its `/` on such a file system or not, and so must the proven row:
`/ not on btrfs`, `/ not on F2FS`, `/ not on NILFS2`.  Without that a Fedora 44 with `/` on
ext4 would have been called tested, since `fedora44` has an ext4: for `/boot`.  Two rows still
aren't added up: Debian 13 was restored with `/` on ext4 and with `/` on btrfs, but one with `/`
on ext4 and data on btrfs wasn't.  What is proven on one system says nothing of another: btrfs
counts on Debian 13 and Fedora 44, F2FS on Linux Mint 22, NILFS2 on Zorin OS 18.

ext2, ext3, ext4 and XFS have one word each, wherever they are.  So by the rule of "less is
fine" a Devuan 6 with `/` on ext4 counts as tested, though `devuan6` had its `/` on ext3 and
only `/boot` on ext4.

Not in the words, so not on the page: how big a disk is, how many partitions
or volumes there are, which subvolumes a btrfs has, and which kernel or GRUB the system has.

All lines but the first are open points too: `system_unproven`.

### Notes

They need no acceptance: a disk with no row in the mountlist (the disk
the ISO was written to is one), a label (`no_label`) or GPT names that are lost, a feature
that was dropped, a mount point that the mountlist had wrong (`mount_point`), a
line of fstab that is null with `noauto`, a swap file with `resume_offset`, a
small source that couldn't be read or a check that so
couldn't be made (`not_read`), a second place of a file system with few and
small files or of a subvolume (`mounted_twice`), a subvolume that was mounted by hand
(`mounted_by_hand`), a kernel without
a file in `/boot/loader/entries` (`no_entry`), an LVM file from before 2010
without `metadata_copies` (`lvm_old`), a file system that was empty and is again
(`was_empty`), a kernel newer than the one that ran (`newer_kernel`), what Mondo left out
(`left_out`) and what it saved of mounted images (`snaps`), both below, an
`/etc/multipath.conf` without a disk
on multipath (`multipath_conf`), what a backup without Mondo's `-z` lacks
besides labels: ACLs, file capabilities and other extended attributes
(`no_attributes`), and two about what `load` won't do.  `debconf_device`: on
Debian's family with BIOS, `grub-pc` remembers its disk by hardware, and its
next update asks for the new one.  `pmbr_active`: Anaconda sets the active
flag of the protective MBR on BIOS and GPT; Mondo doesn't record it.

**Paths that Mondo leaves out.**  Mondo 3.2.2 never saves what is in `/media`, `/mnt/cdrom`,
`/mnt/floppy`, `/tmp`, `/selinux`, `/proc`, `/sys`, `/run`, `/dev/shm`, `/var/cache/mondo`
and `/var/cache/mindi`, by the path and whatever is mounted there (source, and the line
`Excluding paths = '...'` in the log of every real backup).  After that come the paths that
the user excluded (`-E`).  The restored system has none of it.  What is mounted anywhere else
is saved, a file system of the kernel's own too (mondo-unpack.md, "Mount points").  Every layout has the note `left_out`:

```
not in the backup, so gone after a restore: whatever was in /media, which Mondo
never saves, and in /srv/films, which was excluded when the backup was made.
Nor is what was in /tmp, /run, /mnt/cdrom and /mnt/floppy
```

`/media` stands first since people keep files there, on a second disk.  The kernel's own
directories and the two caches aren't named.  Without the log only Mondo's own list is
known, and the note says that more may have been left out.  Of the user's paths up to 20
are named.

Mondo compares the paths letter by letter (`mondo_makefilelist`: is `|PATH|` in
the list?).  So `-E /srv/` leaves out nothing, and a path below an excluded one is saved
if `-I` names it itself: with `-I "/|/media/data"` `/media/data` is in the backup.  The
note goes by the same rule.  The excluded directory itself is in the backup, empty.

**A backup of less than the whole system.**  Mondo can be told to save only some
directories (`-I`), or the files on a list (`-J`), and it writes full records of the
disks all the same.  Then there is the open point `part_saved`: only what was saved comes
back, and everything else is gone.

| The log | The file lists | The page |
|---|---|---|
| `include_paths = '/'` | have the eight of `TOP` that a start needs: `/bin`, `/dev`, `/lib`, `/lib64`, `/proc`, `/run`, `/sbin`, `/sys` | nothing.  So are all real backups here |
| the same | lack one of these | it isn't certain that the whole system is in the backup |
| `/`, and what Mondo doesn't come to from there (`-I "/\|/media/data"`) | | as with `/` alone |
| `/`, and what it has already, or a word that isn't a path | lack any of `TOP` | it isn't certain: a list of some directories looks like this when it is damaged |
| `include_paths = '/etc\|/usr'`, which lacks one of `TOP`, `/boot`, `/etc`, `/usr`, `/var` or what the mountlist has mounted | | not the whole system is in the backup: it was made of ... alone (`-I`), with the paths that are missing |
| the same, with something below one of these alone (`/usr/lib`, or `/data/a` of a disk at `/data`) | | the same, "and only a part of /usr" |
| the same, with all of them | | only the note: what was beside those paths is gone too |
| the same | have one of these that isn't on the log's list, nor anything below it | it isn't certain |
| `Using the user-specified filelist` | | made from a list of files (`-J`), so it may lack some of the system |
| none of these lines | | it isn't certain: the log doesn't say what the backup was made of |
| no log | lack one of the eight | not the whole system is in the backup: it has no ... |
| no log | lack another of `TOP`, which a system can do without, as `/srv` | it isn't certain |
| no log | have all of `TOP` | nothing but the note |

`TOP` is 13 directories that stand at the top of every system seen here
(`layout/names.rs`): these eight, `/home`, `/opt`, `/root`, `/srv` and `/tmp`.  Whether
Mondo came to a directory is decided as in the paragraph above.

With `-J` Mondo writes no `include_paths = ` and excludes nothing (source).  The list
itself is in no record, so what it lacked can't be said.  A directory that isn't in `TOP`
and wasn't mounted, `/data` in the file system of `/`, can't be known either: without
`-I` nothing tells that it was there and wasn't named, and with it the note says the
rule.  With `partial_backup` ("Refusals") a backup without the system's own files isn't
taken at all.

To start such a system, the missing directories have to be made again after `unpack`, in
the mounted target: `/dev`, `/proc`, `/run`, `/sys`, `/home`, `/mnt` and the like as empty
directories, `/tmp` with mode 1777, `/root` with 0700, and on systems with everything in
`/usr` `/bin`, `/lib`, `/lib64` and `/sbin` as links to `usr/bin` and so on.  bko-mondo
doesn't make them: it restores what is in the backup.

**Mounted snaps.**  Mondo goes by the path, so it saves what is in a mounted snap as well as
the snap's own image, and `unpack` restores both.  Where the log shows a `squashfs` with
files in the backup, the page has the note `snaps`:

```
images such as snaps were mounted on /snap/core24/1643, /snap/hwctl/123,
/snap/snapd/27710, and Mondo saves what is in them like any other files: 11243 files
and directories.  They are restored too and take room, but as soon as the images are
mounted again, nobody sees them
```

Without the log there is no such note, as nothing else tells what was mounted.  The rough
count of "Room" has these files among those of the file system they come to lie on, and
`may_not_fit` then names them as a reason.  They are restored all the same.  Decided:
kept (user, 2026-12-24; mondo-unpack.md, "Mounted snaps").

## Without a log

The log can be missing or damaged, its fdisk section can be cut off or of an
old form, or two copies can differ.  Then the mountlist is all there is.
Everything in this part is a guess unless `--set` gives it:

- the table: GPT for UEFI.  For BIOS the MBR says it, by where GRUB's core
  starts (byte 0x5c): 1 on an MBR disk, another number on GPT.  And `part_gpt`
  or `part_msdos` in `grub.cfg`.  If they don't agree or neither is there it is
  asked for, since a wrong one doesn't boot.  Other disks are taken to have the
  first one's;
- `/proc/partitions`, which is a section of its own, gives the disk's size and
  the partitions the mountlist doesn't have, if it is there; and fdisk blocks
  of an old form give what they have;
- the sector size: 512;
- the partitions in the order of their numbers, the first at 1 MiB, each on a
  multiple of 1 MiB, sizes as recorded (swap 4 KiB more), not rounded.  The
  size of a swap that `/proc/swaps` doesn't have may be one Mindi made up, and
  the guess names it;
- types by format and mount point: ESP, Linux swap, Linux LVM, Linux
  filesystem; MBR `0x82`, `0x8e`, `0x83`;
- BIOS and GPT need a BIOS boot partition: 1 MiB, in the first gap in the
  numbers, or with the next free number;
- other gaps in the numbers stay gaps, and the guess says that a partition may
  have been there;
- `bootable`: the partition of `/boot`, else of `/`, on MBR;
- the disk's size: what the above needs, and with GPT the 33 sectors at the end
  for its copy.  No more: `load` refuses a disk that is smaller than the
  layout's, and the old one must do.  (First it was 1 MiB more, and the modelled
  records showed 5 of 13 machines whose own disk would have been refused);
- `disk_signature` from `BOOTLOADER.MBR`; a GUID made as LVM's are.

An MBR partition with a number over 4 means logical partitions, whose places
can't be worked out: refused, `needs_log`.  So is one of 1 KiB, which is an
extended one, and a disk of over 2 TiB on MBR.

## Refusals

All before anything is written.  `media.rs`'s come first, as in
mondo-unpack.md.  The new ones, about in the order they are checked.  Where the
text names no `--set`, this follows it: "The files in the backup can still be
restored: mount an empty file system, and give its mount point to `bko-mondo
unpack --target DIR`".  `unpack` refuses a directory that nothing is mounted at.

| Code | Text (`...` is filled in) |
|---|---|
| `os_unknown` | the backup has no os-release that can be read, so it can't be told what system this is: ....  By /etc/debian_version, ..., it looks like ...: if that is so, give `--set os=...`.  Instead of that file it can be the os-release's own name, `/etc/lsb-release`, `/etc/redhat-release` or the newest kernel's name.  What `refuse::check` finds comes first: missing parts, encryption, RAID, ZFS and the like.  What is known by its files is `os_unsupported` all the same |
| `os_unsupported` | the system is ...; and one of the reasons below |
| `arch` | the system isn't x86-64 |
| `partial_backup` | the backup doesn't hold the whole system: ... is missing (it was made with `-I ...` or `-E ...`) |
| `partition_image` | ... was saved as a partition image (`-x`), which can't be restored |
| `luks` | ... is encrypted (...), or: is most likely encrypted (...).  The backup doesn't hold what is needed to make that again |
| `zfs`, `md`, `multipath`, `dmraid` | ... is on ..., which `bko-mondo layout` can't make yet (...) |
| `btrfs` | a btrfs is on more than one device, which `bko-mondo layout` can't make yet: ....  Or: what can't be made of its subvolumes ("btrfs") |
| `fs_unsupported` | ... has the file system ..., which isn't one of ext2, ext3, ext4, xfs, btrfs, f2fs, nilfs2, vfat and swap.  Or: it has its log or its data on another device (`logdev=`, `rtdev=`, `journal_path=`, `journal_dev=` in fstab or the mounts).  An empty one is no reason: `mount_missing` |
| `whole_disk` | ... is a whole disk without partitions, used for ... |
| `lvm_segment` | the volume ... is of the type ...; only linear and striped ones can be made |
| `lvm_stale` | `/etc/lvm/backup/...` isn't the volume group as it was at the backup: ... |
| `not_understood` | ..., line N isn't understood: ...  Or: mountlist.txt, line N has no size for ..., only -1, with the likely cause ("A size of -1").  Also a text for the layout with a control character in it or of 4 KiB, and records that make a layout of over 16 MiB |
| `unreadable` | ... is in the backup but can't be read: ... |
| `records_disagree` | ... is ... by ..., but ... by ....  If one is right, give `--set ...` (where a name of `--set` settles it) |
| `disk_unreadable` | the records name ..., but the log has no partition table for that disk.  Or: no record names a disk that anything of the system is on |
| `loader` | the loader is ...; only GRUB 2 is supported.  Or: no loader was found (...) |
| `esp` | the EFI system partition ... isn't in `/etc/fstab`; its files are in the backup, but its UUID isn't recorded.  Or: it isn't FAT, or its partition has another type |
| `kernel_old` | the oldest installed kernel is ..., too old for ... |
| `needs_uuid` | the UUID of ... isn't recorded, and ... names ..., which no device has.  If it is that one, give `--set ....fs-uuid=...` |
| `reference` | ... names ..., which nothing in the backup has.  With Mindi's reason, if there is one.  With `nofail` or `noauto` also: something was mounted there, or that can't be told without the log's list of mounts |
| `fs_small` | ... is ... on ... KiB; it can't be made on less than ... KiB |
| `bios_boot` | the disk ... is GPT and starts by BIOS, but has no BIOS boot partition.  Or: that has ... bytes, too few for GRUB's core.  Or: its first partition starts at sector ..., which leaves GRUB no room |
| `needs_log` | the partition table can't be worked out without the list of partition tables in Mondo's log: ... |
| `needs_answer` | the backup doesn't say ...; give `--set ...`.  All that is missing at once, one a line |
| `self_check` | the layout failed its own check: ...  This is a fault in bko-mondo |
| `not_a_layout` | (`--check`, `--accept`) ... isn't a layout that `bko-mondo layout` made, or can't be read |
| `layout_old` | (`--check`, `--accept`, `unpack --layout`) the layout was made by an older bko-mondo, which let bko-holt load what nobody had accepted.  Don't load it: make it again with `bko-mondo layout --output`, and accept that one |
| `layout_other_backup` | the layout is of another backup (serial ..., these media: ...) |
| `layout_bad` | (`--check`, `--accept`) the layout can't be used: ... |
| `hash` | (`--accept --hash`) the layout isn't the one that was shown |
| `output` | ... exists already.  Or: is a symbolic link.  Or, with exit 1: can't be written |
| `usage` | (exit 2) the command line, or an answer that can't be |
| `layout_not_accepted` | (`unpack --layout`) the layout has open points nobody accepted: `bko-mondo layout --accept ...`.  Or: it isn't accepted, though its format says it is ("The gate") |

`self_check` is only for a fault of this program.  Each check below that a
sound but unusual backup, or a damaged one, could fail has a refusal of its own
that comes first.  With an answer of the user's a fault is `usage`.

**Why a system isn't taken**, by its rows in the matrix:

| Rows | Reason |
|---|---|
| Mondo can't make a backup on any of its guests (18 systems: image-based ones, NixOS, Guix and the like), and Fedora 44 with `/ostree` | bko-holt can restore it from a BackOtter backup, but Mondo Rescue can't back up systems of this kind, so this backup can't be complete |
| no Linux: FreeBSD, OmniOS, Haiku and nine more (`OTHERS`, not in the matrix) | bko-holt can restore it from a BackOtter backup, but Mondo Rescue is for Linux alone, so this backup can't be complete |
| others | bko-holt can restore it, but not from a Mondo backup yet |
| none for this release, but for another | bko-holt can't restore this release of it |
| none | bko-holt can't restore it |
| one of `SYSTEMS` with `/ostree` | its edition is image-based (it has /ostree), and that can't be restored from a Mondo backup |

All but the first two are followed by the list of `SYSTEMS`.

**Bad sources.**  Where a source is there but damaged, or has a line that isn't
understood:

| Source | |
|---|---|
| mountlist, `mondorestore.cfg`, fstab, `/etc/lvm/backup` with a line that isn't understood, fdisk's text for a disk of the layout | refused: they decide places, sizes and UUIDs, or the firmware |
| os-release that isn't understood | refused: it decides the system.  The user can say it, as with none: `--set os=...`.  Unreadable or not there: `/usr/lib/os-release` if that is there, with the open point `os_release_copy` |
| crypttab | refused: nothing else says for certain that nothing was encrypted |
| mdadm.conf, raidtab | refused only if the log has no mdstat, by which the kernel itself says which arrays there were |
| any other | as if it weren't there.  What it would have given is a guess with its own open point.  A line that isn't understood is an open point besides, `not_understood`; what can't be read is in the note `not_read`.  So is a second copy that is only there to check the first: Mondo's of `/etc/fstab`, `mke2fs.conf` and `raidtab`, `/etc/mdadm.conf`, `/usr/lib/os-release` |

What tells them:

- **luks** (`signs.rs`): a line in crypttab; `rd.luks`, `cryptdevice=` or
  `luks` in a command line; `crypto_LUKS` anywhere; `crypt_uuid` in
  `system.devices`; GRUB's `cryptomount`, its modules `luks`, `luks2` and
  `cryptodisk`; a partition of LUKS's type that nothing uses; a key that opens
  a disk by itself (`/etc/cryptsetup-keys.d/`, `crypto_keyfile.bin`) or the
  `cryptroot` of an old initramfs-tools.
  And **every device of device-mapper's that is no volume of LVM's**, wherever it
  is named: the mountlist, fstab, `mount result:`, `df`, the command lines,
  `RESUME=`, fdisk's list, and as a physical volume in `i-want-my-lvm`,
  `/etc/lvm/backup` and `system.devices`.  Then the text says "most likely
  encrypted".  A name in `/dev/disk/by-id/dm-name-...` counts like the one in
  `/dev/mapper`, and so does an id in `dm-uuid-...`, but for LVM's.
  Without fdisk's list it is also more `dm-` devices in `/proc/partitions` than
  there are volumes and mapped devices mounted by hand, each of these counted
  once, at however many places it is.  What is over can also be Docker's pool or
  another partition in a disk image: by its number nothing tells it from an
  encrypted disk.  With the list nothing is counted, since it names each one.
  `GRUB_ENABLE_CRYPTODISK=y` (or any value that starts with `y`, as grub-install has it)
  only says that GRUB may open a disk, and elementary OS and Mageia set it on every
  machine.  It is a sign only if the backup has neither `/etc/crypttab` nor both
  `mount result:` and a list of the disks; then in any line of any of GRUB's files,
  whatever a later one says, and in one that
  can't be used.
  Not counted: Docker's, os-prober's and a loop device's, a volume
  that is gone but whose group is known, and one that was mounted by hand
  without files in the backup.  Without this `load` would make an empty container
  and only note it, or a plain disk where an encrypted one was.
- **zfs**: the type in the mountlist, fstab, `mount result:` or `df`
  for any mount point; `root=ZFS=`; `zpool.cache` in
  the names; GRUB's module; a ZFS partition that nothing uses.
- **btrfs** on more than one device: "btrfs", "One device".
- **md**: a `raid` row, an array in mdstat, `ARRAY` in mdadm.conf, a line in
  raidtab, `/dev/md*` anywhere, `rd.md.uuid`, GRUB's modules `mdraid09` and
  `mdraid1x`, an unused partition of RAID's type.
- **multipath**, **dmraid**: `/dev/mapper/mpath*`, or a disk's WWID (`3` and
  16 or 32 hexadecimal digits, `2` and 16, `eui.`, `nvme.`), each also with a
  partition's number; an alias that the user chose can't be told from an
  encrypted disk, and is called most likely that.  `isw_`, `ddf1_`, `nvidia_`
  and the like.  Not an LV that some record names: a group can be called
  `mpath1`, or `mdata`, which is no array.  An `/etc/multipath.conf` alone isn't enough: a note.
- **partial_backup**: not in `mondorestore.cfg` at all.  Mondo writes a full,
  ordinary mountlist into a backup of `/etc` alone.  So the names must have
  `/etc/fstab`, a kernel, the GRUB directory, and something below `/usr`,
  `/etc` and `/var`; on UEFI a loader on the ESP.  Such a backup can also lack
  os-release (`lzo` has the link to it alone) or the x86-64 loader.  So this is
  looked at before `os_unknown`, as all else of `refuse::check` is, and before
  `arch`; before `arch` a missing GRUB
  directory alone doesn't count, since other machines start without one.  Before
  any of it is called partial, the signs of LUKS, ZFS, RAID and multipath
  are looked for in what can be read: a system on ZFS with an ESP that isn't
  mounted lacks a loader too, and ZFS is the reason that helps.

Tape and differential backups are refused by `media.rs`.

## The checks before writing

`verify::structure` takes the finished JSON and knows nothing of how it was
made.  Tests break each check: its builder's own in `verify.rs`, and in
`breaks.rs` those that someone else wrote from this list, so that one
misreading doesn't pass both.  `--check`
and `--accept` use it on the file.

1. `format`, `schema`, `os.id`, `os.version_id` or `os.version_codename`, and
   `firmware.mode` are there, and the system is in `SYSTEMS`.  `format` is
   `bko-holt` or `bko-mondo-draft`; which of them is right is no matter of
   structure ("The gate").
2. Disk names, partition names, partition numbers on a disk and dm names are
   there once each.
3. Every partition has `number`, `name`, `type`, `start_lba`, `sectors` over 0
   and the key `content`.  The name is the disk's with that number.  `load`
   drops a partition that lacks one, without a word.
4. No two partitions overlap, but logical ones lie inside the extended one,
   with a free sector before each.  MBR: numbers 1 to 4 primary, at most one
   extended, everything below 2^32 sectors.  The logical ones are numbered from
   5 without a gap.  GPT: numbers up to 128.
5. All is between the first and last usable sector: from 34 to 34 before the
   disk's end with 512-byte sectors, from 6 to 6 before it with 4096.  MBR:
   from 1.  The extended partition counts too.  GPT has `first_usable_lba`,
   and no partition starts before it.
6. Types are GUIDs on GPT and hex bytes on MBR.  `disk_guid` or
   `disk_signature` has its form.  Signature 0 isn't one, and neither is a GUID
   that is all zeros.  No two partitions of a disk have the same `uuid`.  Two
   disks may: a cloned one has all of the other's.
7. Every content has a known `type`, a UUID in the form of that type that isn't
   all zeros, and no UUID is there twice.
8. ext and XFS: `features` isn't empty, each is known; ext4 has `has_journal`
   and `extent`; XFS has `crc` and `ftype`.  ext3 and ext2 have only what they
   can have, and no feature lacks one that it needs ("ext features"; for XFS
   `inobtcount` needs `finobt`).  `block_size` is a power of two from 1024 to
   4096 and no less than a sector of the disk, `blocks` fits the device, the
   inodes with their size take less than three eighths of it, `free_blocks` and
   `reserved_blocks` are less than `blocks`, and the latter at most half.  ext
   has 128 blocks or more.  XFS has 16 MiB or more, and `blocks` with
   `block_size`: without them `load` can't make one under 300 MiB.  FAT has 64
   KiB or more; with `fat_bits` 32 there is room for 8 clusters of the given
   size, or for 65525 sectors where none is given; with 12 there are at most
   4084 clusters, with 16 from 4085 to 65524.  Swap has 40 KiB or more,
   and a `page_size` of 4096, if any.  btrfs has only features that `load` passes on,
   `block_group_tree` not without `free_space_tree` and `no_holes`, a known checksum, nodes
   and sectors of a size that goes together, no more bytes than the device, and as
   `grub_env_block` an empty object, if any.  F2FS and NILFS2 have known features, a block
   size and no more than the device holds.  F2FS has `compression`, `project_quota`,
   `flexible_inline_xattr`, `inode_checksum` and `inode_crtime` only with `extra_attr`: else
   mkfs.f2fs makes none (1.16.0, run).
9. Labels: ext 16 bytes, XFS 12, FAT 11, swap 15, btrfs 255, F2FS 512, NILFS2 80.  FAT's
   has no character that mkfs.fat refuses.
10. LVM: names in LVM's letters, ids in its form (letters, digits, `!` and
    `#`: LVM makes none with the last two, but takes them), an extent size that is
    a power of two or a multiple of 128 KiB, `striped` segments only, that
    cover each LV from 0 without a gap, inside their PV, no extent
    twice.  Each PV's device is a partition with the content `LVM2_member` and
    that id.  `pe_start`, `pe_count` and `dev_size` are there and fit each
    other.  Status: `READ`, `WRITE` and perhaps `RESIZEABLE` for the group,
    `ALLOCATABLE` or nothing for a PV, `READ`, `VISIBLE` and perhaps `WRITE` for
    an LV; `flags` is empty.  With more than one stripe `stripe_size` is a power
    of two from 4 KiB to an extent.  Each LV has one `dm_devices` entry, with the right `dm_name`
    and size.
11. fstab: `/` is there and resolves.  Each `resolves_to` is a device of the
    layout, whose content agrees with the line's type and is what the spec
    says.  No mount point twice, but for `none` and `swap`.
12. A line whose spec names a device of the layout has `resolves_to`, unless
    that device's content is null.  Any other line has null.
13. UEFI: an ESP with the ESP type, FAT, mounted, listed in `esps` with
    `contents.files[].path`, and an entry on it whose file is in the list and
    ends in `.efi`, or no entry and `EFI/BOOT/BOOTX64.EFI`.  `same_as` names a file of the list.
14. BIOS: one disk with `boot_code.kind` `grub2`.  If it is GPT, the first BIOS
    boot partition on it has at least 62 sectors of 512 bytes.  If it is MBR, the first partition
    starts at sector 63 or later: GRUB's core goes before it.
15. `grub.dir` is that of the family, `initramfs.generator` one of the two, and
    dracut on Red Hat's.
16. Every string is free of control characters and under 4 KiB.  Not in
    `mondo`, which `load` doesn't read.  Characters that can't be seen are no
    fault, since a name may have them; they are shown ("What the user sees").

17. Each btrfs is in `storage.btrfs` once, with its UUID and one device.  Each of its
    subvolumes has a path of its own, and an ID from 256 on of its own, if any.  The
    default one is one of them or the top level.  What fstab and `mounts` name of it is
    there.
18. `backup_sources`, if it is there, has `/`, and nothing that `mounts` hasn't, and each
    place once.

In the first form a fault is `self_check`, exit 3; of a file it is
`layout_bad`.  All faults are given, not the first alone.

## The mondo block

`load` ignores a key it doesn't know, so the layout itself carries what is
needed to judge it:

```
"mondo": {
  "schema": 2,
  "version": "0.2.0",
  "backup": {"serial": "...", "made": "Tue Dec 22 10:45:58 AM UTC 2026",
             "system": "Ubuntu 24.04.5 LTS", "records_sha256": "..."},
  "grade": {"name": "proven", "text": "Restores of this system from ..."},
  "answers": ["vda4.type=0fc63daf-..."],
  "values": [
    {"path": "/storage/disks/0/partitions/0/start_lba", "from": "log",
     "source": "fdisk", "checked_by": ["mountlist"]}],
  "open": [
    {"code": "efi_entry", "kind": "guess", "level": "start",
     "paths": ["/boot/efi/entries/0"],
     "from": "derived", "source": "EFI/ubuntu/BOOTX64.CSV",
     "what": "the firmware's entry Ubuntu for EFI/ubuntu/shimx64.efi",
     "why": "Mondo doesn't record the firmware's boot entries",
     "risk": "the firmware may not find the system by itself, or show it by another name",
     "change": []}],
  "notes": [{"code": "disk_left_out", "text": "vdb: nothing of it is in the backup"}],
  "disks": [{"name": "vda", "size_bytes": 17179869184, "model": null}],
  "accepted": {"when": "2026-12-22T12:30:00Z", "sha256": "..."}
}
```

- `values` has one entry for each value from the tables above that isn't
  constant.  `from` is `record`, `file`, `log`, `derived`, `default` or `user`.
- `schema` is 2 since the layouts are drafts at first; one with 1 is refused,
  `layout_old`.
- `grade`: "How well it is tested".
- `kind` is `guess`, `left_out`, `answer`, `unproven` or `possible`; `level` is `stop`,
  `start`, `loss` or `differs`; `change` has each `--set` that answers the
  point, `NAME=VALUE`, and is empty where there is none.
- `answers` are read as `--set` is: they come from a file.
- `backup.records_sha256` is over `mondorestore.cfg` and `mountlist.txt`, each
  with its length before it, as 8 bytes with the highest first; one that isn't
  there or can't be read has the length 0.  `mondorestore.cfg` has the date to the second,
  so it tells two backups apart even where there is no serial.
- `accepted` is null until someone accepts.
- Paths are JSON pointers.

**The token** is what an acceptance is for.  It is a SHA-256 over, each with
its length before it: the layout without `mondo`, parsed and written in the
compact form of `json.rs`; `records_sha256`; the answers; the open points,
sorted by code and paths, with all their fields; the edits.  Before them comes
the name of this scheme, so that another one can't give the same token.  The
file's `format` isn't in it: "The gate".  The open points
and the edits are those worked out now, not those in the file.  So nothing the
user saw can change without a new acceptance, also when a newer bko-mondo
decides or words something otherwise.  Reformatting the file changes nothing.
It guards against mistakes and stale files.  It is no signature: who can write
the file can also accept it.

### The layout's keys

The keys `load` reads, on `ubuefi`, without `mondo`.  Lists are cut to one
entry of a kind, `...` stands for what is left out:

```
{"format": "bko-holt", "schema": 1, "privileged": true,
 "host": {"hostname": "ubuntu24-uefi"},
 "os": {"id": "ubuntu", "version_id": "24.04", "version_codename": "noble",
        "machine": "x86_64", "kernel_release": "6.8.0-149-generic"},
 "firmware": {"mode": "uefi"},
 "storage": {
  "disks": [{"name": "vda", "size_bytes": 17179869184, "logical_sector_size": 512,
    "model": null, "serial": null, "wwid": null, "content": null, "boot_code": null,
    "partition_table": {"type": "gpt", "first_usable_lba": 2048,
      "disk_guid": "48334649-cf12-462e-ac15-9e95ec9245a6"},
    "partitions": [
     {"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 1562624,
      "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "bootable": false,
      "content": {"type": "vfat", "uuid": "DF75-11F7", "label": null,
                  "fat_bits": 32, "sectors_per_cluster": 8}},
     {"name": "vda2", "number": 2, "start_lba": 1564672, "sectors": 31987712,
      "type": "0fc63daf-8483-4772-8e79-3d69d8477de4", "bootable": false,
      "content": {"type": "ext4", "uuid": "29c1c826-d4e3-460d-bc21-c0c1df419ae1",
                  "label": null, "features": ["has_journal", ...],
                  "block_size": 4096, "inode_size": 256, "inodes": 999744,
                  "blocks": 3998464, "free_blocks": 2455408,
                  "reserved_blocks": 199923}}]}],
  "dm_devices": [], "lvm": {"volume_groups": []},
  "fstab": [{"spec": "/dev/disk/by-uuid/DF75-11F7", "file": "/boot/efi",
             "type": "vfat", "options": "defaults", "freq": 0, "passno": 1,
             "resolves_to": "vda1"}, ...],
  "mounts": [{"source": "/dev/vda2", "device": "vda2", "target": "/",
              "fstype": "ext4", "options": "rw,relatime"}, ...],
  "swaps": [{"file": "/swap.img", "type": "file"}]},
 "boot": {
  "loader": {"name": "grub", "firmware": "uefi", "via_shim": true},
  "grub": {"dir": "/boot/grub", "grub_cfg": {"lang": "en_US"},
           "default_grub": {"GRUB_DISTRIBUTOR": "..."}},
  "initramfs": {"generator": "initramfs-tools", "resume": null},
  "kernels": {"installed": [{"version": "6.8.0-149-generic", "running": true}, ...]},
  "cmdline": {"storage": {"resume_offset": null}},
  "esps": [{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [
            {"path": "EFI/ubuntu/shimx64.efi", "size": 966664,
             "same_as": "EFI/BOOT/BOOTX64.EFI"}, ...]}}],
  "efi": {"boot_order": ["0000"], "entries": [...]}}}
```

On MBR the table has `disk_signature` and types are `"0x83"`.  On BIOS the boot
disk has `"boot_code": {"kind": "grub2"}`, and `efi` is null.  An LV, of
`rlvm`:

```
"dm_devices": [{"name": "dm-0", "size_bytes": 14382268416, "content": {...},
  "slaves": ["vda3"], "mounted_at": ["/"], "dm": {
    "dm_name": "rl_rocky10--lvm-root", "mapper_path": "/dev/mapper/rl_rocky10--lvm-root",
    "target": "lvm", "vg": "rl_rocky10-lvm", "lv": "root"}}]
```

with `volume_groups` as `vg_summary` gives them and `device` added to each PV,
and the PV's partition as `{"type": "LVM2_member", "uuid": "Opv0gf-..."}`.

A btrfs, of `debian13-sv`: its content, its entry in `storage.btrfs`, and what is there
only since `/srv/byhand` was mounted by hand, `backup_sources` and `root` in `mounts`:

```
"content": {"type": "btrfs", "uuid": "44827fdc-...", "label": null,
  "features": ["extended_iref", "skinny_metadata", "no_holes"],
  "compat_ro_features": ["free_space_tree"], "checksum": "crc32c",
  "node_size": 16384, "sector_size": 4096, "total_bytes": 14106492928}
"btrfs": [{"uuid": "44827fdc-...", "devices": ["vda3"],
  "allocation_profiles": {"data": ["single"], "metadata": ["dup"], "system": ["dup"]},
  "subvolumes": [{"id": 256, "path": "@rootfs"}, {"id": 257, "path": "@home"},
                 {"id": 258, "path": "@byhand"}],
  "default_subvolume": {"id": 5}}]
"backup_sources": [{"path": "/srv/byhand", "from": "/srv/byhand", "device": "vda3",
  "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/@byhand"}, ...]
```

## Checking and accepting

`--check FILE`:

1. FILE is read (at most 16 MiB) and parsed; it must have one of the two
   formats, and a `mondo` block of schema 2.
2. `backup` must be that of the media: `layout_other_backup`.
3. `verify::structure`: `layout_bad`.
4. The layout is made again from the media with the `answers` in the file.
   What differs is an edit, shown as path, made and in the file.  So neither
   the file's own list of open points nor its values are trusted.
   A key that is there twice is `layout_bad`: `load` takes the first, another
   reader perhaps the second.  A number that is too big for any reader (`1e999`)
   is refused in step 1 already: `not_a_layout`.
   So are answers in the file that can't be.
5. If the format is `bko-holt` and `accepted.sha256` is the token: exit 0.
   Else, with open points, answers or edits, or if the file is a draft: exit 4.
   Else 0.

A refusal while making it again is exit 3, whatever the file says.

Making it again takes 0.2 s for `deb`, 0.4 s for `ubuefi` and 2 s for `rlvm`,
whose sets are bzip2, so there is no reason to keep a second, weaker check.

`--accept FILE` does 1 to 4, prints the open points and the edits, and asks on
the terminal:

```
Type accept to take these 2 points as they are:
```

Only that word is a yes, and only if it is typed after the question: what the
terminal has from before is dropped.  Then `accepted` and the format `bko-holt`
are written.  Without a terminal on
stdin it needs `--hash HEX`, the token of what the user was shown: a front end
such as bko-rescue shows the points itself and passes on the token from the
JSON.  If the file has changed since, it is refused [`hash`].  With nothing to
accept it says so, asks nothing and writes nothing.  Neither a
terminal nor `--hash` is exit 2, and so are both together.  There is no
`--yes`.

### The gate

bko-holt doesn't know the `mondo` block, and shouldn't.  But `load` refuses
every file whose `format` isn't its own, before it looks at a disk.  So a layout
in which something waits for a yes is written as

```
"format": "bko-mondo-draft"
```

and only `--accept` writes `"format": "bko-holt"`.  A layout with no open point
and no answer is `bko-holt` at once.  That holds wherever one is written or
shown: in the file, and in `--json`'s `layout`, whose format is the one that
the state found now asks for, not the file's.  A test in holt gives a draft to
`load --commit`: exit 3, and the disk is byte for byte as it was.

The format isn't part of the token.  It says nothing about the machine, only
whether the rest was accepted, and that is held to the token each time:

| `format` | Acceptance holds, or nothing to accept | It doesn't |
|---|---|---|
| `bko-holt` | exit 0 | exit 4.  `load` would take it, so the text says: "It isn't accepted.  But bko-holt would load it, since its format says it is: ...  Don't load it as it is."  `unpack --layout` refuses it |
| `bko-mondo-draft` | exit 4: `load` doesn't take it, so it must be accepted again | exit 4 |

Were it in the token, an accepted layout could never have the token of what the
user was shown, which was a draft.

What `load` itself can't see is an edit after the acceptance, a draft whose
format someone changed by hand, or a file of schema 1, from a bko-mondo of
before there were drafts, which has `load`'s format with all its open points.
`--check` and `unpack --layout` refuse that one (`layout_old`).  Hence
`--check` before `load` in every list of steps that is printed, and `unpack
--layout` as the second barrier.  No text names `load` for a layout that isn't
accepted.

### An unattended restore

`-Z nuke` with a Mondo backup needs `--layout FILE`, also with `-F
--yes-erase`: those say that disks may be erased, not that a guess is right.
Before the first `load --commit` the front end runs

```
bko-mondo layout --check FILE --media ... --json
```

and goes on only after exit 0.  4 stops with `layout_not_accepted`, and the
text says which command accepts it.  bko-holt isn't asked: it would refuse a
draft, but not a layout that was changed after it was accepted.  A front end
that accepts for its user with `--accept --hash` must not have a terminal on
that command's stdin.

Two more rules for the front end:

- It copies FILE to a tmpfs of its own (0700) first, and every step uses that
  copy.  `--check --json` gives the SHA-256 of the bytes it read
  (`file_sha256`), so the front end can see that it is the same file.
- `load` gets `--map SOURCE=TARGET` for every disk of the layout.  TARGET is a
  path below `/dev`, best the disk's link in `/dev/disk/by-id`, which has the
  serial number in it: `vda=/dev/disk/by-id/virtio-mondotgt-u`.  The bare serial
  is refused (run), though `--only-disk` and `--exclude-disk` take one, so a
  front end that knows the serial looks up its link first.  Disks are never
  paired by order or by size: the layout has no serial, and a wrong pair
  erases the wrong disk.  One that is missing stops the restore before it
  starts (`needs_map`, the front end's own code).

`unpack` gets the option `--layout FILE` as a second barrier, for a layout that
was swapped between the two steps.  It makes the same check before its first
write: `not_a_layout`, `layout_old`, `layout_other_backup`, `layout_bad`,
`layout_not_accepted`, and what `layout` itself refuses a backup for.  It also
compares the mounts below the target with the layout's fstab: each line with a
`resolves_to`, other than swap, must be a mount there, of that type
[`target`].  `noauto` lines count too, but for those that `load` leaves out
(mondo-unpack.md, "Refusals"), and ext2 to ext4 count as one type.  Else `/boot`'s files could go into the root file system.  At its end
`unpack` lists the open points of the levels `start` and `loss` once more, under
"Check these now:" (mondo-unpack.md, "The report").  Without
the option `unpack` stays as it is.

## What the user sees

Text on stdout, for `ubuefi`, whose medium is at `/mnt/cd`:

```
Backup of ubuntu24-uefi: Ubuntu 24.04.5 LTS, made Tue Dec 22 10:45:58 AM UTC
  2026
Restores of this system from Mondo backups have been tested.
UEFI, GRUB through shim

Disk vda, 16 GiB, GPT
  vda1   763 MiB  EFI System        vfat  /boot/efi
        UUID DF75-11F7
  vda2  15.3 GiB  Linux filesystem  ext4  /
        UUID 29c1c826-d4e3-460d-bc21-c0c1df419ae1

Mondo didn't record everything that is needed to make this machine again.
bko-mondo filled in 2 things itself.  Read them before you erase a disk.

If one of these is wrong, the restored system may not start:
  ext4 on vda2: block size 4096, inode size 256, features has_journal ext_attr
    resize_inode dir_index filetype extent 64bit flex_bg sparse_super
    large_file huge_file dir_nlink extra_isize metadata_csum
      why:       Mondo doesn't record which features a file system had (from
                 /etc/mke2fs.conf)
      if wrong:  the system doesn't start if its GRUB or its kernel can't read
                 one of them; if the blocks of a file system had another size,
                 its numbers of blocks (all, free, kept for root), the groups
                 of blocks and inodes, the first block and the room to grow
                 were others too
  the firmware's entry Ubuntu for EFI/ubuntu/shimx64.efi
      why:       Mondo doesn't record the firmware's boot entries (worked out
                 from EFI/ubuntu/BOOTX64.CSV)
      if wrong:  the firmware may not find the system by itself, or show it by
                 another name

Notes (5):
  vdb: nothing of it is in the backup; left out
  /etc/multipath.conf is there, but no record has a disk on multipath
  not recorded: the partitions' GUIDs and names on vda, which are new, and
    their attributes, of which none is set
  nothing in the backup names a label of vda1, vda2: if there was one, it is
    lost
  not in the backup, so gone after a restore: whatever was in /media, which
    Mondo never saves, and in /mnt/work, which was excluded when the backup was
    made.  Nor is what was in /tmp, /run, /mnt/cdrom and /mnt/floppy

Written to /root/ubuefi.json, as a draft:
bko-holt doesn't load it until it is accepted.  Before that it only says
    not a bko-holt dump (format "bko-mondo-draft", want "bko-holt")

Nothing has been written to a disk.  To go on with these guesses:
    bko-mondo layout --accept /root/ubuefi.json --media /mnt/cd
```

The headings, their order and the sentences above them are those of "Levels".  A
level without a point isn't shown.  No line is over 78 characters, but for the
commands and a path: where a UUID has no room in its row, it has a line of its
own.  An entry with a `--set` has a line more, and the page then says at its
end how such an answer is given:

```
      change it: --set boot.disk=vdb
```
```
To change one, make the layout again, in a new file:
    bko-mondo layout --output NEWFILE --media /mnt/cd --set NAME=VALUE
```

Without Mondo's log many points have the same reason, so it stands above them
once, and at each point only which part of the log would have had the value.

The other end of the page is, for a layout with nothing to accept:

```
Mondo recorded everything that is needed.  There is nothing to accept.
```

and after `--accept`:

```
Accepted, and written to /root/ubuefi.json.  Next, as root, one after the other:
  bko-mondo layout --check /root/ubuefi.json --media /mnt/cd
      looks at the file and the backup once more; writes nothing
  bko-holt load /root/ubuefi.json --map vda=TARGET
      shows what will be done; writes nothing
  bko-holt load /root/ubuefi.json --map vda=TARGET --through mount --commit
      ERASES TARGET, makes the partitions and file systems on it, and mounts
      them at /mnt/bko-target
  bko-mondo unpack --layout /root/ubuefi.json --media /mnt/cd
      writes the files of the backup there
  bko-holt load /root/ubuefi.json --map vda=TARGET --only boot --commit
      makes the initramfs and GRUB's menu there, sees to GRUB on the EFI system
      partition, and enters the system in this machine's firmware
  bko-holt load /root/ubuefi.json --map vda=TARGET --only close --commit
      unmounts it all: then the machine can be started from it
TARGET is the disk to erase, at least 16 GiB.
Name it by its link in /dev/disk/by-id ("ls -l /dev/disk/by-id" shows which
disk each one is), or like /dev/sdb if it has no link there.  If a disk isn't
blank, bko-holt says so and wants --erase with its name too.
```

If the files may not fit, there is a point on the page (`elementary8`, real), and a step
before the first `load`:

```
If one of these is wrong, the restore can stop halfway, with the disks already
erased:
  the files may not fit on / (ext4 on data/root).  It holds 11.4 GiB, of which
    9.7 GiB were in use, and restored they may take about 13.2 GiB
      why:       a file with several names (hard links) comes back as one file
                 for each of Mondo's sets that has a name of it.  There are
                 608 sets, and most hold about 20 MiB each
      if wrong:  `unpack` stops for want of room, with the disks already
                 erased.  Before that, `bko-mondo check --layout FILE` counts
                 how much room the files need: it reads the whole backup,
                 about as long as `unpack`, and writes nothing.  If they don't
                 fit, restore onto a larger disk, with `--fit vda=fill-lv` in
                 each `bko-holt load` command: / gets the new room
```
```
  bko-mondo check --layout /root/elementary8.json --media /mnt/cd
      counts how much room the files need; writes nothing.  It reads the whole
      backup, about as long as unpack.  Go on only if its last line says that
      the files fit.  It ends with exit status 7 if they don't, or may not
```

`--check` of an accepted layout ends with the same, without its own line.  With
a BIOS, `--only boot` "writes GRUB to the start of TARGET".  With two disks
each has its `--map`, and the lines say `each TARGET`.

For `deb` the one open point is `ext_features`, for `rlvm` `xfs_features`.  A
smaller or bigger disk works with `load --fit` (planned, with 1 GiB less and
more, for all three).

Sizes, UUIDs and places that are guesses have a `?` in the table too.  Names
go through `render::plain` and `show`, as everywhere.  A control character is a
`?` there or octal, and one that can't be seen or that turns the direction of
the text is `\u{202e}` or octal.  Progress and errors go
to stderr.

With `--json`, stdout holds one document, `bko-mondo-layout`, with the common
fields of mondo-unpack.md, "The report", and:

| Field | |
|---|---|
| `action` | `make`, `check` or `accept` |
| `file` | the path, or null |
| `written` | true or false |
| `media` | as in the other reports |
| `layout` | the whole layout, with its `mondo` block.  For `check` and `accept` the values are the file's and the block is the one worked out now, so its open points are the ones to show |
| `token` | what `--hash` takes |
| `file_sha256` | of the bytes read or written; null without a file |
| `accepted` | true or false |
| `loadable` | whether the file's own format is `bko-holt`, so that `load` would take it as it is.  True while the exit status is 4 is the warning of "The gate".  False if `--output` wrote nothing |
| `edits` | `[{"path", "made", "file", "in_made", "in_file"}]`; empty for `make`.  The last two tell a value of null from none |

`bko-mondo-error` gets a field `needs`, null or a list of `{"name", "why",
"offer"}`, for `needs_answer`; and `faults`, null or a list of `{"path",
"text"}`, for `layout_bad` and `self_check`.

## Limits

Nothing is sized by a number in the backup without a limit.

| What | Limit |
|---|---|
| a line of the log | 64 KiB; the rest is cut and the line can't be used |
| sections kept | 4 MiB each |
| rows: mountlist, fstab, and each table of the log | 4096 each |
| words: a command line, a menu's command lines, its modules, its UUIDs | 4096 each |
| `Excluding ...` lines | 4096, of 4 KiB |
| disks in fdisk's list | 4096; partitions on one, 256 |
| LVM text | 1 MiB a file, 64 files, 64 levels, 4200 entries in a section, 4096 LVs, 65536 segments |
| loaders on the ESP | 16 MiB together |
| names kept by the filter | 64 Ki names, 16 MiB; more is `not_understood` |
| an answer | 64 of them, 256 bytes each |
| FILE, read or written | 16 MiB |

- All sums of sectors, extents and bytes are `checked_*`.  An overflow is a
  number that isn't understood.
- Nothing from the backup becomes a path that is opened, but for the names in
  the file lists, which only pick a member of a set.
- Nothing from the backup becomes an argument of a program here.  In the
  layout it does, in `load`; so device names, VG and LV names, UUIDs, labels,
  types and mount points are held to their own letters (check 2, 3, 7, 9, 10,
  16), and mount options may not have white space or control characters.
- A mount point with `..`, or one that isn't absolute, isn't understood.
- `EFI/` directory names go into a boot entry: letters, digits, `-`, `_`, `.`
  and space only.

## What moves in holt

Two moves, with no change in what holt does.  Both files have no `use crate::`
but `json`, so that this crate can take them by path, as `json.rs`:

| New file | What | Was in |
|---|---|---|
| `holt/src/lvmtext.rs` | the tokenizer, `parse_config`, `vg_summary`, their tests | `probe/lvm.rs`, which re-exports them |
| `holt/src/fsprofiles.rs` | `XFS_PROFILES`, `EXT4_BASE`, `kernel_version` | `load/reformat.rs`, which uses them from there.  `features_for` stays |

The lints holt has for a parser of on-disk bytes are on its `mod lvmtext` line
in `lib.rs`: inside the file they would hold here too.

The proof is that holt's tests and golden plans pass with no file of theirs
changed.  `sha256` isn't shared: `holt/src/bytes.rs` has tests that need holt's
`testutil`.  `mondo/src/sha256.rs` is written anew, beside `md5.rs`, with the
FIPS 180-4 examples.

## Modules

New code is in `mondo/src/layout/`, in two halves.  `layout/mod.rs` and the
types that `Facts` is made of are shared.

**A: the backup.**  Bytes in, facts out.  Decides nothing.

| File | Part |
|---|---|
| `media.rs` (extended) | fills `log` and `record_files`; `small_files` |
| `layout/gather.rs` | `Backup` from `Media`: which files, which sets, the counts, the limits |
| `layout/logfile.rs`, `layout/names.rs` | the log's sections; the filter |
| `layout/mountlist.rs`, `layout/fdisk.rs`, `layout/parttypes.rs` | |
| `layout/tables.rs` | fstab, crypttab, mdadm.conf, raidtab, mount, df, df -i, swaps, partitions, mdstat, the MBR |
| `layout/conf.rs` | mondorestore.cfg, mke2fs.conf, shell files, command line, `BOOTX64.CSV` |
| `layout/lvm.rs` | the backup file, i-want-my-lvm.  With it holt's `lvmtext.rs`, declared in this file by `#[path]` |
| `layout/grubcfg.rs` | `grub.cfg`, the ESP's, loader entries |
| `layout/facts.rs` | `Facts`: every parser over its part of the `Backup` |

**B: the layout.**  Facts in, a layout out.  Sees no bytes of the backup.

| File | Part |
|---|---|
| `layout/refuse.rs` | `SYSTEMS`, `type_agrees`, every "not in this version" |
| `layout/system.rs` | which system it is where no os-release says it: what other files say, and `--set os=` |
| `layout/signs.rs` | signs of encryption, RAID and ZFS, in every source that can have one |
| `layout/disks.rs`, `layout/nolog.rs` | tables and partitions, with and without a log; disks left out |
| `layout/volumes.rs` | LVM |
| `layout/fs.rs` | contents, features.  With it holt's `fsprofiles.rs`, declared here by `#[path]` |
| `layout/btrfs.rs` | the subvolumes of a btrfs and all that is said of it |
| `layout/flow.rs` | what was at each place during the backup and what is there for the restore, so where a btrfs's files go |
| `layout/mkfs.rs` | how a btrfs, an F2FS and a NILFS2 are made |
| `layout/refs.rs`, `layout/boot.rs` | fstab and references; everything under `boot` |
| `layout/homes.rs` | directories that were encrypted for themselves |
| `layout/left.rs` | what Mondo left out by its path; what it saved of mounted images |
| `layout/room.rs` | the layout's file systems and what they hold; whether the files may not fit; the words for `--fit`.  The count is `room.rs`'s, one directory up |
| `layout/grade.rs`, `tests/matrix.tsv` | how well such a system with such disks is tested; the file it says that by |
| `layout/assemble.rs`, `layout/make.rs` | the JSON with its `mondo` block; the order of it all |
| `layout/verify.rs`, `layout/breaks.rs` | the 18 checks; tests of them by someone else |
| `layout/accept.rs`, `layout/show.rs` | the token, `--check`, `--accept`; the text |
| `layout/run.rs`, `layout/file.rs` | the command from the media to the report; the file read, put in place and replaced |
| `cli.rs`, `render.rs`, `sys.rs`, `unpack.rs` | the command line, the documents, `renameat2`, `unpack --layout` |
| `layout/unknown.rs` | what the machine had and nothing in the backup says: `not_known` |
| `layout/testing.rs`, `layout/whole.rs`, `layout/levels.rs`, `layout/silent.rs`, `layout/chance.rs` | (tests) `Facts` by hand; both halves together; code, level and text; the rule "never silent" |
| `layout/judge.rs`, `tests/model.rs`, `tests/model/` | (tests) a layout against a dump; the records Mondo would have made on the guests that have one: mondo-testing.md, "Tier 1".  `tests/model.rs` is a module of the library's tests, not a program |

### Where they meet

```rust
gather::backup(&Media, &Tools) -> Result<Backup, Refusal>   // A
facts::read(&Backup) -> Facts                               // A
make::make(&Facts, &Answers) -> Result<Value, Stop>         // B, from here on
verify::structure(&Value) -> Vec<Fault>
accept::judge(file: &Value, &Facts) -> Result<Judged, Stop>
accept::compare(file: &Value, made: &Value) -> Vec<Edit>
accept::token(file: &Value, made: &Value, &[Edit]) -> String
show::text(&Value, Option<&Judged>, &mut dyn Write) -> io::Result<()>
```

- **`Found<T>`** is each source in `Facts`: `Here`, `Absent` or `Bad`
  (not understood, or unreadable).  `facts::read` can't fail; B decides what a
  bad source means.  `needed()` makes a refusal of it, `here()` ignores it.
  Nobody writes `Absent` for something that is there and bad.
- What B does with a bad source: "Bad sources".
- `facts::read` makes two choices itself: fstab from the records' copy where the
  sets' is unreadable, with a note, and `/usr/lib/os-release` for
  `/etc/os-release` in the same way, with an open point (`Facts::os_copy`).
- An fdisk block that isn't understood is `Disk::fault`; B refuses with it if
  the disk is in the layout.
- Paths and names have no first slash in `Backup` and `Names`, and one in
  `Facts::esps[].mount`.
- B's tests build `Facts` by hand, and need nothing of A.  A's tests compare
  `Facts` with what the three fixtures hold.
- The command line, for all three forms: `Media::open`, `gather::backup`,
  `facts::read`, then `make` or `judge`.  `unpack --layout` uses `judge` too.
- `make` ends with `verify::structure`; faults are `self_check`.  `judge` runs
  it on the file; faults are `layout_bad`.

## Tests

**Unit**: each parser with its real text and with each refusal; each of the 18
checks with a layout that breaks only that one, twice over by two people; each
row of the "from" tables with its sources there, missing and in disagreement.

**Fixtures** in `mondo/tests/fixtures/layout/{deb,ubuefi,rlvm}`, cut from the
real backups: the records, the log's sections with the RAM disks left in, the
kept names, the small files.  Under 200 KB together, made by `cut.py` beside them, which opens the
sets with bsdtar and shares nothing with the reader.  It reads members packed with
gzip, bzip2, xz, lzma and lzop, the last by the program, and says so where that isn't
installed; `cut.py --self-test` packs one of each and reads it back, and a test runs
that.  Eighteen backups of whole systems, each with a dump, are beside them: the
eleven of stage 2 whose restores were approved, `kali-old-kernel`, by which no row goes, and
the six of stage 3 (`debian13`, `debian13-sv`, `fedora44`, `fedora44-uefi`, `mint22`,
`zorin18`).  Eight more, each with a bko-holt dump of the same boot, are of stage 1 of
mondo-testing.md: backups of `/etc` alone, with the names read in the guest.  (Until 2026-12-25
those of stage 3 were like them; then they were cut anew from the backups that were restored.)
All eighteen and three of these eight are held against
their dumps (`tests/model.rs`), five must be refused with their true reason.  Each directory is a
`Backup` without media (`gather::fixture::load`).  An ignored test compares
them with what the reader makes of the media in `BKO_MONDO_LAYOUT_MEDIA`.

**Golden layouts**: `deb.json`, `ubuefi.json` and `rlvm.json`, in the form that
`--accept` writes, with a fixed date; compared byte
for byte but for `mondo.version`.  Changed only by hand, with the reason in the
commit.  So are `not-mounted.json`, `in-one-not-mounted.json` and `below-one-not-mounted.json`,
of three of the machines with a subvolume mounted by hand in `layout/btrfs.rs`: fstab has a
place there that wasn't mounted, in the third above the one by hand.  bko-holt's test holds that
`load` mounts both.

**The gate**: each path that writes a layout, with and without open points; the
format swapped by hand in both directions, and an edit after the acceptance,
through `--check` and `unpack --layout`; a layout of schema 1; the printed
steps, that no page has `--hash` or a line of over 80 characters, and `load`
only for an accepted one; `--hash` with a terminal.

**Levels** (`layout/levels.rs`): 63 machines, with and without answers, whose
layouts have every code between them.  Each pair of code and text must be in the
table with its level, and each line of the table in some layout.  And each
`--set` that a point offers is given back to `layout`: it is never a wrong
argument, and the point is gone, but for `lvm_layout`, which is about the places
too.  The page of each has no line of over 80 characters.

**Room** (`layout/room.rs`): the real `elementary8` gets the warning, with its numbers,
and the 19 others that fitted don't; the words for `--fit` on a dozen layouts, each made
from one that has them by one change; the size that a new disk has to have; the three
answers of `check --layout`, by the bytes and by the inodes; how many inodes each kind of
file system has; one that is mounted twice.  What `unpack` does about it: mondo-unpack.md, "Tests".

**The matrix** (`layout/grade.rs`): its form; every Linux row of holt's
`SUPPORTED` is in it and nothing else, by reading `holt/src/osrel.rs`; a row
has a grade exactly where `SYSTEMS` has the system; each `proven` row has a
fixture of that guest and system, and its words are those of the fixture's layout; each
backup of a whole system among the fixtures (those with `room`) has such a row; which
systems are proven, by name; and the grade of machines that differ from them in one
thing, with btrfs, F2FS and NILFS2 on systems where they were restored and where they weren't.
What the rows say about
systems without records of Mondo's is tested on modelled ones: mondo-testing.md,
"Tier 1".

**Against the truth** (`layout/whole.rs`): what `sfdisk -d`, `dumpe2fs`,
`xfs_info`, `pvs` and `lvs` said on `ubuefi` and `rlvm` themselves
(`truth.txt`) is written into the test: disk ids, starts, sizes, types, ext
features, inodes, blocks and reserved blocks, XFS's blocks and features, LVM's
ids.  `deb` has no such record.  What isn't recorded can't agree, and isn't
compared: GPT partition GUIDs and names, hash seeds, XFS's sizes of its parts,
the other firmware entries.  And bko-holt's own dumps of the three guests
(`layout/silent.rs`), with their made-up ids put right: each value in which a
layout differs has an open point, or a note that names the partition (labels,
and the names of GPT partitions), or is one of 12 kinds listed with a reason.
What a dump has and a layout never has is listed too, in eight groups with a
reason each, and 27 kinds that a tool makes in its usual way must have the
usual value on these machines: ext's `errors=continue`, XFS's `imax_pct` 25.
Of the 12, five are of another day; two say the same in another way; the rest is
a CD drive, the rescue kernel, the size of small files on the ESP, who wrote
LVM's file, and `first_usable_lba`: 2048 in the layout, 34 on both machines, and on
4096-byte sectors 256 and 6 (`debian13-4kn`).  fdisk doesn't print it, and no partition is
before 1 MiB.  The lists are in
`layout/judge.rs`, which holds the modelled machines against their dumps too; an
entry that no machine needs fails the tests.

**The open points** of the undamaged backups are exactly `ext_features` for
`deb`, `ext_features` and `efi_entry` for `ubuefi`, `xfs_features` for `rlvm`.

**bko-holt's plan**: `holt/tests/mondo_layouts.rs` runs the planner of holt's
golden plans on the three layouts: exit 0, no problem, none of the faults its
golden plans are held to, and the commands compared with `NAME.plan` beside the
layout.  That has the commands for partitions, volumes, file systems, mounts,
initramfs and loader, and the plan's notes, but not the archiver's.
`BKO_HOLT_MONDO_PLANS=bless` writes it anew.  Then onto a disk 1 GiB smaller
(`--fit vda=10`, `--fit-largest 10`) and 1 GiB bigger (`--fit vda=fill`).  Each
of them as a draft is refused, with and without `--commit`, exit 3, and the file
that stands for the disk has the same bytes afterwards.  It is a
test only, nothing in `holt/src` changes for it, and without a `mondo/` beside
`holt/` it does nothing.

**The form of a dump** (`layout/whole.rs`): each value of the three layouts has
the JSON type that bko-holt's own dumps of the same guests have at that place
(`holt/tests/corpus/{debian12,ubuntu24-uefi,rocky10-lvm}`), and no key is there
that a dump doesn't know.  The planner can't see this: what `load` doesn't
find in the form it looks for is simply not there for it.

**Variants**, made from the fixtures in the test: no log; the log's fdisk
section cut off, twice, or in each older form; logical partitions; 4096-byte
sectors (the farm's debian13-4kn: 256+131072, 131328+262144, 393472+1703675);
NVMe names; no `/etc/lvm/backup`; an old one; an LV that no size confirms; a
PV on a whole disk; `LABEL=`, `PARTUUID=` for both tables, `/dev/vda2` and
`auto` in fstab; the same line twice; a swap that wasn't active; two
directories in `EFI/`, with a fallback of each; a BIOS boot partition at sector
34; GRUB in the MBR of a second disk; a data disk without files in the backup,
with and without `vdb.use`; a USB disk with and without `noauto`; a Windows
partition; dracut on Ubuntu; each `--set`.

**LVM for real**: the group made without `/etc/lvm/backup` goes through
`vgcfgrestore` and `vgchange` on a loop device, once, by hand.

**Never silent** (`layout/silent.rs`): what is removed from the three fixtures or damaged in
them, and in fifteen machines made from them (encrypted homes, a data disk that isn't made,
a system without a proof, a backup without labels, an encrypted stick mounted by hand, a
GRUB that may open encrypted disks, a file over GRUB's settings, a share and a second place,
a volume by its link, files where a disk would be, a backup of some directories alone, one
made from a list of files, a btrfs whose default subvolume is `/`, one with subvolumes
mounted by hand, one beside a partition that could be its second half) and two without os-release, with the user's answer, gives a refusal, the
same layout, or an open point for each value that changed: its path is there, and its text
isn't in the undamaged layout and has the new value. mondo-testing.md, "Never silent", has
the rule, its short lists and what can't be noticed.  Taken away, or made unreadable, is
each source alone and each pair of them; damaged is each file with a line removed, doubled,
swapped with the next, cut at up to 150 lengths, and with up to 250 bits flipped; of a
btrfs's lines in the log's mounts each bit of a subvolume's name and ID.  One pair and one
damage in eleven by default, all with `--ignored`.  Twenty more machines, five of them real,
are encrypted, on RAID, ZFS, a btrfs of two disks or a thin pool, or of a system that isn't
taken: with any source or pair of sources gone they stay refused, or the page says what they
were.  The 18 modelled machines that are taken join in: every source of them alone in the
normal test, all the rest with `--ignored`.

**The command**: exit statuses, `--output` on a file, a link and a full file
system, `BKO_HOLT_NO_COMMIT` (exit 4 with `--accept` too: the file is still a
draft), an editor that changes the file while `--accept` asks, a refusal's
code, text and exit status, its way on taken word for word
in a namespace (refused without a mount, a dry run and a small `unpack` with
one), each of the three backups through all three forms, `--accept` on a
terminal (`script`), with a right and a wrong `--hash`; after an edit, a changed answer and a changed open point
the acceptance is void; `file_sha256` when the file is swapped; `unpack
--layout`, also with success: the two tmpfs of that test are called ext4 in a
changed copy of the mount table, since only the machine's root can mount one.

**The real backups**, when `BKO_MONDO_LAYOUT_MEDIA` names the directory: the
layout from the ISOs' content is the golden one.

**On the farm**, before it counts as done: each of the three restored whole
into a VM with a blank disk (`load --through mount`, `unpack`, `--only boot`,
`--only close`), booted, and compared with `src.json` by `fsmeta.py`.
Without the EFI variables of the source, for `ubuefi`.  That is new restore
output, so the first results need the user's approval.

## What was tried

By hand on 2026-12-22, with bko-holt at 8b85a1bb, plan only, on a made-up
system with one empty 16 GiB disk:

| Layout by these rules, from | Result |
|---|---|
| `deb`'s records | no problem but the tools the made-up system lacks.  Places, ids, UUIDs, features and inode counts are the source's |
| `ubuefi`'s | same; `mkfs.fat -F 32 -s 8`, `grub-install --bootloader-id=ubuntu`, `efibootmgr --label Ubuntu --loader \EFI\ubuntu\shimx64.efi`, `LANG=en_US.UTF-8 update-grub` |
| `rlvm`'s | same; `pvcreate --uuid`, `vgcfgrestore` with the source's ids, `grub2-install`, `grub2-mkconfig`; the 6.12 profile for both XFS |
| each, `--fit` and `--fit-largest`, a disk 1 GiB bigger or smaller | no problem; the last file system or group grows or shrinks |

The same day, with the program:

- From the three backups' own media it makes the golden layouts to the byte.
  Against the ones by hand they differ in this: they have the host's name, all
  kernels, `grub_cfg`, `default_grub`, `resume` and `resume_offset` where a
  draft lacked them, sizes and `same_as` for more files of the ESP, and the
  kernels by number.
  `deb`'s name is `deb12`, as in the backup, and its `resume` is the one in
  `conf.d/resume`: the draft had both wrong.  `rlvm`'s root is mounted from
  `/dev/mapper/...`, as `mount` says, and not from `/dev/dm-0`.
- `deb`'s has every place, id, type, UUID, feature and count of the layout by
  hand that a disk was made from and booted in the trial (mondo-options.md,
  "The trial by hand"), and more besides: `mounts`, `initramfs`, `grub.dir` and
  the like.
- Another backup of `deb`'s machine, bzip2 on 6 media, gives `deb`'s layout but
  for `free_blocks`.  Two of some directories alone are `partial_backup`:
  `starbz`, and `lzo`, which has only the link of `/etc/os-release` (there with a
  stand-in for lzop, which isn't installed here; without one it is refused for
  that).  It takes 0.2 to 0.6 s, `rlvm` 1.7.
- `ubuefi` and `rlvm` agree with all that their `truth.txt` has of what is
  recorded.  What differs: the first usable sector (34 there, 2048 here: "Disks
  and partitions"), `needs_recovery` (set while a file system is mounted), and
  free blocks, which are those of the backup's time.
- Against bko-holt's own dumps of the same guests (the corpus) no place, size,
  type, count, block size or lasting feature differs.  What does: ids and
  names, which the corpus has replaced; the kernels, Rocky's version and free
  blocks, since the guests were updated between; the number of the EFI entry
  and the firmware's others, of which we have none; `sr0`, which a dump resolves;
  mount options that the corpus has cut.  It found one fault, now fixed:
  `dm_devices[].mounted_at` is a list there, and was a string here.
- The plans of the three and of those dumps have the same commands, but for
  what isn't recorded: GPT's partition GUIDs and first and last sector, the
  protective MBR's active flag, hash seeds, ext's descriptor and resize
  numbers, XFS's group, log and inode sizes, FAT's sectors, FATs and media
  byte.  mkfs decides those.
- Each of the four whole backups went through `layout --output`, `--check`
  (4), `--accept --hash` (0) and `--check` (0); another backup's layout is
  `layout_other_backup`.  With the accepted ones `unpack --layout` restored
  `deb` and `rlvm` whole into tmpfs, in a mount table that was changed to call
  those ext4 and XFS; `ubuefi` as `--dry-run`.
- The 129 different layouts that the unit tests make (no log, 4096-byte
  sectors, logical partitions, two disks, groups on two PVs, groups made up,
  UEFI on MBR and so on) are all planned by `bko-holt load`, onto a disk of the
  same size and with `--fit-largest 10`, with exit 0 and none of the faults its
  golden plans are held to (`bs2_plan.rs`, `BS2_PLAN_JOBS`).
- mke2fs, tune2fs, mkfs.xfs, mkfs.fat and mkswap (Debian 13's) were run on files
  for the limits of checks 8 and 9.
- Damage: 1 run in 11 in the usual tests, and all of them once.  It found four
  faults, now fixed: a wrongly spelled `/dev/disk/By-uuid/`, a `/boot` whose
  line in fstab `mount` can't read, a swap no line uses, and a group's name
  that is wrong in `i-want-my-lvm`.

Two dumps of real systems, Ubuntu 24.04 and Rocky 10, cut down to the fields
above gave the full dumps' plans but for: GPT GUIDs and names, XFS's and ext's
geometry, the active flag in the protective MBR that Anaconda sets, and the
atime remount, for which `storage.mounts` was added.

### Restored for real

2026-12-22, `ubuefi` and `rlvm`, each from its medium alone onto a blank 16 GiB
disk in a virtual machine (x86-64), as real root: `ubuefi` in Ubuntu 26.04's
rescue system with UEFI, `rlvm` in Debian 13's with BIOS.  The steps are the ones
of the README: `layout --output` (4), `--check --json`, `--accept --hash`,
`--check` (0), `bko-holt load --through mount`, `unpack --layout`, `load --only
boot`, `load --only close`.  Each step ended as it should: `unpack` with 4 for
the file with a newline in its name, all after the acceptance but that with 0.
(For `rlvm` its report named damage that wasn't there, now fixed:
mondo-unpack.md, "Two more systems".)

- Both booted alone: systemd `running`, no failed units.
- `ubuefi` with Secure Boot on, through the EFI entry, which is one of the
  guesses (`efi_entry`).
- `rlvm` with SELinux enforcing, no denial in the journal, `vgck` content with
  the group.
- The files agree with the sources' records: mondo-unpack.md, "Two more
  systems".
- One fault in the texts: they said to give `--map` a serial number, which
  bko-holt refuses.

The same evening all three were done again with the final code, in the same way,
`deb` (Debian 12, BIOS, MBR, ext4) for the first time from the program's layout,
in Debian 13's rescue system.  Each step ended as before, no report named damage,
and all three booted alone: systemd `running`, no failed units.
`dpkg --verify` was clean on `deb` and `ubuefi`; on `rlvm` file digests weren't
checked that way.  `ubuefi`'s and `rlvm`'s
trees are the ones of the first time in every path, content, owner, mode, time,
link and attribute, outside `/dev`; `deb` agrees with its source's record like
the others (mondo-unpack.md).

What `load` let pass without a word, in `ubuefi`'s layout: two partitions at
the same start; an empty feature list; no UUID; no `efi`.  `/boot/efi` without
`resolves_to` got a note.

## Open points

For the user:

1. **Which systems.**  Settled, 2026-12-22: all 19 rows of `SYSTEMS` stay,
   proven or not.  The user also wants a Mondo restore to bend where the backup
   says less than bko-holt needs, with educated guesses and a plain warning of
   what each can lead to, and tests with Mondo's archives of every Linux system
   bko-holt supports.  Old systems that bko-holt doesn't know (Debian 11,
   CentOS 7) can have their files unpacked, but not the machine made again.
   How this is built and tested: mondo-testing.md.
2. **Acceptance every time.**  Every backup so far ends with open points, so
   every unattended Mondo restore needs one `--accept` before.  That follows
   from the rule as settled.  If it proves a burden, `ext_features` and
   `xfs_features` could count as proven for systems restored on the farm
   (mondo-testing.md, decision 3).
3. **Data disks without files in the backup** are left out unless the user
   says `vdb.use=yes`.  The other way round, they would be erased and come back
   empty.
4. **The active flag of the protective MBR.**  Some old firmware wants it.  It
   is lost, with a note.  It could be set always on BIOS and GPT, as one more
   guess; GRUB needs none.
5. **The front end's part** ("An unattended restore"): a private copy of the
   layout, and a `--map` for every disk by its link in `/dev/disk/by-id`, also
   with one disk only.
6. **The three restores** ("Restored for real"): their output was approved by
   the user on 2026-12-22.  That of the eleven of stage 2 was on 2026-12-24, and that of the
   six of stage 3 on 2026-12-25.

7. **What stage 3 chose** (2026-12-24; "btrfs", "F2FS and NILFS2").  Each is the safest way
   that was seen, for the user to change:
   - records that contradict each other about a subvolume or its ID are refused, not
     decided;
   - if the log shows another subvolume at a place than fstab has, the files go by fstab,
     also where they are then mixed with that one's own;
   - of two subvolumes on one line of fstab the last counts, as for the kernel;
   - `unpack` refuses a target where a btrfs shows another subvolume than the layout has;
   - what was mounted by hand is mounted for the restore only if it is a btrfs subvolume, and
     only where `load` does that; its files from a second place become plain files;
   - a snapshot at Snapper's place that somebody had mounted by hand comes back in directories,
     since bko-holt makes one there only from a restic repository;
   - a subvolume with a comma in its name that was mounted by hand is refused;
   - one loader's entry that names no subvolume decides the default one, whatever the others
     have;
   - an empty block for GRUB is written where `grubenv` asks for one;
   - a swap file on btrfs comes back without `chattr +C`, and can't be used until it is made
     anew.

For later: LUKS, md, thin volumes and a btrfs on several devices; a file system on a whole disk;
systemd-boot; what only 3.3's log and records have (its list of the subvolumes; one backup by it
was restored without: mondo-testing.md, "Older systems and Mondo 3.3"); Mondo's
own `-x` images.

Not proven: btrfs, F2FS and NILFS2 in any other place than the six restores had them ("How
well it is tested"); every row for a missing log, the older fdisk forms (their texts in
the tests are written by hand, not by those versions), the names
libfdisk 2.26 to 2.37 prints, `mdstat` with an array other than RAID 10, a raidtab,
a CSV with a mark, `i-want-my-lvm` with its `lvcreate` lines, and the restore with
`mke2fs.conf`s that have `orphan_file` rest on source or on knowledge of the tools,
not on a backup.  A layout with more disks than one hasn't been restored for real, nor
one onto a smaller disk.  UEFI with FAT and LVM together, and a larger disk, were
restored once: `elementary8`, on a disk 4 GiB larger.  Real hardware hasn't been tried.
