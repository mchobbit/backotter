# Mondo Rescue's options in bko-rescue

Status: draft for discussion.  Of all this only `bko-mondo` is built, the
program that reads Mondo's own backups ("Order of work").  The rest proposes a
command-line mode for bko-rescue that takes a subset of the options of Mondo
Rescue's `mondoarchive` and `mondorestore`, so that someone used to Mondo can
back up and restore with BackOtter without learning a new command line
first.  It also proposes restoring the backups Mondo itself made ("Restoring a
Mondo backup", added 2026-12-22).  Open questions are at the end.

## Goal

Mondo Rescue (`mondoarchive`, `mondorestore`, `mindi`) has backed up and
rebuilt Linux machines for a long time, and its users have scripts and
habits built on its options.  BackOtter does the same job with a different
design: a rescue image instead of a boot disk built from the host, bko-holt's
layout record instead of a mountlist, a restic repository instead of ISO or
tape sets.  This doc makes the move easier: where it is sensible, bko-rescue
accepts Mondo's flags with Mondo's meaning, and says plainly what it does with
the rest.

Non-goals:

- Writing anything Mondo can read.  Reading is one way: BackOtter restores a
  Mondo backup and never adds to one.
- Any shared code with Mondo, any Mondo branding, or any change to Mondo.
  BackOtter states compatibility with its options and nothing more.
- Optical media, tape, OBDR and PXE boot (see "Refused"), for backups and
  for reading Mondo's.
- Changing bko-rescue's screens.  With no Mondo option given, bko-rescue
  runs as it does today.

## Where it runs

bko-rescue runs on the booted rescue stick.  `mondoarchive` runs on the live
system it backs up; bko-rescue backs up the machine's internal disks while
that system is not running, as `bko-stick-backup` does
(docs/design/stick-backup.md).  So:

- A path in `-E` or `-I` is a path as the installed system sees it (`/home`,
  `/var/cache`), found on its read-only mounts, as stick-backup.md's
  "Leaving a folder out" does today.
- The backup is consistent without snapshots or quiescing, and nothing
  needs installing on the machine.
- Backing up a running system with these options (bko-rescue run from the
  mounted image, the user's earlier idea) is open question 1.

## The two modes

bko-rescue chooses its mode from its arguments:

- None of `-O`, `-V`, `-Z` (and none of the Mondo media options): the
  screens, as today.
- `-O` and/or `-V`: a backup and/or a verify, from the command line, the way
  `mondoarchive -O`, `-V` or `-OV` works.
- `-Z MODE`: a restore, the way `mondorestore -Z MODE` works (see "Restore").

`-O`/`-V` together with `-Z` is refused, as Mondo refuses `-Z` outside restore
mode.

Every command-line run first prints the long-option form of what it is about
to do, for example:

```
mondo options: -OVi -d /mnt/nas/backups -E "/var/cache|/tmp"
bko-rescue:    bko-rescue backup --to /mnt/nas/backups --exclude /var/cache \
                 --exclude /tmp --verify
```

The long form is the documented interface and the one tests use.  The Mondo
form is an accepted alias set, so old habits work and each run shows the new
spelling.

### Parsing

- Short options are parsed as getopt does them, with clustering (`-OVi`) and
  an argument either attached (`-dDIR`) or next (`-d DIR`), from the option
  string `mondoarchive` uses:
  `0123456789A:B:C:DE:FGHI:J:K:LM:NOP:QRS:T:UVWYb:c:d:ef:gik:l:mn:op:rs:tuw:x:z`.
  bko-rescue has no dependencies, so this is its own small parser.
- bko-rescue's own options are all long (`--dry-run`, `--repo`, ...), so the
  two sets don't collide.
- Lists in `-E` and `-I` are split on `|`, as Mondo's parser splits both.
  Splitting on spaces too, for old scripts, is open question 4.
- Unknown short options are refused with the usage text, as getopt would.

## Backup options

### Kept, with Mondo's meaning

| Option | Mondo | bko-rescue |
|---|---|---|
| `-O` | back up | back up: `bko-holt dump` and `rustic-bko backup`, as bko-stick-backup does |
| `-V` | verify the backup | `rustic-bko check --read-data` on the new snapshot, then the read-back bko-stick-backup does |
| `-d DIR` | destination directory (with `-i` or `-n`) or device (with `-U`) | the same; see "Destinations" |
| `-E "A\|B"` | leave paths out | `--exclude` for each |
| `-I "A\|B"` | back up only these paths | `--include` for each (new in bko-rescue; open question 5) |
| `-J FILE` | a file listing what to back up | the same as `-I`, from the file; refused with `-I`, as Mondo refuses it |
| `-K N` | log level | bko-rescue's log level |
| `-F` | fail at the first question instead of asking | no prompts: the password must come from `--password-file`, and anything that would ask is a failure |
| `-D` | differential backup | accepted; every BackOtter backup after the first is incremental already |
| `-z` | keep extended attributes and ACLs | accepted; BackOtter always keeps them, with SELinux labels, owners, modes and hard links |
| `-N` | leave network filesystems out | accepted; an offline backup of the internal disks has none |
| `-Q` | print the boot loader and exit | print the boot setup bko-holt's dump finds, and exit |

### Media

Mondo needs exactly one media option.  bko-rescue keeps that rule for the
three it can serve:

| Option | Mondo | bko-rescue |
|---|---|---|
| `-i` | ISO images written into `-d DIR` | a BackOtter store in `-d DIR` (backup-store.md's layout: `DIR/backotter/machines/<id>/repo`) |
| `-n [PROTO://][USER@]HOST:/PATH` | network share (`nfs`, `smbfs`, `sshfs`), mounted if it isn't, ISO images in it (or in `-d` under it) | mount it the same way, a BackOtter store in it (or in `-d` under it) |
| `-U -d DEV` | bootable USB stick with the data on it | the booted BackOtter stick's own data partition, as bko-stick-backup does; `DEV` must be that stick (open question 3) |

### Accepted, with no effect

Each prints one line saying it is ignored and why.

| Option | Mondo | Why ignored |
|---|---|---|
| `-s SIZE` | media size | no media to split |
| `-0` ... `-9` | compression level | rustic-bko chooses |
| `-L`, `-G`, `-Y` | lzo, gzip, lzma | rustic-bko chooses |
| `-R` | star instead of afio | not an afio/star archive |
| `-M KB` | largest file not sliced | no slicing |
| `-k PATH` | kernel for the boot disk | the stick boots its own kernel |
| `-l GRUB\|LILO\|RAW`, `-f DEV` | boot loader and boot device | bko-holt finds them; a disagreement is printed as a warning (open question 6) |
| `-S DIR`, `-T DIR` | scratch and temp directories | bko-rescue works in RAM on the stick |
| `-p PREFIX` | ISO file name prefix | no ISO files; could become a snapshot tag (open question 7) |
| `-g` | Mondo's full-screen interface | bko-rescue's screens are a separate mode |
| `-e`, `-m` | don't eject; manual tray | no tray |

### Refused

Each stops with a message that says what to use instead.

| Option | Mondo | Message points to |
|---|---|---|
| `-t`, `-o`, `-b SIZE` | tape, OBDR, tape block size | `-i` on a disk or `-n` on a share |
| `-u` | generic streaming device | the same |
| `-c SPEED`, `-w DEV`, `-r` | CD-R, CD-RW, DVD | `-i` (then copy the store wherever you like) |
| `-C`, `-W` | in the option string; this source acts on neither | the same |
| `-A CMD`, `-B CMD` | commands run after and before each ISO | none (no ISOs) |
| `-x DEVS` | ntfsclone images of partitions | none yet (open question 8) |
| `-H` | boot media that restores without asking | open question 9 |
| `-P FILE` | tarball unpacked after a restore | none yet |

## Destinations

- `-i -d DIR`: on the stick, `DIR` is a path the user has mounted, or
  `DEVICE:PATH` (`/dev/sdb1:/backups`) for bko-rescue to mount through
  `bko-store` (open question 2).  The store goes in `DIR/backotter/`.  A
  `DIR` on one of the disks being backed up is refused.
- `-n`: the image must carry the clients for the three protocols Mondo knows
  (`mount.nfs`, `mount.cifs`, `sshfs`).  The next Linux image has `mount.nfs`
  and `mount.cifs` (rescue-tui.md, "More tools"), but no `sshfs`.  bko-rescue
  unmounts at the end only what it mounted.
- `-U`: see open question 3.

The repository password is asked for on the terminal (twice for a new
repository), as bko-stick-backup asks, or read from `--password-file`.
Mondo has no encryption, so no Mondo option covers it.

## Restore

`mondorestore` takes the same media options to find the backup, and `-Z`
for what to do.  bko-rescue reads the media options the same way (`-i -d
DIR`, `-n`, `-U`), or, with none, runs `bko-store scan` as Type a location
does.  It then maps `-Z`:

| `-Z` | Mondo | bko-rescue |
|---|---|---|
| `interactive` (and any unknown value, as in Mondo) | step through the restore | the screens, from Which machine? on, with the backup already found |
| `nuke` | rebuild the disks and restore everything without asking | `bko-holt load`, all stages; see below |
| `isonuke` | `nuke` from ISO media | the same as `nuke` |
| `compare` | compare the backup with the disks | a read-only compare of the snapshot against the installed system (new; open question 10) |
| `mbr` | reinstall the boot loader only | `load`'s `open`, `mount`, `boot` and `close` stages, each with `--only` (open question 11) |
| `iso` | restore the files into the existing filesystems | files only, into the disks as they are (new; open question 12) |

`nuke` erases disks.  bko-rescue's screens make the user type the disks'
serials on Review (rescue-screens.md).  On the command line, `-Z nuke`
prints the same plan and asks for the same typed serials unless both `-F`
and a new `--yes-erase SERIAL...` naming every disk are given.  No Mondo
option skips that check.

## Restoring a Mondo backup

The aim: someone with an old set of Mondo ISOs, a share or a USB stick boots
the BackOtter stick, points it at them, and gets the machine back.  They need
no Mondo install and no Mondo boot disk.

What follows about Mondo's formats was read from its source (3.2.2 and a
snapshot of the 3.3 branch) and checked first against one real backup, a Debian
12 guest's ("The trial by hand", below), then against five more: three of that
guest in other formats, one of Ubuntu 24.04 and one of Rocky Linux 10
(mondo-unpack.md, "Results").  All are 3.2.2's.  What none of them had is still
from the source alone: tape and the 3.3 branch, for example.  Of btrfs, F2FS, NILFS2 and md
there are real records since (mondo-testing.md), but no restore.

### How it fits bko-holt

`load` already allows for files that something else restores: `--through
mount`, restore into the target tree, `--only boot`, `--only close`
(layload.md, holt/README.md).  A Mondo restore is that path with two new
parts, both in one new program (working name `bko-mondo`):

1. `bko-mondo layout` reads Mondo's records and writes a layout JSON in the
   dump schema `load` reads.
2. `bko-holt load --through mount`, as for any layout.
3. `bko-mondo unpack` restores the files into the mounted tree.
4. `bko-holt load --only boot`, then `--only close`.

bko-rescue runs the four and shows them as one restore.  bko-holt learns
nothing about Mondo: it gets an ordinary layout and an already filled tree.
`load --archiver` isn't used, since it expects a repository and refuses an
archiver that isn't BackOtter's.

### What a Mondo backup holds

ISO files are named `PREFIX-1.iso`, `PREFIX-2.iso` and so on.  Each medium
has:

| Path | What it is |
|---|---|
| `archives/THIS-CD-NUMBER` | the medium's number |
| `archives/SERIAL-STRING` | the set's identity, the same on every medium |
| `archives/NOT-THE-LAST` | present on every medium but the last |
| `archives/N.afio.SUFFIX` or `N.star.SUFFIX` | file set N |
| `archives/slice-NNNNNNN.NNNNN.dat[.SUFFIX]` | a slice of a big file (over 64 MB of blocks unless `-M` said otherwise) |
| `archives/xattr_list.N.gz`, `acl_list.N.gz` | `getfattr` and `getfacl` output for set N; `.big.gz` for the big files |
| `images/all.tar.gz` | on the first medium: Mondo's records, below |

In `all.tar.gz`, under `tmp/`:

- `mountlist.txt`: device, mount point, format, size in KiB, label or UUID.
- `mondorestore.cfg`: compression, afio or star, BIOS or UEFI, boot loader
  name and device, number of file sets, whether the backup is differential.
- `i-want-my-lvm`: LVM as the commands that would make it.
- `create-btrfs-subvol`, `mount-btrfs-subvol`: btrfs subvolumes, again as
  commands.  Only 3.3 writes them.  3.2.2 has nothing about subvolumes (source and real).
- `filelist.full.gz`, `biggielist.txt`: every file, and the big ones.

md RAID is recorded only as an old-style `etc/raidtab`, which Mondo makes from
`/proc/mdstat` when the machine has none.

`BOOTLOADER.MBR` (446 bytes) is at the archive's top on a BIOS machine.  Its
bytes 440-443 are the MBR disk signature.

`archives/0.mondoarchive.log` (gzipped) is Mondo's log up to that point.  Its
name has a 0 on every medium, and the last medium's is the fullest, so that is
the one to read.  In the trial
it held `fdisk -l` (each partition's start, size, type and boot flag, and the
disk's size and signature) and `df -i` (each filesystem's inode count).

`bko-store scan` would recognise a set by `archives/THIS-CD-NUMBER` with
`images/all.tar.gz`.  Before anything is erased, bko-rescue checks that the
media run from 1 to the last without a gap and share one `SERIAL-STRING`.

### The layout: the hard part

bko-holt's dump describes disks from their own tables and superblocks.
Mondo's records leave most of that out.  Its log fills in much of the rest
when it is there and parses; it is text meant for people, so its values are
checked against `mountlist.txt` and `BOOTLOADER.MBR`, and shown as coming from
the log.  Without it, `bko-mondo layout` infers:

| Missing from Mondo's records | What to do |
|---|---|
| each disk's size, model and serial | the user picks the target disks, as today |
| GPT or MBR | GPT for UEFI; for BIOS, ask, offering GPT |
| partition start, type and flags | new, aligned partitions; types from format and mount point |
| partitions nothing mounts (BIOS boot, MSR, vendor recovery) | make the BIOS boot partition when GRUB needs one; say the rest aren't in the backup |
| filesystem features and options | a full list, from the restored system's own files or a table, each a guess the user accepts.  The rescue system's defaults can't be used: `load` turns off every feature the layout doesn't list |
| what the restored system boots with | read from the backup's own files, below |

The machine's own files fill many of the gaps.  Before writing the layout,
`bko-mondo layout` unpacks a few to RAM: `/etc/fstab`, `/etc/crypttab`,
`/etc/os-release`, `/etc/mdadm*`, `/etc/lvm/backup/` and GRUB's
configuration.  `/etc/lvm/backup/` in particular is LVM's own full record and
is preferred to `i-want-my-lvm`.

Neither that file nor the two btrfs scripts is ever run.  They are parsed,
and a line that isn't understood stops the restore with that line shown.
(The btrfs scripts aren't read yet: `layout` knows no backup of 3.3's, and takes subvolumes
from fstab, the log and the loader.  mondo-layout.md, "btrfs".)

UUIDs and labels are put back wherever Mondo recorded them, so fstab and the
boot loader still match.

Because the layout is inferred, bko-rescue shows it before Review, with each
guessed value marked, and the user accepts or edits it.  `-Z nuke` on a Mondo
backup therefore needs a layout the user has already accepted (`--layout
FILE`), even with `-F` and `--yes-erase`.

### Unpacking the files

- **star sets** are POSIX tar with star's own headers for xattrs and ACLs,
  packed with bzip2 whatever their suffix says.
- **afio sets** are a cpio variant, with each file compressed on its own.
  afio 2.5.2 and later rewrites every symlink whose target is absolute or has
  `..` (`/nonexistent` becomes `Xnonexistent`) unless it gets
  `-8 allowinsecuresymlinks`, and then exits 1.  With the switch the links
  are right, so containment inside the target tree is up to `bko-mondo`.
  `bko-mondo` has its own readers for afio and star (open question 17).
- **Big files** start with slice 0, a C struct written straight from memory:
  name (512 bytes), MD5 (64), a `struct stat`, an NTFS flag.  Its size
  depends on the machine that made the backup: 736 bytes on x86-64 (and
  ia64, which is refused), 680 on
  32-bit x86 with large-file support and 720 on arm64 (x86-64 seen in the
  trial, arm64 compiled, 32-bit x86 worked out by hand).  The reader goes by the size and
  refuses one it doesn't know.  The data slices follow, each compressed or
  not, up to an empty one.  The MD5 is checked.
- **Partition images** (`-x`) are big files whose name starts with `/dev/`,
  NTFS ones made by ntfsclone.  Mondo writes them back to that same device
  name.  `bko-mondo` never does, because names change between machines: the
  first version lists them and leaves them out (open question 8).
- **xattr and ACL lists** are applied after the files.  The ACL lists carry
  owner and group by name, and `setfacl --restore` sets both, so run from the
  rescue system it gives files the rescue system's IDs.  Names must be looked
  up in the restored system's own `/etc/passwd` and `/etc/group`.  The xattr
  lists alone bring the ACLs back (`system.posix_acl_*`), with numeric IDs.
- **Directory times** go on last: writing a big file, or a later file set,
  changes them.

A backup may be damaged or hostile, so `unpack` never writes outside the
target tree: no absolute path, no `..`, no following a symlink out of it.

Any file it can't read, or whose metadata it can't set, is listed at the end,
and the restore is then reported as incomplete, not as a pass.

### What can't come back

Restore fidelity comes first in BackOtter, but a restore can't return what
the backup never held.  bko-rescue says before the start which of these
apply:

- An afio backup made without `-z` has no xattrs and no ACLs, so no SELinux
  labels and no file capabilities (`ping` and others may need them).  A
  system that enforces SELinux needs a relabel at first boot.
- In the 3.3 snapshot, `-z` on the command line doesn't record ACLs: the code
  that should turn the ACL list on sets the xattr variable instead
  (`libmondo-cli.c:524`).  3.2.2 is right.  The xattr list should still hold
  them as `system.posix_acl_*`, as 3.2.2's did in the trial; a 3.3 backup
  hasn't been read.
- afio's times are whole seconds (big files keep nanoseconds).  Mostly nobody sees that.
  One case was seen: fontconfig keeps the exact time of each font directory in its
  cache, and makes the cache of a directory anew whose time had a fraction.  On `mx25`
  that was 1 of 31, and it is made while bko-holt gets the system ready to start, as
  after any change to the fonts.
- Hard links whose names fall in different file sets come back as separate
  files: 9 of 11 linked names in the trial, `perl` and `bzip2` among them.
  `bko-mondo` could not tell them from ordinary copies with certainty.
- Holes in files of up to 64 MiB, but for what star saved as sparse.  Larger files get
  theirs back, though one that was on ext4 not always one of a few KiB (mondo-unpack.md,
  "Holes").  The contents are the same; the file takes the room of a full one.
- Inode flags such as immutable, and btrfs's `chattr +C`.  A swap file on btrfs needs that
  one, and has to be made anew.
- What only btrfs has: that a directory was a subvolume or a snapshot, if nothing mounted it;
  what lay beside the subvolumes in a top level that nothing mounted;
  that one was read-only; which one was the default; quotas; data that files shared.  A
  snapshot below `/` comes back as one more copy, a subvolume that no directory leads to not
  at all (real, `debian13-sv`).  The setting for compression does come back, with the mount
  options, and with the property `btrfs.compression`, which is an attribute (real).  Which
  files are packed doesn't: the kernel that writes them decides that for each file anew
  (mondo-testing.md, "Stage 3: what came out").
- The UUID that a btrfs's device has of its own: it is new.  The file system's UUID, which
  fstab and GRUB go by, is the old one.
- NILFS2's checkpoints and snapshots.  It has no attributes and no ACLs, so there are none to
  lose.
- What a swap file held.  It comes back as Mondo read it, and the system wrote on into it
  without changing its time, so it can differ from the source's at the same time and
  length (`neon24`, `/swapfile`).  Nothing reads it again: swap starts empty.
- What was in `/media`, `/tmp`, `/run` and Mondo's other fixed paths, and in the paths that
  the user excluded: Mondo never saves them.  `bko-mondo layout` names them
  (mondo-layout.md, "Paths that Mondo leaves out").
- A file whose name has a newline: Mondo's file list is one name per line, so
  the file is never backed up.
- Mondo's layout code handles neither LUKS nor ZFS.  The first version refuses
  such a backup with a message (open question 14).
- Files that changed while Mondo ran are as Mondo caught them.  What was deleted after Mondo
  had made its list, by a clean-up of the system's own for example, is there again.

The judge has to know this too.  Such a restore is compared with what the
backup holds, not with the source machine, and is never counted as a
BackOtter round trip (open question 13).

### The trial by hand

2026-12-22, on a throwaway copy of the farm's debian12 guest (BIOS, MBR, ext4
`/` and `/boot`, swap) with some awkward files added.  Mondo 3.2.2 and Mindi
3.0.2, built from source, made one 882 MB ISO with `-O -i -N -z -G -3`.  The
layout was written by hand from the ISO alone.  bko-holt 0.2.6 took it as it
was, partitioned a blank disk of the same size, and after the unpacking its
boot and close stages passed.

**The restored system booted**, with systemd `running`, no failed units and a
clean `dpkg --verify`.

Compared with the source by fsmeta.py (42,390 paths there):

- Xattrs, ACLs and capabilities: no differences.
- Contents: 7 files, all expected (two initramfs images the boot stage
  rebuilt, logs, the DHCP lease, the random seed).
- Missing: 16 paths, one of them the file with a newline in its name.  The
  others are mount points, things in `/tmp` and Mondo's own working files.
- Wrong owner or group: 6 paths outside `/dev`, from `setfacl --restore` run
  in the rescuer, `dbus-daemon-launch-helper` among them.  The system booted
  all the same, so a boot test alone wouldn't have shown it.  Running
  `setfacl` in a chroot of the restored system put all six right.
- Lost: what "What can't come back" lists, and symlinks' own times.
- Directory times: not put back by the trial's script.
- `/dev`'s contents were in the backup too, and were unpacked.

The first unpacking had every such symlink wrong (afio's rewriting, above) and
was done again on a new filesystem.  Mondo 3.2.2's own `mondorestore` doesn't
pass that afio switch either, and the 3.3 snapshot's does; so 3.2.2 with a
current afio should have the same fault (read from the source, not run).

Workarounds the trial needed, none of which changes the format:

- mondoarchive wants a `cdrecord` even for ISO files (Debian: wodim).
- Debian 12's `cp` (coreutils 9.1) fails on `cp --parents` with an absolute
  path outside `/`, which stops mondoarchive 3.2.2: a wrapper that runs it
  from `/`.
- Mindi's `mr-parted2fdisk` needs Mondo's Perl modules, not in the source
  used: replaced by a call to `fdisk`, so the `fdisk -l` in the log should be
  checked against a backup made with the real one.
- Mindi's own BusyBox isn't in that source: Debian's `busybox-static`.  The
  ISO's own boot wasn't tried.

Not covered by this trial: UEFI, GPT, LVM, star, bzip2, lzop, several media,
SELinux, lzma, btrfs and other distributions, which have been tried since (mondo-unpack.md,
"Results"; mondo-testing.md, "Stage 2" and "Stage 3"); md and older versions of Mondo, which
haven't.

### First version

Linux, BIOS and UEFI; ext2/3/4, XFS, FAT and swap, on plain partitions or
LVM; full backups on ISO files, a network share or a Mondo USB stick; afio
and star; every compressor Mondo offers.  Since 2026-12-24 `layout` also takes btrfs on one
device, F2FS and NILFS2 (restored in VMs, the output approved by the user on 2026-12-25).
md RAID comes next.

Refused with a message: tape, differential backups (they need the full one
first), LUKS, ZFS and other operating systems.  A CD or DVD set can be read
once its discs are copied to ISO files.

## Testing

- Unit tests for the parser: clustering, attached and separate arguments,
  `|` lists, every option in each table above landing in its class, and
  `-O`/`-Z` refused together.
- Golden tests of the printed long form for a set of real-world Mondo
  command lines (`-Oi -d DIR`, `-OVi -d DIR -E ...`, `-On nfs://... -d SUB`,
  `-OU -d /dev/sdX -s 32g`), with bko-rescue's existing pty harness.
- A farm cell per kept or media option: back up with the Mondo form, restore
  with bko-rescue, judge the result as BackOtter's other round trips are
  judged.  Refused options: a self-test that each fails with its message.
- Mondo backups: small fixtures for each format (afio and star, each
  compressor, a sliced file, slice 0 from each architecture, a missing
  medium, a path that tries to leave the tree), and parser tests over the
  mountlists and LVM scripts of real backups.
- Mondo backups on the farm: back a guest up with real Mondo, restore it with
  bko-rescue, boot it, and compare it with the backup's contents.  At least
  one cell each for BIOS and UEFI, and for plain partitions and LVM.  The plan
  for every Linux system bko-holt supports is mondo-testing.md.
- `t2 self-test` stays green.

## Order of work

1. The parser and the printed long form, with the tables as data, and the
   unit and golden tests.  No backup or restore behind it yet: `--dry-run`
   prints what it would run.
2. `-O`/`-V` with `-U` (the booted stick), reusing bko-stick-backup's steps.
3. `-i -d` and `-n`.
4. `-Z interactive` and `-Z nuke`.
5. `-Z compare`, `mbr`, `iso`, as their open questions are settled.

Restoring Mondo backups is separate and needs none of the steps above:

1. Done, 2026-12-22: a trial by hand, before any code.  It booted ("The
   trial by hand", above).
2. Done, 2026-12-22: `bko-mondo unpack` and `check` (`mondo/`, design and
   results in mondo-unpack.md).  Four real backups restored, one booted.
3. Built, 2026-12-22: `bko-mondo layout`, for plain partitions and LVM (design
   and results in mondo-layout.md).  Three real backups restored onto blank
   disks with it, and all three booted.
4. `bko-store scan` and bko-rescue's screens.  Before them, one guided command for the text
   console: proposed, 2026-12-27 (mondo-guided.md).
   `bko-mondo`, `bzip2` and `lzop` go into the Linux rescue image (2026-12-27; built into the
   next full build of it; mondo-unpack.md, "In the rescue image").
5. btrfs (built, and restored in VMs), encrypted disks, then md RAID, in the stages of
   mondo-testing.md.

## Open questions

1. Live mode.  Should bko-rescue (or a sibling) also run on the live system,
   from the mounted image, as `mondoarchive` does?  It would need a
   consistent copy (filesystem snapshots, or accepting a fuzzy backup) and
   the static binaries on a mount that allows exec.  Recommendation: not in
   the first version; the offline backup is the safer default.
2. `-d DIR` on the stick, where nothing is mounted at start: a mounted path
   only, or also `DEVICE:PATH`?  Recommendation: both.
3. `-U -d DEV` naming a stick other than the booted one.  Mondo makes that
   device bootable with the data on it.  Writing a whole BackOtter image
   plus a store to another stick is a bigger job.  Recommendation: refuse
   any device but the booted stick in the first version.
4. `-E` and `-I` split on spaces as well as `|`?  Spaces break paths that
   contain them.  Recommendation: `|` only, with a hint when a value has a
   space and no `|`.
5. `-I` (include only) is new to BackOtter, whose backups are of whole
   systems.  A restore of a partial backup can't rebuild a bootable system.
   Recommendation: accept it, mark such snapshots partial, and have Which
   backup? say so.
6. `-l`/`-f` disagreeing with bko-holt: warn, or refuse?  Recommendation:
   warn.
7. `-p PREFIX` as a snapshot tag, or ignored?
8. `-x` (raw partition images, Mondo's way to carry a Windows partition):
   is there a BackOtter equivalent worth building?
9. `-H` (auto-restore media): BackOtter's GRUB entries could offer an
   unattended restore, but an unattended erase is the riskiest thing the
   stick could do.  Refuse, or design separately?
10. `-Z compare`: what does it compare (contents, metadata, both) and what
    does it print?
11. `-Z mbr`: `load` runs its stages one at a time, so `--only open`,
    `mount`, `boot` and `close` should do it on disks bko-holt restored.
    Does that also hold for a system it never restored, which is what someone
    with a broken boot loader has?
12. `-Z iso` (files only): restore into filesystems as they are, without
    `load`'s disk stages; what does bko-holt need for that?
13. How is the restore of a Mondo backup judged?  Recommendation: against the
    backup's own contents, reported apart from BackOtter's round trips.  The
    user approved the restore output of `unpack`, and of the three restores with
    `layout` (mondo-layout.md, "Restored for real"), on 2026-12-22.  Every later
    change to it needs approval again.
14. A Mondo backup of a machine with LUKS: refuse, or offer to restore it
    unencrypted?  Recommendation: refuse in the first version; losing
    encryption must never happen quietly.
15. Unpack straight onto the disks, or first turn the Mondo backup into a
    BackOtter store and restore that?  The second leaves the user with a
    modern backup and uses the normal restore, but needs room for a second
    copy.  Recommendation: straight onto the disks; the first BackOtter
    backup afterwards gives them the store.
16. `bko-mondo` as its own program, or part of bko-rescue?  Recommendation:
    its own, so that a parser of old, untrusted files stays out of both
    bko-holt and bko-rescue.
17. Settled, 2026-12-22: readers of our own, and programs only for bzip2,
    lzma, xz and lzop.  The question was: afio and star on the image, or
    readers of our own?  The programs are what
    Mondo itself restores with, so they are the quickest start; our own
    readers can hold every path inside the target tree and report each file
    that fails.  Recommendation: the programs for the trial by hand, our own
    readers in `bko-mondo`, checked against the programs' output.  The trial
    bears this out: afio's symlink rewriting and setfacl's name lookup both
    damage a restore unless they are worked around.
