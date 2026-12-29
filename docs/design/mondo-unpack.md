# bko-mondo unpack: design

2026-12-22.  `bko-mondo unpack` restores the files of a Mondo Rescue backup
into a tree that `bko-holt load --through mount` has made, before `load --only
boot`.  `bko-mondo check` reads a whole backup and writes nothing.  Where this
fits, and what a Mondo backup is: mondo-options.md, "Restoring a Mondo
backup".  The crate is `mondo/`; it has no dependencies.

Status: built.  It has restored six real backups as root in virtual machines,
and three of the restored systems were booted ("Results").  The user approved
its restore output on 2026-12-22, first as it was at commit 8b85a1bb, then with
the three changes made after it ("Changed since the first approval").  On
2026-12-24 eleven more backups were restored in VMs, and all eleven systems booted
(mondo-testing.md, "Stage 2: what came out").  The user approved that output the
same day, with the two changes made before it ("Changed on 2026-12-24").  Six more, on
btrfs, F2FS and NILFS2, were restored in VMs that day and started ("btrfs, F2FS and
NILFS2").  The user approved that output on 2026-12-25.

How sure each format fact is:

- **real**: seen in a real backup.  There are six, all made by Mondo 3.2.2 on
  x86-64: four of one Debian 12 system (afio with gzip, bzip2 and lzop, and
  `starbz`, star with bzip2), `ubuefi` (Ubuntu 24.04, afio with gzip) and `rlvm`
  (Rocky Linux 10, star with bzip2).  "The real backup" is the first one: Debian
  12, gzip, afio, one medium, one big file;
- **run**: tried here with afio 2.5.2, star 1.6, getfattr 2.5.2 or getfacl
  2.3.2;
- **source**: read in Mondo 3.2.2, the 3.3 snapshot, afio 2.5.2 or star 1.6,
  and not run.

Facts with no mark are real or run.

## Principles

1. What is written is exactly what the backup holds.  What can't be is on the
   report, by path and reason.  Nothing is guessed.
2. A backup is damaged or hostile until proven otherwise: no panic, no
   allocation sized by a number from the backup, nothing outside the target.
3. Every reason not to start is found before the first write.

## Command line

```
bko-mondo unpack --media DIR [--media DIR]... [--target DIR] [--layout FILE] [--dry-run] [--json]
bko-mondo check --media DIR [--media DIR]... [--layout FILE] [--json]
```

DIR is a medium, mounted or copied; any order.  Mounting ISOs is the caller's
job.  The default target is `/mnt/bko-target`.

`--layout FILE` names the layout the target was made from (mondo-layout.md).
`unpack` then starts only if that layout is of this backup and accepted, and its
file systems are mounted in the target.  It changes nothing in what is
restored.  At the end the report has the accepted points to look at: "The
report".

`check --layout FILE` says too whether the files fit on the file systems of that
layout ("Room").  The layout has to be of this backup and needn't be accepted yet:
who hears that a disk is too small doesn't go on with it.

| Exit | Meaning |
|---|---|
| 0 | everything restored (`check`: no damage found, and with `--layout` the files fit).  Notes are possible, and one says what has no checksum: "Damage" |
| 1 | writing began and couldn't go on (no space, a write error, `syncfs` failed) |
| 2 | bad arguments |
| 3 | refused; nothing was written |
| 4 | it ran to its end, and something isn't as in the backup |
| 7 | only `check --layout`: the files don't fit on the layout's file systems, or it isn't certain that they do.  It says so whatever else is wrong with the backup; stdout has both |

0 to 3 are bko-holt's numbers, with its meanings as near as they fit.  5 and 6 are
`bko-holt load`'s, with meanings that nothing here has, so that a script that runs both
can't mix them up.

With `--layout` the last two lines of `check` are one for the backup and one for the room:

```
Backup: no damage found.
Room: the files DON'T FIT on the layout's file systems.  What to do is above.
```

The first can also be "Backup: something is damaged or missing: see above."  The second:
"Room: the files fit on the layout's file systems." or "Room: it ISN'T CERTAIN that the
files fit on the layout's file systems.  What to do is above."

`--dry-run` makes every check of "Refusals", prints what would be restored
and stops.  It reads the sets only where the lists can't tell whether the files
fit ("Room"); `check` always does.  What the media alone
already show to be missing (partition images, big files, lists) is in its
report too, so it can end with exit 4.  `BKO_HOLT_NO_COMMIT` in
the environment means `--dry-run`: who sets it wants nothing written by
anything.

There is no option to go on with a missing set or a target that isn't empty.

An interrupted or stopped run can't be resumed, since the target is no longer
empty: make the file systems again.  No signal is caught.

## Refusals

All of them before the first write.  The JSON error document's `code` is in
brackets.

The media:

- a DIR without a readable `archives/THIS-CD-NUMBER` [`not_a_medium`];
- two media with one number [`medium_twice`]; numbers not 1 to the last
  without a gap; a last medium that has `NOT-THE-LAST`, or an earlier one that
  hasn't [`medium_missing`];
- different `SERIAL-STRING`s, or none on one of several media
  [`mixed_backups`].  Mondo itself never checks this at restore.  A single
  medium without one is a note;
- no `images/all.tar.gz` on medium 1, or no `mondorestore.cfg` in it, since
  without that a differential backup can't be told [`no_records`];
- `differential` other than `0` [`differential`].  A `-D` backup with no full
  one before it is really full and still marked 1 (source); the message says
  so, and it is refused all the same;
- `backup-media-type` tape, udev or cdstream [`media_type`];
- a set missing from 0 to the last [`set_missing`], or one that a
  `filelist.N`, `xattr_list.N` or `acl_list.N` is there for: Mondo makes
  those only for a set there is (source).  One exception: Mondo deletes an
  empty last file list without lowering the number (source), so the last set
  may be missing, with a note, if none of its three lists is there *and* the
  other lists hold all the files that `files-in-filelist` counts.  A set lost
  with its lists looks the same but for that count, so without the count, or
  with a file list missing, it's refused;
- no number of the last set in the records, and fewer files in the lists than
  the records count [`set_missing`].  Without a count either, a note says
  that a set missing at the end may go unseen;
- two files for one set or one slice [`set_twice`]; a suffix that isn't Mondo's
  [`unknown_suffix`], which covers `.tar.bz2` of very old versions;
- a slice 0 that can't be read for certain [`slice0`], below;
- a program the backup needs and the system lacks [`no_program`].

Counts in the records that disagree with the media (`files-in-filelist`, sets
past the recorded last one, which are restored too) are notes (`records`).

The layout, with `--layout`, after the media and before the target.  All of
`layout --check`'s refusals can come here (mondo-layout.md, "Refusals"):

- a file that can't be read, or that `bko-mondo layout` didn't make
  [`not_a_layout`];
- one of another backup [`layout_other_backup`];
- one that can't be used [`layout_bad`];
- one that an earlier version made, whose points have no levels [`layout_old`];
- one with open points nobody accepted, or edited since [`layout_not_accepted`].
  This goes by the token, not by the file's `format`: a draft whose format was
  changed by hand is refused here too, and the text says so;
- a backup that `layout` itself refuses, by that refusal's own code (`luks` or
  `needs_answer`, say).

The target [all `target` but the first]:

- not run as root [`not_root`] (a user namespace's root is enough);
- not the mount point of a file system by `/proc/self/mountinfo`, or mounted
  read-only.  The table goes by path, and a mount over a directory above the
  target leads that path elsewhere, so the number of the mount that opening
  it really gave (`/proc/self/fdinfo`) must be a row's of that path.  The
  same goes for each mount below it;
- `/`, a directory above any medium, or a directory that holds some
  process's root or executable (`/proc/PID/root`, `/proc/PID/exe`).  A shell
  that merely stands in it is no reason;
- a mount below it that isn't a real file system (proc, sysfs, devtmpfs,
  devpts, cgroup and the like), that is read-only, or whose file system is
  also mounted anywhere outside the target: the running system's own places
  and the media are.  Mounts inside the target are crossed, so without
  this a bind-mounted `/dev` would have the backup's
  device nodes and owners written into the rescue system's own;
- not empty.  Allowed: `lost+found`, mount points, and directories that hold
  only these;
- with `--layout`: a file system of the layout's fstab that isn't mounted at its
  place in the target, or is of another type.  ext2 to ext4 count as one type,
  and `noauto` lines count too.  Only if the layout has `backup_sources`, `load` leaves those
  out that weren't mounted during the backup, but for `/boot`, what is below it and an ESP,
  and then they don't count.  The same for what `backup_sources` lists that was mounted by
  hand: each of these `load` mounts (mondo-layout.md, "btrfs");
- with `--layout`, a btrfs that shows another subvolume at its place than the layout has
  there, by the mount table: its files would go into the wrong one.

And last, once the target is known: a file system that the files don't fit on
[`no_room`], "Room".

The media are opened without following a symbolic link and only as regular
files, so a hostile medium can't have `archives/0.afio.gz` be a link to a
disk or to the rescue system's own files.  What is there is looked at with
`O_PATH` before it is opened, since opening alone can make a device do
something.

## The order

1. The refusals above, the room for the files last ("Room").  A descriptor is
   opened on each file system of the target.
2. The sets, 0 to the last: data, owner, mode, star's own xattrs but for ACLs,
   times.
3. The big files, by number.
4. Mondo's xattr and ACL lists, set by set, then the `.big` ones.
5. star's ACLs, in each of the three forms it stores them ("Attribute lists").
6. Directory times, the deepest first, the root last.
7. `syncfs` on each file system.  Then the report.

mondorestore's order is kept where it decides the result: sets by number and
big files after them, so that where a path comes twice the same one wins.  It
differs in two places:

- mondorestore applies each set's lists right after the set.  Here all lists
  come after all files.  A default ACL on a directory is inherited by each
  file made in it afterwards (run), so a file from a later set would get
  entries the source didn't have.  The lists also need the restored
  `/etc/passwd`, which any set can hold.
- mondorestore never puts directory times back.

For each object the order is: made private (0600, a directory 0700), data,
owner, mode, xattrs, times.  A change of owner clears setuid and
`security.capability` (run), so both come after it, and nothing is ever
setuid while its data are being written.  A symbolic link gets its owner and
times when it's made; nothing touches it later.

After the metadata, one `fstat` compares owner, mode and mtime with what was
asked, since a file system can accept a value and store another.

A file whose owner can't be set loses its setuid and setgid bits, and the
report says so: with them it would be setuid for the wrong user.

## Staying inside the target

- `RelPath::clean` is the only way to make a path: leading, doubled and
  trailing slashes and `.` go; `..`, a NUL, a component over 255 bytes or a
  path of 4096 or more are refused and the member reported (`bad_name`).
  `..` is never resolved.
- `Target::parent` opens the directory from the target's own descriptor with
  `openat2` and `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS |
  RESOLVE_NO_MAGICLINKS`.  Those cross mounts (run), which `/boot` needs.  A
  kernel without it (ENOSYS; EPERM from an old seccomp filter) gets an
  `openat` with `O_NOFOLLOW | O_DIRECTORY` for each component.  Both paths
  are tested.
- Everything else is one `*at` call on that descriptor with the last
  component, never following it.
- xattrs have no such call before Linux 6.13, and `fsetxattr` refuses an
  `O_PATH` descriptor (run).  They go through
  `lsetxattr("/proc/self/fd/N/NAME")`: N is the checked directory, and `l`
  doesn't follow NAME.  `/proc` is needed for this and for the refusals.
- `fchmodat` does follow a link, so it's only used on what is known not to be
  one.
- FIFOs, devices and sockets are never opened, except as `O_PATH`, on the
  target and on the media.
- A restored file that has to be read (`/etc/passwd`, the first name of a
  link that becomes a copy) is opened with `O_NOATIME`: its atime is the
  backup's.
- Symbolic links are stored with the target's bytes as they are.  afio's own
  rewriting (`/x` to `Xx`) is what its reader here doesn't do.

A path whose parent is a symbolic link is refused and reported
(`not_created`).  Mondo's own lists never have one; a user's own list (`-J`)
could.

A missing parent is made, 0755 and root's, and noted (`parent_made`): its own
metadata aren't in the backup.

## Things in the way

The target was empty, so anything in a member's place came from the backup
(or is a mount point, or a parent made here).

| New member | In its place | What happens |
|---|---|---|
| directory | directory | kept, takes the new metadata; nothing said, since this is every mount point |
| not a directory | not a directory | the new one takes its place; note `repeated` |
| directory | not a directory | the old one is removed; incomplete, `type_conflict` |
| not a directory | empty directory, not a mount | as above |
| not a directory | full directory, or a mount | the old one stays, the new one isn't made; incomplete, `type_conflict` |
| hard link | the same file already | nothing to do.  afio loses the file here (run) |
| root (`.`) as anything but a directory | | incomplete, `type_conflict`.  `check` says so too, for a big file as well |

The later one wins because afio, star and Mondo do it so.  Removing a file
leaves the other names of its inode alone.

All but files are made beside the old one, as `.bko-mondo-new`, and renamed
once it's gone: where the new one can't be made, the earlier copy stays, and
`not_created` says so.  A file may need the old one's room, so there the old
one goes first, and `not_created` says that too.  A directory that stays
keeps its own times.

## Hard links

A link inside a set is a link.  Its target is a file from the same set, opened
like any other; a target that isn't there (never made, or never in the set)
is `link_target`, one line a name, since those names have no data of their
own.  A target that `clean` refuses is `bad_name`.

A path can come twice in one set as two different files: one took the other's
place while Mondo ran.  A later link then says the same path for either of
them, in afio's sets and in star's (run).  So a link goes to a file, never to
a path: the writer keeps which names on the target each file of the set (or
of the big files) has *now*, and a name that is replaced, removed or not made
is off that list.  A link goes to any name that is left.  `check` keeps the
same list, so it finds the links that will be lost.  With none left:

- a big file is written from its own slices;
- a regular file of an afio set is written from the first name's data, which
  are read from the set once more;
- anything else is `link_target`.  star's sets are read only forwards.

afio's headers say which file a link is of (device, inode, mtime, mode).  An
afio before 2.4.8 cut inode numbers to 16 bits, so two files can agree in all
four (source).  Then the owner tells them apart, and a link with neither's
owner, or with several files' own, is `link_target` and isn't made.

star's headers have only the path, and star goes by the inode number alone: a
new file that gets a removed one's number while star runs is stored as a link
to that, with its own mode, owner and mtime in the header and without its data
(run).  So a link is made only to the one file of that path with the link's
own mode, owner and mtime, also when the path has had just one.  Otherwise it's
`link_target`.  This costs a name too where a file was only changed between
its two names; the first name has what was read then.

What is wrong with one name's file stays with the file when that name goes to
another: star's ACLs wait for the file and not for a path, and are set under a
name it still has.

What is wrong with a file (its data, owner, mode, times, attributes) is wrong
under each of its names, so each has its own line.

Two names can be on two file systems of the target, when it's laid out
otherwise than the source was, or in two subvolumes of a btrfs.  Then the link can't be made
(EXDEV).  Nor can
it on a file system without links (FAT: EPERM) or past the most one file can
have (ext4: 65000, EMLINK).  The name then becomes a file of its own: the
first one's data, its own header's metadata (star repeats the xattrs and ACLs
there, run), and a note (`split_link`).  Later names are linked to this copy
where that works, each with a note too, so the data are there once a file
system (on FAT, once a name), and nothing but the link is lost.  Big files get
the same, also from the first name: that one came back with the right MD5, and
the second one's own slices could be damaged.

Past the memory for all this ("Memory") a name isn't remembered.  A later one
that finds no name then is `link_target`, though afio's and the big files'
data are written.

**A snapshot's files are no links to those it is of.**  They have the same inode numbers and
often the same times, but another device number (real, `debian13-sv`).  afio's headers and
slice 0 have that number, and `unpack` compares it; star makes its links itself and stores no
such numbers (seen in one of its sets).  So each comes back as a file of its own.  Three tests
have such a pair, one for afio, one for star and one for big files.

Names in different sets are separate files in the backup and stay so.  afio
records the link count, so a group with fewer names in its set than its count
is noted (`split_link`), with the names.  It's a note and not a loss: the
backup itself holds copies, and the real one has 9 such names out of 11, as
any Debian system would.  star has no count; one note for the backup says
that such links can't be seen.  Copies take room: "Room".

Big files are the exception, and not a guess: slice 0 has the source's own
device, inode, link count and ctime.  Two with the same device, inode, size,
owner, mode, mtime and ctime to the nanosecond, a link count over 1, and the
same MD5 (not absent) were one file, so the second is made as a link, if one
that came back whole still has a name on the target (above).

### Decided: links across sets aren't joined for now

**Not built for now; a larger disk does without it (user, 2026-12-24).**  It would change
what a restore writes.  What follows is the analysis, for when it is wanted.

Today names in different sets come back as separate files.  On elementary OS 8 that
made 9.6 GiB of files 12.4 GiB: flatpak keeps each file under two or more names.
36,733 files came back as several, and 81,038 names lost their link.

What there is to compare:

| | afio | star | big files |
|---|---|---|---|
| inode number | yes, whole for a file with several names.  Before afio 2.4.8 only its low 16 bits | no | yes |
| device | its low 16 bits (all 32 in a 070727 header) | no | yes |
| number of names | yes (070707 and 070717: its low 16 bits) | no | yes |
| size, mode, owner | yes | yes | yes |
| mtime | whole seconds | with nanoseconds, where there are any | with nanoseconds |
| ctime | no | no | yes |
| xattrs, ACLs | in Mondo's lists, by path, for each name | in the archive for each name, and in the lists | in the lists |
| content | the first name's in **each** set | the same | an MD5 |

- **star's sets can't be joined.**  Nothing in them says that two names in two
  sets were one file, not even that a file had a second name.  Equal content is no
  sign of it.  (For big files the question doesn't come up: they are joined
  already, above.)
- **afio's could**, if all of these agree: inode, device, number of names (over 1),
  size, mode, owner, mtime, the xattrs and ACLs of both names, and the content,
  byte for byte against the file that is already in the target.  The set has the
  content anyway, so nothing has to be taken on trust, but each such file is read
  back once.  And no more names may come together than the number of names says.

What could go wrong:

- **An inode number is used again.**  A backup takes minutes to hours.  A file goes,
  and a new one gets its number before Mondo comes to the next set.  If all else
  agrees too, two files become one, and a later write to one changes the other.  With
  equal content, mtime and number of names that is very unlikely, but not with the
  16-bit numbers of an old afio.  Its version isn't in the archive.  So sets whose
  inode numbers all stay under 65536 would have to be left alone.
- **The file changed between two sets.**  Then size, mtime or content differ, and both
  states stay, as they do today.  A change of the attributes alone shows only in the
  lists.
- **Two file systems with one device number** in its low 16 bits, or subvolumes: the
  same inode number in both.  The content protects from joining two different files,
  not from joining two equal ones.
- **A list is missing or damaged**: then what a name's attributes were isn't known,
  and nothing may be joined.
- **A later name replaces an earlier one** at the same path, or the first name is gone
  by then: "Things in the way" has to hold for joined names too.
- **The target can't link them** (another file system, FAT, 65,000 names): a copy, as
  today.
- **The room** is only won if the second name is compared while it is read and never
  written.  What `check --layout` and `unpack` count ("Room") would have to follow the
  same rule, or they would refuse what fits.

How it would be tested:

- made archives, in which each thing in the table differs by itself, once: none of
  these may be joined.  And an inode number used again, an old afio's headers, a file
  that changed, names over three sets, a damaged first name, a missing list;
- a tree with links through afio in many small sets and back: the same links as
  before (`the_same_tree_as_afio_and_star_give` has the comparison);
- elementary8 on a disk of the old size, which fails today: `fsmeta.py`'s record of
  the source and of the restored system must have the same link groups, and no group
  that the source didn't have;
- deb, ubuefi and debian13-4kn restored with and without it: only links may differ.

It could be the default or an option.

## Mount points

`unpack` gives a directory what the backup says of it, and adds nothing of its own.  Where
something was mounted during the backup, Mondo saw the top directory of **that** file system,
and not the directory below it.  So a mount point comes back with the owner, the mode, the
times and the attributes of what was mounted on it, its SELinux label among them.  This
also goes for the mount points of what was left out (`-E`): of these Mondo saves the directory
itself, only nothing that is in it.  And for btrfs: a subvolume's top directory gets what that
subvolume had.

Seen on `rocky10-old`, by its records and Mondo's lists.  Its own directories below the mounts
had other labels or none:

| Directory | Label on the source, below the mount | In the backup, and restored |
|---|---|---|
| `/dev` | none | `device_t` |
| `/proc` | none | `proc_t` |
| `/sys` | none | `sysfs_t` |
| `/run` | `root_t` | `var_run_t` |
| `/mnt/work`, a disk of its own, left out with `-E` | `mnt_t` | none |

For the first four that does no harm: the system mounts the same there again before anything
looks at them, and Rocky started with SELinux enforcing.

**A mount point can come back without any label**, as `/mnt/work` did.  That isn't because it
was left out: `/proc`, `/sys` and `/run` were too, and have theirs.  It is because the disk
mounted there had none on its top directory, as a file system has that was just made.
Mondo's list then has nothing about the path, and `unpack` has nothing to set.  The report
doesn't say so, since nothing is missing from what the backup has.

- **Whom it can concern**: a user whose system enforces SELinux, and who had such a disk
  mounted.  The kernel treats a directory without a label as `unlabeled_t`, and a service
  that SELinux confines may be refused there.  (From knowledge of SELinux, not run.)
- **When**: only while nothing is mounted on the directory.  Once a disk is, its own top
  directory counts, with the label that has.
- **What helps**: `restorecon /mnt/work` on the restored system, which sets the label that
  the system's own rules have for that path; or a relabel of everything, `touch
  /.autorelabel` and a restart.  (Not run.)

### The ESP twice

Seen on `rocky9` (2026-12-27), by its records and Mondo's log.  systemd can mount the EFI
system partition (ESP) by itself, at `/efi`, as soon as something looks into that directory
(`systemd-gpt-auto-generator`), though fstab mounts it at `/boot/efi`.  Mondo looks into every
directory, so the partition was mounted at both, and the backup has its files twice.
`unpack` restores what the backup has:

- `/efi` of the root file system gets a second copy of the 15 files and directories;
- the directory itself gets the mode (0700), the time (1970) and the SELinux label (`autofs_t`)
  of what was mounted on it.

**When systemd does it** (from knowledge of systemd, not run): fstab has nothing for `/efi`,
and the directory is empty.  It is enough that `/efi` exists, or that the disk also has a
partition of the type "Linux extended boot", which is then taken for `/boot`: systemd makes
`/efi` itself.  `rocky9` is of the second kind: its `/efi` was made at the first boot.  On a
machine that was started by UEFI, the boot loader must also have told systemd which partition
it came from; systemd-boot does, and GRUB with its `bli` module.

**What `bko-mondo` says.**  `check` and `unpack` have a note (`esp_twice`) for that directory,
and so has the page of `layout`.  It says that this is a second copy of the ESP, and what to do:
see whether anything is mounted there, and if not, delete the copy.  The copy is one that no
update of the boot loader changes, so it grows old.  And systemd leaves an `/efi` alone that
isn't empty (from knowledge, not run), so the restored system no longer has its ESP there.
Whoever deletes the files while the ESP *is* mounted there deletes the ESP's own: hence
`findmnt` first.  The note is there if:

- `mountlist.txt` has the ESP, as FAT at `/boot/efi`, `/efi` or `/boot`, and the log's table of
  mounts (or else its `df`) has the same device there;
- that table has the device as FAT at another place too, which `mountlist.txt` doesn't have; or
  it has only systemd's automount at one of the three places (`systemd-1 on /efi type autofs`).
  systemd takes an ESP off again that nobody has used for two minutes, so the log can come too
  late;
- and the backup has files there, with the same names as at the ESP's own place.

The names are needed because `mount` has the same line for the whole ESP and for a directory of
it that is bound somewhere, such as `/efi/EFI/arch` at `/boot`.  That is no copy of the ESP.  Nor
is it a second copy if the ESP's own place was left out of the backup (`-E /boot/efi`).  In both
cases `check` and `unpack` say nothing, and `layout` has its note `mounted_twice`.  So has it for
a second place that isn't at or below `/boot` or `/efi`: it keeps no names from elsewhere.

If the copy is at `/boot` and the ESP at `/boot/efi`, the note says to delete only what both have,
and to keep all of `/boot/efi`: `findmnt /boot` shows nothing of an ESP that is mounted below it.

A backup without the log's table and its `df` gets no note, whatever was mounted.

**What `unpack` writes is as before.**  To leave the copy out would change what a restore writes,
so it is a decision for the user.

### What the kernel shows in a mount

**Mondo saves what a mounted file system of the kernel's own shows, wherever its lists have
it, and `unpack` restores that as ordinary directories, files, FIFOs, links and device
nodes.**  Mondo goes by the path alone and never by what is mounted there (source,
`libmondo-filelist.c`: the types that its `find` passes over, `rpc_pipefs` and `mqueue`
among them, are only for the progress display).  So nothing of it is saved below the paths
that Mondo never saves (mondo-layout.md, "Paths that Mondo leaves out"), and everything
elsewhere.  The lists of the 20 whole backups kept from stages 2 and 3 have (seen):

| Place | What is mounted | Backups | In the lists, beside the place itself |
|---|---|---|---|
| `/dev` | devtmpfs | 20 | 356 to 496 nodes, links and directories |
| `/dev/pts` | devpts | 20 | `ptmx` |
| `/dev/hugepages` | hugetlbfs | 18 | nothing |
| `/dev/mqueue` | mqueue | 18 | nothing, but on `zorin18` with NILFS2: `nilfs-cleanerq-64771`, the queue of its cleaner, a file of 80 bytes |
| `/var/lib/nfs/rpc_pipefs` | rpc_pipefs | 2, both Fedoras | 12: ten directories, the FIFO `gssd/clntXX/gssd` and the empty file `gssd/clntXX/info` |
| `/proc`, `/sys`, `/run`, `/dev/shm`, `/tmp`, and what is mounted below them, such as `/run/rpc_pipefs` on Debian's family | | 20 | nothing |

An image such as a snap goes by the same rule ("Mounted snaps").  From the source, not seen:
so do a container's `overlay` and a FUSE such as `/var/lib/lxcfs`, if mounted at the time.

- **What the source doesn't have**: these entries on the disk itself, below the mount.  The
  place itself comes back as it was with the file system mounted (above):
  `/var/lib/nfs/rpc_pipefs` with the time of the mount and the label `rpc_pipefs_t`, where the
  directory below had an older time and `var_lib_nfs_t`.
- **What that does**: nothing while the same is mounted there again, which hides it.  The
  restored Fedoras mounted `rpc_pipefs` again and `zorin18` `/dev/mqueue` (seen, on their
  consoles), and every system mounts `/dev`.  It takes a few inodes.  Where a system no longer
  mounts it, these are plain files without a function and can be deleted (from knowledge).
- Neither the page nor the report says so: `unpack` can't tell such a file from another.

## Mounted snaps

snapd mounts each snap, an image `NAME_REVISION.snap`, below `/snap`.  Mondo goes by the
path and not by what is mounted there, so it saves the image **and** every file in it.
`unpack` restores all that the backup has: the image, and the files into the directory on
which snapd mounts the image again at the first start.  From then on nobody sees them,
but they take room.  On `ubuntu26-uefi` those are 11,243 paths and 391 MiB, of three images
that take 118 MiB themselves.  No file of the user's is concerned.

`layout` has a note of it, `snaps`, and the count of the room has these files among those of
`/` (mondo-layout.md, "Mounted snaps").  Who wants the room back mounts the root file system
a second time (`mount --bind / /mnt`) and empties the directories below `/mnt/snap` there.

### Decided: they are kept

**Kept, with the note on the page (user, 2026-12-24).**  Why it isn't simple to leave them
out, should it come up again.  A path could be left out for certain only if all of this is
so:

1. The log's list of mounts has a squashfs at `/snap/NAME/REVISION`, with
   `/var/lib/snapd/snaps/NAME_REVISION.snap` as its source, and the path is below it.
   So all that Mondo saw there was the image's: a mount hides what is under it.
2. That image is in the backup, and came back whole.  A set can't say so before it is
   read, so the files would have to be left out later than the images are written.
3. It will be mounted there again: `/etc/systemd/system/snap-NAME-REVISION.mount` is in the
   backup, or the like of `snapd`'s for that version.

The mount point itself must be made in any case, or nothing can be mounted there.

What could go wrong:

- **The image is damaged or missing.**  Then the loose files are the only copy there is.
- **It isn't a snap.**  Any squashfs can be mounted anywhere, also one from a stick, that no
  backup has.  Hence the names in 1, and not `squashfs` alone.
- **There is no log**: nothing tells what was mounted, and all must come back.  The
  names alone (`/snap/core24/1643/...`) are no proof.
- **The count of the room** ("Room") must follow the same rule, or `unpack` would refuse what
  fits.  And `check` must not call the paths missing.

How it would be tested: `ubuntu26-uefi` with and without it.  After the first start
`snap list` and `snap run` say the same, `fsmeta.py` sees the same system, and only the
hidden files are gone.  Then the same with a damaged image, with an image that isn't in the
backup, and without the log: nothing may be left out.

## Holes

Mondo records no holes, except in star's own sparse maps.

- **Big file**: slice 0 has the block count.  If it says that the file had holes
  (below), each aligned 4 KiB block of zeros becomes one.  Otherwise zeros are written.
- **star**: the archive's map, exactly.  Room that a program had set aside and not written yet,
  as journald does, is a hole in that map: the kernel tells star so.  Seen on `rocky9`: a
  journal of 8 MiB had all its blocks on the source, and comes back with a hole of 3 MB, of
  the same length; it reads as zeros there, as before.  The archive doesn't say which holes were such room.
- **afio member**: up to 64 MiB long, written in full.  Longer, each aligned
  4 KiB block of zeros becomes a hole, also in the first 64 MiB.
- **Any file with a swap signature** (`SWAPSPACE2` or `SWAP-SPACE` at the end
  of the first 4, 8, 16 or 64 KiB): never holes, note `swap_file`.  `swapon`
  refuses a file with holes.

Why 64 MiB.  Mondo sends a file to the slices when it takes more than 64 MiB
*on disk*.  So a file in a set that is longer than 64 MiB took less room than
its length: it had holes, or the source compressed it.  In the real backup
that finds the one sparse file (200 MB with 4 KB of data) and nothing else.
The next most zeros are in a journal file, 2.3 of 8.4 MB, which is not sparse
and is left as it is.  Files that are filled with zeros on purpose, such as
PostgreSQL's WAL, keep their room this way.  A lastlog of hundreds of GB takes
what its records take.

What is left: a sparse file under 64 MiB comes back full.  That costs at most
64 MiB a file, and running out of space stops the run with a message.  If
`-M` raised Mondo's limit, a full file between the two limits can get holes
where it has zeros: the same contents, and the swap rule still holds.

How it is written, since a compressed member's length isn't known before its
end: zero blocks are passed over and remembered (at most 8192 ranges for 64
MiB).  At the end of a file of up to 64 MiB, zeros are written into them.  In a
longer one they are made real holes (below), and `ftruncate` sets the length.
Files of which some blocks weren't written are noted (`made_sparse`).

### Whether a big file had holes

A file with fewer blocks than its length needs had some, on every file system.  But the
block count has the file system's own blocks for the file in it too, those that say where
its data are, and they can hide a small hole.  Whether it can still be told depends on the
file system the file was on, which `mountlist.txt` has:

- **ext2 and ext3**: a full file of S blocks has a map of exactly M blocks, which follows
  from S: one for each 1024 blocks of data (with 4 KiB blocks) and those above them.  Of the
  files longer than 12 blocks on `mx25`'s `/`, which is ext2, and `devuan6`'s, ext3, all
  15,191 without a hole have exactly S + M blocks, and none of the 6 with holes has (from
  the records of the sources).  An attribute list in a block of its own is one more.  Fewer
  than S + M: it had holes.  `mx25`'s `locale-archive` has 18,120 blocks of data and 10 more where 19 belong: 9 blocks, 36 KiB,
  were holes, though the count is more than the length needs.  A file with S or
  S + 1 blocks counts as full: it may be one without such a map, as ext4 writes them on a
  file system that was ext3 before.  So a hole of exactly M or M - 1 blocks stays hidden,
  and so does one block in a file with an attribute list of its own.  A file that was just
  written has its map already: these two set blocks aside at each write and not later (from
  knowledge of the kernel, not run).
- **ext4**: it can't be told, so a file with as many blocks as its length needs is taken as
  full.  Its map takes nothing for up to four pieces, one block for up to 340, and so on, and
  how many pieces a file was in nobody recorded.  The proof is one file on two systems:
  `libwebkit2gtk-4.1.so.0.21.10`, with the same `sha256`, length and number of blocks on
  `elementary8`, where it had no hole, and on `mint22-ext4`, where it had one of 4 KiB and
  one block of map.  Holes for both would give one to a file that had none, and a file
  filled with zeros on purpose must keep its room.  What can stay hidden is as much as the
  map takes, as a rule 4 KiB a file.
- **XFS and btrfs** don't count their map: fewer blocks than the length needs is all there
  is to know, and it shows any hole.  What XFS had set aside behind the end of a growing file
  is counted, so it can hide one of a file that was being written.

### Real holes on XFS

While a file grows XFS sets room aside behind its end, more the longer the file is.  Where
`unpack` passes over zeros, that room is already there, and XFS keeps it as extents that
nobody has written ("unwritten").  They read as zeros, so the contents are right, but they
take room as if they had been written.  Seen on `rocky10-old`: `rpmdb.sqlite`, of 74.5 MiB,
had 8 sectors (4 KiB) of hole on the source and none after the restore.

So each range that was passed over is given back once the file has its length: `fallocate`
with `FALLOC_FL_PUNCH_HOLE` and `FALLOC_FL_KEEP_SIZE`.  (User, 2026-12-24.)

- Only whole blocks of the file system (as `statfs` has them, up to 64 KiB): asking for a
  part of one frees nothing and takes time.  A range without a whole block is left alone.
- A range that ends where the file ends is rounded up past that end.  Else the last block
  of a hole at the end of a file, whose length is seldom a multiple of 4 KiB, stays
  allocated.  The length doesn't change by it.
- Only ranges that this run passed over in a file it is just making, so there are no data
  in them.  Nothing is looked for with `SEEK_HOLE`.
- The length is set before, the mode, owner, attributes and times after it.
- A file with more than 8192 ranges gives back the earlier ones as the list fills, all but
  the last, which may still grow.
- A file system that can't do it (FAT, some network ones) is asked once for each file, and
  the file stays as it was before this change.  Only a write error of the disk itself
  (`EIO`, `EROFS`) stops the run, as any other.
- star's own sparse files take the same way.
- It takes time: a file with very many holes took 15.7 s on XFS where it had taken 6.0 s
  without.  None of the three trial backups has a file with holes that are given back.

Run on real file systems, 3 GiB each, with files written as `unpack` writes them (the test
`on_a_real_file_system`; Linux 6.19, arm64, 2026-12-24).  `rpmdb` is as long as the real one
and has its hole of one block:

| | `rpmdb`: 19,078 blocks of data, 1 hole | before the change |
|---|---|---|
| XFS, blocks of 4 KiB and of 1 KiB | 19,078 | 19,079 |
| ext4, blocks of 4 KiB and of 1 KiB | 19,078 | 19,078 |
| ext3, ext2 | 19,078 and a map of 20 | the same |
| btrfs | 19,078 | not run |
| FAT | 19,079, it has no holes | the same |

The other eight files there have a hole at the start, at the end, 3000 holes, nothing but a
hole, a member of 70 MiB and one of 35, zeros on purpose, and a swap file.  Five more are
star's, with holes in the middle and at the end, some shorter than a block, at places and
lengths that are no multiples of 4 KiB.  (These not on btrfs.)  All have their contents and length, and as many blocks of
data as they should.  On FAT only `rpmdb` was
looked at.

**Restored again in VMs and compared by `fsmeta.py`** (2026-12-24): on `rocky10-old` (XFS)
`rpmdb.sqlite` has its 4 KiB hole, as on the source.  On `mx25` (ext2) `locale-archive` has
140 KiB of holes where the source had 36: the contents are the same, but blocks of zeros that
were written on the source became holes too, as above.  `judge.py` doesn't show such a gain
in a file that had holes before.  The user approved the restored output on 2026-12-24.

## Attribute lists

- **Which wins**: `system.posix_acl_*` from the xattr list, which has numeric
  ids.  The ACL list is used for a path only when the xattr list has no ACL
  for it, and only if it says more than the mode bits.  3.3 with `-z` writes
  no ACL list at all (source): no reason to complain if the xattr lists are
  there.
- **Names** are looked up in the target's `/etc/passwd` and `/etc/group`,
  opened like any path in it, once.  One that can't be read (a link) is a
  note: only an ACL that needs a name from it is lost.  An ACL with a name that isn't there isn't set
  at all (`unknown_name`): with one entry left out it could allow what the
  source denied.
- star's fourth field is wrong for names that end in digits (run), so it only
  counts where the name isn't found, with a note.
- **Owner and group lines** are never applied.  When the names there give
  other numbers than the archive's, that is a note (`owner_name_differs`).
- Setting an access ACL changes the mode.  The mode is read before and put
  back after.  Where the ACL's was another, the file or its ACL was changed
  between Mondo's list and its archive.  The kernel then makes the ACL follow
  the mode, so it isn't the one listed, and that is an `acl` item for each of
  the file's names.
- An attribute name over 255 bytes, or over 64 KiB of names for one file, is
  more than Linux has: the block is damage.  A block costs one system call for
  each attribute it sets, and a `=` in a name costs none of its own (star's
  names, below): the time goes with the list's unpacked length.
- A path in a list that isn't in the target: `no_such_path`.  Only `unpack`
  can tell; `check` doesn't compare the lists' paths with the sets.  A path that the
  report already has as missing from its set gets no second line for its attributes.
- A path that comes in two sets gets the attributes of the last one's lists
  only, since it's another object than the first.  A directory is the same
  object and gets both.
- With xattr lists on the media, or in the records, each set must have one; an
  ACL list isn't missed then, since the xattr list has the ACLs.  Otherwise
  the same goes for the ACL lists.  A missing one is `list_damaged`.
- star can also store ACLs as plain attributes: `system.posix_acl_*`, and from
  XFS `trusted.SGI_ACL_FILE` and `trusted.SGI_ACL_DEFAULT` (real).  Those wait
  for the end like its named ones, and one from Mondo's lists wins.  XFS takes
  the second of its own as the directory's default ACL, so whatever is made in
  the directory after it gets entries the source didn't have (run, on XFS).
  Elsewhere the two are attributes like any other.
- An XFS source's xattr list has a file's ACL twice (real), as
  `system.posix_acl_access` and as `trusted.SGI_ACL_FILE`.  On an XFS target only
  the first is set, which gives the other too.  XFS takes the other as it is, so
  it would undo an ACL that had to follow the mode (above; run, on XFS).
- For a star set the lists are applied too, after star's own records.  star
  can't tell the attribute `a=b` with value `c` from `a` with value `b=c`.
  Where the list has a name that starts with one star gave plus `=`, and
  lacks star's, star's is removed.  The names the file has are listed once a
  block and looked up in the block's, sorted.  With no list the first `=`
  splits.
- Both ways of escaping are read: `\ooo`, and `\\` (getfacl's).
- The root directory is `.` in the lists where Debian's or Ubuntu's getfattr and
  getfacl made them, and nothing at all in Rocky Linux 10's: `# file: ` and the
  line's end (real).  Both are the root and are applied to it.  An archive
  never has such a name: afio stores `.`, star `/` (real).  There an empty name
  is `bad_name`, for a directory too.
- A backup made without `-z` has no lists.  One line at the start says that
  xattrs, ACLs, capabilities and SELinux labels aren't in it.  With afio it
  isn't "incomplete": the backup never had them.  With star the line says too
  that some sets can lack ACLs ("Sets that star wrote twice").
- Mondo's `-z` makes each kind of list only where the source has the program
  for it (source), so a backup can have ACL lists alone.  A note then says
  that xattrs, capabilities and labels aren't in it.

## afio sets

The set file itself is never compressed; its members are.  Kinds 070707,
070717 and 070727 are read; the binary and newc kinds are refused by name.
Digits are parsed strictly, though afio's `sscanf` would take blanks and
signs.

- `N.afio` without the final dot is taken as level 0 too: some file systems
  drop the dot.
- **Compressed or not** goes by the archive, not the member alone: the set's
  suffix names a compressor, the `rdev` field's bit 0 is clear, the size isn't
  0 and the name ends in `.z`.  Then one `.z` goes.  In a level 0 set
  (`N.afio.`) nothing is ever compressed, though a real `x.z` there looks just
  like a compressed member.
- The member's first bytes choose the decompressor; .lzma has no magic
  number, so there the suffix does.
- **Links**: an entry with a link count over 1 and size 0 that isn't a
  directory is a link to an earlier one of the same set with the same inode,
  device (its low 16 bits), mtime, mode and owner ("Hard links").  With no
  match it's an empty file, or for a symbolic link, damage.
- The small headers have the low 16 bits of the link count, so 0 there is
  65536 (run).  A file with 65537 names has a 1 (run), and its other names come
  back empty, which can't be seen: with a count of 1 afio stores the inode
  number cut to 16 bits, so an empty file that agrees in everything with an
  earlier one can just as well be a file of its own.  In the real backup 1,873
  pairs, one file empty and one not, agree in all but that number.
- **The trailer** is the name `TRAILER!!!` *and* mode 0.  afio goes by the
  name alone and would end at a real file of that name.
- Data after the trailer that aren't zeros are noted.
- **Devices**: `rdev`, or when it's 0, `dev << 16 | ino`.
- Control files are passed over and reported.  Nothing from one is ever run.
- A symlink target of exactly 1023 bytes is `data_damaged`, though the link is
  made: afio cuts longer ones there without a word (run), and exit 0 would
  call a link to another place restored.  A real one of just that length
  can't be told from a cut one.
- atime isn't recorded; mtime is used for it, as afio does.
- Zeros after a compressed stream mean the file changed while Mondo read it
  (note `changed_in_backup`).  Anything else after it is damage.  An
  uncompressed file that shrank is filled up with whatever was in afio's
  buffer (run), and nothing in the backup shows it.

## star sets

- Compressed is told by the first bytes alone: always bzip2 or nothing,
  whatever the suffix says.
- The prefix field has 131 bytes, not 155; atime and ctime follow it.
- 12-byte binary numbers: the last 8 bytes, as a signed number.
- Pax times are two integers, `-2.500000000` is 1.5 s before 1970.
- Names: in the C locale star cuts the pax `path` at the first byte that isn't
  ASCII (run).  So where the header's own name is whole and has such a byte,
  it wins.  A name that can't be had from either is looked for in
  `filelist.N`; if it isn't certain there, `bad_name`.
- A sparse file's map always follows the header, though the header says there
  is none.  Offsets must rise, not overlap, stay within the size, and add up
  to the data.
- The end is the first zero block, so an archive cut right after it counts as
  whole.  No zero block: reported as damage.
- Owner by number, never by name.
- star stores no sockets: listed and not in the set, so reported.  Seen on `rocky9`, with
  `/var/lib/gssproxy/default.sock`, which its service makes anew.  star says so in the log on
  the medium: `unsupported file type 'socket'. Not dumped.`  No other record of the backup has
  the type of a file that isn't in its set.  So the report calls it a socket only if star
  named it there.  Without that (no log, a damaged one, other words of another star) it says
  that the file was gone or unreadable, or is a socket.  afio does store sockets, so for its
  sets the report never says this.

star 1.6 refuses the `-xattr` Mondo gives it, so real star sets come from an
older star.  None was available; everything here is from star 1.6 with
`-xattr-linux`.

### Sets that star wrote twice

Mondo runs star once more, up to three times in all, when it ends with an
error (`archive_this_fileset`).  star does so for a file that was gone, and also
for a hard link that has a name in another set ("Missing links"), so this is
common: 8 of the 96 sets of `rlvm`, a whole Rocky Linux 10 (real, from its log).
Two things follow.

**Old bytes behind the archive.**  star writes over the first try's file and
doesn't cut it off (source, run); Mondo deletes the file only before the first
try.  A second try that comes out shorter leaves the end of the first one
behind it.  In `rlvm` 3 sets had 1942, 508 and 101 such bytes (real).  afio cuts
its file off (source).

`bzip2` stops at what isn't a stream and says so.  For a star set packed with
bzip2, which is every packed one Mondo makes, that is only a note (`records`,
with the number of bytes) if all of this holds:

- the archive came to its own end block, and nothing but zeros follows that in
  the stream;
- `bzip2` found every checksum right;
- behind the stream no archive begins, at any byte: bzip2, gzip, xz, lzop,
  .lzma from a pipe, tar or cpio.  Right behind it one of the bytes that tell an
  archive may be wrong, since that is what a second archive with a flipped bit
  looks like;
- the set has a file list that can be read and isn't empty.  The old bytes can
  have the only copy of a file that was gone at the second try, and only the
  list shows that.

Then a listed file that isn't there is `not_in_set`, `device_gone` or
`newline_name` as in any whole set.  Otherwise it's `set_damaged`.  An archive
further back whose own first bytes are damaged isn't seen; the files it had are
on the report if the list has them.

Nothing changed for a member of an afio set, a slice, a list or a set packed
otherwise: more than zeros behind one of those streams is damage.  What follows
the end of an afio set, or of a star set that isn't packed, was a note before and
is one now.

**No ACLs.**  Before the second try Mondo takes `-acl` out of star's arguments,
so such a set has no ACLs of star's (real: `starbz`, set 0; an XFS source has
them all the same, as the attribute `trusted.SGI_ACL_FILE`).  They are in
Mondo's lists, which are applied to star's sets too.  A star backup made without
`-z` has lost them.  Nothing in the set shows it for certain, so a note says it
of every such backup.

## Big files

Slice 0 is a C struct from memory: name (512), MD5 text (64), a byte, `struct
stat`, a flag.  Unused bytes are junk, not zeros.

| Size | Machine | Taken |
|---|---|---|
| 736 | x86-64 (real) | yes |
| 736 | ia64 | refused |
| 720 | arm64 (compiled here) | yes |
| 680 | i386 with 64-bit sizes (layout worked out by hand) | yes, if the values make sense |
| other | | refused |

x86-64 and ia64 have the same length.  At 640 x86-64 has `st_blksize`, a power
of two from 512 to 16 MiB; ia64 has a time there.  ia64's layout is from
memory with nothing to check it against, so it's refused rather than read.

"Make sense": a known file type, nanoseconds under a billion, an absolute
name, a size and block count that aren't negative.

- The name comes from slice 0, never from the line in `biggielist.txt`: the
  numbers can have gaps, and a line over 510 bytes takes two.
- A line of `biggielist.txt` that no slice 0 has is `big_file_missing`: the
  file was gone or unreadable when Mondo came to it.
- The first empty slice without a suffix ends the file.  A slice missing
  before it, or a damaged one, ends it too, as `data_damaged`; what came
  before stays.  Later slices aren't written, since they'd be in the wrong
  place.
- The MD5 is over the plain file.  A leading `\` is dropped (`md5sum` puts it
  before odd names).  MD5 or length different: `mismatch`.  The file is kept;
  it may only have changed during the backup.
- A directory can be a "big file", with only a slice 0: it's made as one.
- A name under `/dev/`, however it's spelled (`//dev/sda`), or the NTFS flag,
  is a partition image: never
  written, listed (`partition_image`).  So a backup made with `-x` always
  ends with exit 4.

## Damage

- **A member's data** (CRC, length, a decompressor's exit status): that file
  is `data_damaged`, what could be read is kept with its metadata, and the set
  goes on, since the next header's place is still known.  Kept, because half a
  disk image may be all that's left of it; and it's on the report.
- **A header**, or a set that ends before its trailer: `set_damaged` with the
  offset, and the rest of the set is lost.  Every name in `filelist.N` not yet
  seen is listed (`after_damage`).  The next set follows.  No search for the
  next header: a file's own data can hold one that looks right.
- **A list**: a block that makes no sense is skipped and reported; one that
  can't be read further ends that list.  Both `list_damaged`.
- **A read error** is treated like damage at that place.

Some damage can't be seen, by Mondo and afio neither.  No checksum covers
these, and one flipped bit in them is restored as it stands, with exit 0:

- the data of the files afio stores uncompressed: those under Mondo's 3 KB
  limit, those with a suffix it doesn't compress, and all in a level 0 set.
  In the real backup that is about half of the files, 64 MB;
- the same in .lzma, and in a star set that isn't compressed;
- names, owners, modes and times in afio's headers and in slice 0.

So one note (`no_checksum`) in each run gives the number of such files and
their bytes, and `check` says "no damage found", not "sound".

Nor can it be seen that a file had just 65537 names ("afio sets").

Each whole set is compared with its `filelist.N`.  A name that isn't in the
set is `not_in_set`: the file vanished, or couldn't be read, or afio failed.
In a star set it can also be a socket ("star sets", above).
Under `/dev` it's only a note (`device_gone`, or `not_in_set` for a socket that star
named): the kernel makes those nodes anew at each boot, and some vanish during any backup.  A line that doesn't
start with `/` is a piece of a name with a newline (`newline_name`); Mondo can't
back such files up.  It's never taken for a file the set has, though one can
have that very path.  An empty line is such a piece too, of a name that ends in
a newline, and not the root; it has no path in the report.  Only in a list
without any whole path, which can be a user's own (`-J`), are lines without a
slash paths.  The real backup has one of each, and so ends with exit 4
because of the file with a newline that was put there on purpose.

## Decompressors

gzip is read here, with its CRC and length: the real backup has 17,531
compressed members, and starting a program takes several milliseconds.  The
others are programs:

| Suffix | Program |
|---|---|
| bz2 (Mondo's default) | `bzip2 -dc` |
| lzo | `lzop -dc` |
| lzma (3.2.2's `-Y`) | `xz -dc --format=lzma` |
| xz (the 3.3 snapshot's `-Y`) | `xz -dc --format=xz` |

Mondo has no zstd.  They're looked for in `/usr/bin`, `/bin` and
`/usr/local/bin`, not in `PATH`, and run with an empty environment but
`LC_ALL=C`, in `/`, with a memory limit for xz (256 MiB; its own highest level
needs 65).  A thread feeds the program, so it can't block against us.  It
gets nothing but its three streams, and no file name.

`xz` fails on zeros after its stream (run), so for .xz the zero tail is taken
off first: a stream ends in `YZ`.  .lzma's end can't be told that way; there
such a member ends as `data_damaged`, its data kept.

A stream may give 16 TiB (ext4's largest file), then it's damage.  A small
bomb can still take time and, in a file under a swap signature, space; the run
then stops at a full disk, inside the target.

holt's `lzma.rs` isn't included: it would save no program.  It's a decoder for
one block of known length held in memory.  Mondo's .lzma files don't say
their length, and .xz (3.3) and its LZMA2 would still need `xz`.  A bzip2
reader of our own would help far more, since bzip2 is Mondo's default: a
later step, behind the same `codec::open`.

The rescue image must have `bzip2`, `xz` and `lzop`: next section.

## In the rescue image

The Linux rescue image carries what a restore of a Mondo backup needs, so that nothing
has to be brought along (`bzip2` and `lzop`: the user, 2026-12-27).  The other six images
don't: a Mondo backup is of a Linux system.

| What | Where in the image | From |
|---|---|---|
| `bko-mondo`, static | `/usr/local/bin/bko-mondo` | `holt-bin/linux/`, beside bko-holt |
| the record of both programs | `/usr/lib/backotter/holt-mondo` | `holt-bin/linux/holt-mondo`, as it is |
| `bzip2`, `lzop` | `/usr/bin` | Ubuntu's packages, their signatures checked by apt like the other packages' |
| `xz` | `/usr/bin` | the base has it |

The packages' versions are in the layer's package list and in the manifest that ImgTest2
reads (`unpackers`), their licences in `/usr/share/doc/PACKAGE/copyright`.  `bko-mondo
--license` prints its own, as `bko-holt --license` does.

**One commit.**  `bko-mondo` includes parts of `holt/src`, and writes layouts that bko-holt
reads.  So the two go into an image from one commit only:

- `HOLT_CRATE=mondo testvm/holttest1d/build-holt.sh linux` builds it, and writes the commit
  and the SHA-256 beside it, in `bko-mondo.build`.
- `stick/img-refresh-holt.sh` puts it into holt-bin together with bko-holt.  Without a
  `bko-mondo` of the same commit it refuses before it writes anything.  So a new bko-holt
  can't leave an older `bko-mondo` beside it.  It writes the record of the two there,
  `holt-mondo`: the commit, and the SHA-256 of each program.
- The round's plan, `stick/img-lanes.sh` (before it starts a Linux build), the layer's build and
  a refresh each compare **both** files with that record, and the record with `COMMIT`.  They
  refuse a missing program, another commit, and a bko-holt or `bko-mondo` that was swapped
  alone, even if `SHA256SUMS` was written after the swap.  `img-publish` refuses an image
  whose provenance doesn't name both programs with one commit.
- `testvm/promote-bins.sh` takes both and the record along.  A folder without `bko-mondo` goes
  too: the script names it, says which image can't be built from it, and removes the other
  host's `bko-mondo` in that folder.
- `stick/img-xcopy.sh` brings the other host's pair to the image's, and writes the record from
  the image's own data.  With an image from before `bko-mondo` it leaves a whole pair that has
  the same bko-holt, and otherwise removes the `bko-mondo` there and says so.  Without a
  readable `provenance.json` it changes nothing in that folder and reports a failure.
- The image's own checks (`stick/linux/checks.sh`, `bko-mondo` and `unpackers`) compare both
  programs with the record, run `bko-mondo`, and pack and unpack with `bzip2` and `lzop`.

`bko-mondo` has no line in `bko-bin.sha256`, which `stick/img-one.sh` writes: that script is
an input of all seven images, and a change to it would have all seven built anew.  The
image's `provenance.json` names it instead (`bko-mondo`, `mondo_commit`).  For the same
reason `img-one.sh`, started by hand without `img-lanes.sh`, finds a bad pair only in the
layer's build, after it has moved the last image set to `prev-*`.

Both architectures are covered: `linux`, the amd64 image that a round builds, and
`linux-arm64`, which is built by hand with `BKO_ARCH=arm64`.  bko-backup's bundle needs
holt-bin's `linux-arm64/` too, so its refresh now wants an arm64 `bko-mondo` as well.

`testvm/mondo/stick.sh` with `IMAGE_ONLY=1` restores a backup with the image's programs
alone (mondo-testing.md, "In the real rescue image").

**Open**: img-refresh-rescue.sh takes a `bko-rescue` only with its tests passed at that
commit.  Nothing asks that of `bko-mondo`: no gate layer runs `mondo/`'s tests yet.

## Room

The files can take more room than they took on the old machine:

- **hard links** across sets come back as separate files (above).  Mondo closes a set
  when it holds 16 MiB, so a large backup has hundreds of them;
- **holes** in a file of up to 64 MiB in an afio set come back as zeros ("Holes");
- **data that two files shared** (reflinks) come back twice, and what btrfs or another
  file system had compressed comes back as the target keeps it.

The first one filled a disk: elementary OS 8, 608 sets, 9.7 GiB in use on a root file
system of 11.4 GiB.  Restored it needs 12.5 GiB (measured: "The count against a
restore").  So this is found out before the first write, in two steps:

1. **By the lists**, at once.  A set counts for each file system that it has names on, with
   the largest of three: 20 MiB (on nine real backups it was 18 to 22 on the average for
   `/`); as much as it is long (`/boot` needs this one: its few sets hold kernels and their
   initramfs, 41 MiB each on `rocky10-old`); and 16 MiB with a block and an inode for each
   name, since Mondo closes a set by the blocks its files have and counts nothing for a file
   that is in its inode.  Each big file counts its length, once on each file system that has
   a name of it: the blocks that slice 0 names were compressed ones if the source was ZFS or
   btrfs.  With 15 % more, does that fit into what `statfs` says is free, on each file
   system, and are there as many free inodes as names?  Then nothing more is asked.  That is
   the usual case, and takes a second or two at most.  It isn't proof: files that shrink a
   lot can take more than their set is long, up to 80 MiB in one set, and a directory that
   no list names is made besides.  Then the run may still stop at a full disk.
2. **By the archives**, where it doesn't.  Also where a list can't be read or is missing,
   and where all lists together have fewer names than Mondo's records say
   (`files-in-filelist`): such lists tell nothing.  A set whose list is empty counts for
   every file system.  The whole backup is read as `check` reads it, and each file goes
   through the same code that would write it, into a count of blocks instead of a file.
   stderr says why nothing is written yet.  It takes as long as `check`: 66 s for elementary
   OS 8, whose `unpack` took 87 s.

**What the second step counts**, in blocks of each file system's own size:

| | About | At least | At most |
|---|---|---|---|
| a file's data, without the holes that `unpack` makes | yes | yes | yes |
| the map of its blocks, on ext2 and ext3 and on an ext4 without `extent` | the full one, for the blocks it has | no | as if it had no holes |
| the list of its pieces elsewhere, for a file with holes | no | no | a piece for each block |
| a directory, or a symbolic link of 60 bytes or more | one block | no | and two entries for each name |
| an inode | on XFS and JFS, which make them among the data: 512 bytes, or what the layout says.  F2FS: a block.  NILFS2: 256 bytes.  btrfs and what isn't known: 1 KiB | on XFS and JFS 256 bytes, or what the layout says; on F2FS a block | on NILFS2 512 bytes, on btrfs and what isn't known 4 KiB |
| attributes and ACLs that don't fit the inode | no | no | blocks of their own |

- An ext4 can keep a file of up to 1 KiB in its inode (`inline_data`).  With a layout it is
  known whether it does; without one such files are left out of "at least".  F2FS keeps one of
  up to 3692 bytes in the block of its inode; "at most" has a block more for it.
- FAT has no holes and no links: a file counts its length there, and each name is a copy.
- A path that comes twice counts once.  A file counts as long as one of its names is left:
  when a later set replaces one of two, the data stay.
- What `unpack` doesn't make isn't counted ("Things in the way"), in the order in which it
  comes: what is below a symbolic link or a file, and what would take the place of a mount
  point or of a directory with something in it.  With `-I "/bin|/usr"`, where `/bin` is a
  link into `/usr`, Mondo saves its files twice, and they come back once.  A directory that
  the backup lacks and `unpack` makes is counted.
- A hard link whose file is on another file system is a copy, and counts as one there.  One
  whose file is nowhere on the target counts only if it has data of its own.
- A second name of a big file is a link, but where the first came out damaged or with
  another MD5 it is written in full, and counted.
- A file system that is mounted at two places of the target is one, by its device number:
  what goes to both is added up, and its free room counts once.
- A run of zeros counts at once, however long it is.  A crafted set can say 2^62 bytes, with
  a swap signature so that they get no holes.

So there are three answers for the bytes:

| | |
|---|---|
| "at least" is more than there is | `unpack` refuses [`no_room`], and has written nothing |
| "at most" and 3 % more fit | nothing is said |
| in between, or a file system that packs data, shares them (btrfs) or finds room later (NILFS2) | `unpack` says so on stderr and goes on.  A dry run has a note, `little_room` |

**A btrfs is never said to be too small**, and to be large enough only when even "at most"
fits, without an eighth of the free room, 3 GiB at the most, that its own tables may take.  Its
text says why: "It can't be told beforehand: a btrfs can compress files, and then they take
less; and what its own tables will take isn't known either".  On NILFS2 8 % of the free room
is kept back in the same way, for its cleaner.

**Inodes** are counted beside that: each file, directory, link and device once for all its
names, against the free ones that `statfs` names.  ext4 has a fixed number of them, and a
disk with very many small files can run out of them first; the copies of split hard links
need more than the source had.  Too few for certain is `no_room` too, and a larger disk
doesn't help by itself: bko-holt's `--fit` keeps the number.  The remedy is a file system
made by hand with `mkfs.ext4 -N`, with a tenth more than needed, and `unpack --target` into
it.  btrfs and FAT have no such number and say 0, which isn't compared; nor is F2FS's, which
is only its free blocks once more.  On a tmpfs each further
name of a file takes one more (run), and counts.

A test puts 6000 made up members, in any order and on two file systems, through the count
and through the code that writes, and compares the inodes and the blocks after each of
them (`what_is_counted_before_is_what_is_made` in `write.rs`).

A file system that says it has 0 blocks doesn't say how large it is (a tmpfs with `size=0`
has no limit).  It is tried.

**The count against a restore.**  Unpacked for real, on 2026-12-24, by `statfs` before and
after; the numbers are KiB:

| | About | At most | Taken | Inodes counted and taken |
|---|---|---|---|---|
| `deb`, `/`, ext4 | 1,936,672 | 1,939,654 | 1,937,044 | 42,409, 42,409 |
| `deb`, `/boot`, ext4 | 93,572 | 93,595 | 93,576 | 346, 345 |
| `ubuefi`, `/`, ext4 | 5,823,312 | 5,833,748 | 5,825,324 | 142,247, 142,247 |
| `ubuefi`, `/boot/efi`, FAT | 6,284 | 6,285 | 6,284 | none |
| `rlvm`, `/`, XFS | 2,043,254 | 2,047,563 | 2,015,436 | 49,677 |
| `rlvm`, `/boot`, XFS | 389,988 | 390,016 | 390,008 | 384, 384 |
| 75,402 files of 100 bytes, XFS | 341,019 | 346,194 | 344,056 | 75,782 |

On XFS a small directory and a short symbolic link are in their inodes, so "about" can be
too much: 1.4 % for `rlvm`.  Where an inode is counted and not taken, it was there
(`lost+found`).  The last row is what the count was wrong about before: 294 MiB, where
inodes and directories take 42 more.  Such a backup "fitted" into 309 MiB, and filled them.

A second backup of elementary OS was counted by `check --layout` and then restored onto a
disk 2 GiB larger, as the page says: 12.48 GiB counted for `/`, 12.50 GiB in use after the
restore.  The count took 75 s.  Four more systems whose files were counted to fit did fit,
and started: `zorin18-ext4`, `neon24`, `mx25` and `mint22-ext4`.  (These five by the count
before 2026-12-24, which had no "at most".)

The refusal names the file system, the bytes needed and free, the reason, and what
helps.  With `--layout` that is a disk larger by so much and bko-holt's `--fit` for it,
if there is one (mondo-layout.md, "Room"):

```
bko-mondo: the files don't fit on / (ext4 on data/root): they take about 12.5 GiB
(13396553728 bytes), and 11.4 GiB (12280414208 bytes) are free.  That can be more than
on the old machine, since a file with several names (hard links) comes back as one file
for each of Mondo's sets that has a name of it.  What to do: restore onto a disk that
is at least 2 GiB larger than the old one, with `--fit vda=fill-lv` in each `bko-holt
load` command: / gets the new room.  Nothing was unpacked
```

(One line there.)  Where only "at most" is too much, the bytes read "about 333 MiB (349203456
bytes), and up to 338.1 MiB (354502876 bytes) with their directories and attributes".  By then `load` has erased
the disk.  Who wants to know before that runs `check --layout FILE`, which counts the same
way and compares with the layout's file systems.

**What a new file system holds.**  `check --layout` has only the records: the size of each
device, and `df`'s total where it fits the layout (85 to 100 % of the device).  A new and
empty file system has less than that total, and by "they fit" a disk is erased.  So this is
taken off (`new_holds` in `layout/room.rs`):

| | Without a row of `df` | With one, or without |
|---|---|---|
| XFS | its log: 1/2048 of the device, but 64 MiB at least, as `mkfs.xfs` makes it today | 2 % for its trees (with blocks of 1 KiB 8.2 %), 8192 blocks or 5 % that it keeps to be able to write when it is full, and 5 MiB |
| ext4 | the journal as `mke2fs` makes it, the inodes, 1 % and 1 MiB | 4096 blocks or 2 %, which it keeps from root too and doesn't tell |
| ext2, ext3 | the same; ext2 has no journal | 1 MiB |
| FAT | 2 % | one cluster, for its root |
| btrfs | half of all, if data are kept twice | an eighth, 3 GiB at the most |
| F2FS | nothing | the segments that its cleaner keeps, and 3 % for its tables.  From knowledge of `mkfs.f2fs`; `df` counts both as room |
| NILFS2 | nothing | 8 % |

`df`'s total counts only as far as the first column allows: an XFS made years ago can have a
log of 10 MiB, and the new one has 64.  Measured on new file systems, on 2026-12-24, with
mkfs.xfs 6.13.0 and mke2fs 1.47.2; in MiB:

| | `df`'s total | Free when new | Taken as |
|---|---|---|---|
| XFS, 512 MiB | 448 | 413.5 | 411.6 |
| XFS, 1 GiB | 960 | 909.3 | 903.8 |
| XFS, 2 GiB | 1984 | 1913.7 | 1907.3 |
| XFS, 5 GiB | 5056 | 4926.9 | 4917.9 |
| ext4, 512 MiB | 487.2 | 487.1, and one file took 476 | 477.5 |
| ext4, 1 GiB | 973.4 | 973.1, and one file took 957 | 957.4 |

34 such file systems of 64 MiB to 2 TiB are in the test.  And on eleven small ones as many
files were written as "they fit" allows, 100 bytes to 40 KB each, and all went in.  How many
inodes there are is the layout's number, less 12 that the file system has itself; without
one, what `mke2fs` makes for a device of that size.

**What "it fits" rests on**, since a disk is erased on it: the numbers of the table are
upper bounds for ext2, ext3, ext4, XFS and FAT, and the 3 % are for what the file system
itself adds.  For btrfs, F2FS and NILFS2 all numbers are from knowledge, not run.  One
measurement goes with them: 303,000 files copied onto a new NILFS2 took 7480 MiB, and 7752 on
the source.  Two kinds can take more: an ext4 with `bigalloc` gives a file whole clusters, 64
KiB as a rule, and an XFS made with `-n size=64k` gives a directory such blocks.  No layout
from Mondo's records has them, so that is only for a target that was made by hand.

## Running out

The file systems were large enough by the count ("Room"), but that is no promise: the quick
count can be too low, and what was too close to say is tried.

ENOSPC, EDQUOT, EROFS and EIO on the target stop the run at once, exit 1,
with the path being written and the file system it's on.  The report still
comes, with what had failed until then, and says that the rest wasn't tried.
EFBIG (a file over 4 GiB on FAT) is that file's failure alone: the part
written is removed, and it's `not_created`.  An attribute too big for its
file gives ENOSPC on ext4 and btrfs, like a full disk; with 1 MiB or more free
it counts as that attribute's failure.  A failed
`syncfs` is exit 1 too: the files may not be on the disk.  It reports the
write errors since its descriptor was opened, which is why step 1 opens them.

## Memory

Nothing is sized by a number in the backup without a limit.

| What | Limit |
|---|---|
| gzip | the 32 KiB window, 64 KiB buffers |
| a name, a symlink target | 4 KiB |
| star's pax records for one file | 16 MiB |
| a sparse file's map | 4 Mi entries, 64 MiB |
| one block of an attribute list | 16 MiB |
| `filelist.N`, held for the comparison | 256 MiB and 4 Mi names (real: 130 KB) |
| the target's `/etc/passwd` and `/etc/group` | 16 MiB each |
| afio's links in one set | grows with the set's entries of link count over 1, whose headers aren't compressed |
| a star set's paths, for its links | 256 MiB, about 200 bytes and the path a member: over a million usual ones |
| directory times, star's ACLs and the names each file has now | 512 MiB; about 100 bytes and its path a directory, 430 and the path a file, 180 and the path another name.  `check`: 128 MiB, names only.  Beside that 16 MiB for the paths that weren't in their set |
| the report's two lists | 128 MiB each; more are counted, and the report says so |
| the files that "Room" remembers, and their paths | 4 Mi; `unpack` had 344 MB in all with 4.3 million files, and 28 MB with 400,000.  Those after them count as files of their own, and not as certain.  Freed before the first write |
| the files of one set whose other names "Room" knows | 1 Mi, in the number above.  A link to one after them counts as an empty file, unless it has data |
| xz | 256 MiB, its own limit |

A usual system needs a few MB: the real backup's `check` and `unpack` both
stayed under 11 MB.  A directory time or ACL that doesn't fit is
reported by path, and so is a link whose file can't be told any more.

## FAT

FAT keeps no owner, mode, link or xattr.  On a file system of that type
(`statfs`), an owner or mode that can't be stored is one note for the file
system, not a line a file (`file_system_limit`), and times are compared to
2 seconds.  A hard link becomes a copy ("Hard links").  A symbolic link, device or xattr that can't be made there is
`not_created` or `xattr` as anywhere.

**SELinux labels on an ESP.**  With SELinux the kernel shows one label for everything on a FAT,
`dosfs_t`, which it takes from the policy at each mount.  Nothing of it is on the disk.
`getfattr` sees it, so Mondo's list has it for each path, and FAT refuses it.  `unpack` then
has a line for each path, and ends with exit 4 and "the restore is incomplete".  Seen on
`fedora44-uefi`, 12 of them:

```
  /boot/efi/EFI/fedora/grub.cfg: security.selinux: Not supported (os error 95) (set 0)
```

Nothing is missing there: the restored system shows the label again as soon as it mounts the
ESP (from knowledge; the comparison reads the ESP without SELinux).  Another attribute on FAT
would be a real loss, though Linux's FAT has none (from knowledge).  Open: "Open points", 4.

## The report

Text goes to stdout: each incomplete path with its reason, the notes, the
counts, and a last line that says how it ended.  Progress and errors go to
stderr, one line a step and at most one in two seconds within it.  Names are
printed with control characters, bytes that aren't UTF-8 and backslashes
escaped, so a file name can't forge a line, in a refusal neither.

With `--layout`, and if the run came to its end, the open points of the layout
whose outcome only the restored system shows come before the last line: those
of the levels `start` and `loss` (mondo-layout.md, "Levels").  They are the ones
worked out now, with their values:

```
Check these now:
  ext4 on vda1, vda3: block size 4096, inode size 256, features has_journal ...
      if wrong:  the system doesn't start if its GRUB or its kernel can't read
                 one of them
```

They are in the report alone, never in the target, and change neither what is
restored nor the exit status.

`check --layout` has a line for each file system of the layout, and what to do where
the files don't fit for certain.  Of the real deb, and as it is for elementary8, whose
numbers here are from the record of the restored system:

```
Room for the files:
  / (ext4 on vda3): the files take about 1.8 GiB, and it holds 12.8 GiB: they fit
  /boot (ext4 on vda1): the files take about 91.4 MiB, and it holds 926.3 MiB: they fit

Room for the files:
  / (ext4 on data/root): the files take about 12.5 GiB, and it holds 11.4 GiB: they don't fit
  /boot/efi (vfat on vda1): the files take about 17.3 MiB, and it holds 277.4 MiB: they fit
  That can be more than on the old machine, since a file with several names (hard links) ...
  What to do: restore onto a disk that is at least 2 GiB larger than the old one, with ...
```

With `--json`, stdout holds exactly one document.  Every document has:

| Field | |
|---|---|
| `format` | `bko-mondo-unpack`, `bko-mondo-check` or `bko-mondo-error` |
| `schema` | 1; a new field doesn't raise it |
| `version` | bko-mondo's |
| `generated` | UTC, RFC 3339 |
| `exit` | the exit status |

The first two formats also have:

| Field | |
|---|---|
| `dry_run` | true or false |
| `target` | a string; null for `check` |
| `media` | `count`, `serial`, `made`, `sets`, `big_files`, `attribute_lists` |
| `stopped` | null, or why it ended early |
| `counts` | as `report::Counts`; `no_checksum` and `no_checksum_bytes` are the files whose data have none; null for a dry run |
| `incomplete`, `notes` | each `{"items": [...], "unlisted": N}` |
| `check_now` | the points above, as in the layout's `mondo.open`; null without `--layout`, in a dry run and in one that stopped |
| `room` | `check --layout`: for each file system of the layout `mounted_at`, `also_mounted_at` (a list, nearly always empty), `on` (`ext4 on data/root`), `needs_bytes`, `needs_at_least_bytes`, `needs_at_most_bytes`, `holds_bytes`, `needs_inodes`, `holds_inodes` (null where there is no limit), `fits` (`yes`, `no`, `unsure`), `fit` (the words for `--fit`, or null), `larger_by_bytes` and `remedy` (both null where they fit).  Else null |

`larger_by_bytes` is how much larger than the old one the disk has to be, the number that `remedy` has
in words, so that a program needn't read it out of the text.  It counts only together with `fit`: the
new room has to go to that file system.  It is null where the files don't fit, too, if a larger disk
alone doesn't help: `fit` is null, or the file system lacks inodes ("Room").

An item is `{"code", "path", "path_hex", "set", "text"}`.  `path` is absolute,
as on the source; where it isn't UTF-8 the bad bytes are U+FFFD and `path_hex`
has the exact bytes in hex, otherwise null.  Something unknown is null, never
left out.  The codes are `report::Code`'s names; one keeps its meaning.

`bko-mondo-error` has `code` and `text` and is what exits 2 and 3 give.

`check` and `unpack` give the same damage the same `code`, `path`, `path_hex` and `set`; the `text` can
differ.  `check` can also name damage that `unpack` doesn't meet: in a partition image, and in a second
copy of a big file with several names (mondo/README.md, "For programs").

`layout` and `systems` have formats of their own, with the common fields above: mondo-layout.md,
"Command line" and "What the user sees".

## Modules

**Shared**: `entry` (paths, entries, `show`), `source` (positioned reads, safe
opens on the media), `report` (codes, items, limits, exit statuses), `set`
(the `SetReader` and `DataSink` traits), `codec` (names, magic numbers,
finding programs), `json` (holt's, by path), `md5`, `progress`.

**The readers.**  No writes to a file system.

| File | Part |
|---|---|
| `gzip.rs` | `Gunzip` |
| `child.rs` | the decompressor programs |
| `codec.rs` | a compressed stream, by gzip or a program |
| `afio.rs`, `star.rs` | the two `SetReader`s |
| `slices.rs` | slice 0, and `copy` |
| `lists.rs` | file, xattr and ACL lists |
| `media.rs` | `Media::open`, the records, the refusals about media |
| `check.rs` | the whole of `check`; what the media alone show (`known`) and the comparison with `filelist.N`, which `unpack` uses too |
| `room.rs` | how much room the files need, by the lists and by the archives; `unpack`'s question before it writes |

**The target.**  No knowledge of Mondo's formats.

| File | Part |
|---|---|
| `sys.rs` | every system call; all of the `unsafe` |
| `target.rs` | the refusals about the target, contained opens, `sync` |
| `write.rs` | objects, data, holes, things in the way |
| `links.rs` | the names each file has now, and what is known of it; `check` uses it too |
| `meta.rs` | lists, ACLs, directory times |
| `ids.rs`, `acl.rs` | names to numbers, ACLs to the kernel's form |
| `unpack.rs` | the order, big-file links |
| `render.rs` | text and JSON |
| `cli.rs` | arguments, exit statuses |

Where they meet:

- `Media::open` gives everything about the backup.  `Media::list` opens an
  attribute list, `lists` reads it.
- `Media::reader` gives a `SetReader`.  It's used instead of `set::open`,
  since star needs the file list for names that were cut.  `step` gives an
  `Entry`; for a file, `write::put` makes it and calls `data` with its sink.
  A `SinkError` comes back through `DataError::Sink` unchanged, so a reader
  never decides what a full disk means.
- `Step::Skipped` can come just before the `Entry` of the same file (star, an
  ACL that can't be used): the file still follows.

## Tests

Fixtures in `mondo/tests/fixtures`, under 300 KB together, each with the
command that made it in a `README`:

- afio's own output, with Mondo's options but `-b 5120`: every file type but
  devices, a link group, an empty file, a real `x.z`, a file with a name that
  has a tab and a byte that isn't UTF-8, uid over 65535 and a time in 1960
  (070727), one archive for each of gzip, bzip2, lzma, xz and level 0.  One
  has a tail of zeros made with a compressor whose second pass is shorter;
- star's: sparse files (a hole at the end, all hole, more than 21 regions),
  long names, xattrs with NUL and newline, ACLs with names, the C locale's cut
  name, bzip2 under a `.gz` name;
- cut from `rlvm`: what the first try left behind two star sets, and set 0's
  entries for `/` and `/boot`, in the archive and in both lists;
- slice 0 from the real backup (736 bytes), made ones for arm64 and i386, an
  ia64-shaped one that must be refused;
- lists from getfattr and getfacl with every escape;
- whole small backups, on one medium or two, are put together by the tests
  themselves, from these archives.

Kinds of test:

- **Against the makers**: afio's and star's archives unpacked here and by the
  program give the same tree.  Skipped, with the reason printed, where the
  program isn't installed; `BKO_MONDO_AFIO` and `BKO_MONDO_STAR` name one.
  Where afio itself falls short the test allows for it: it never sets a
  symbolic link's time, and it sets the mode before the data.
- **The program** (`tests/cli.rs`): whole backups through both commands, with
  the exit statuses, the JSON, the refusals, damage, a full target and paths
  that lead out; and a tree through afio and back.
- **Hostile input**: each parser gets its fixtures cut at every length and
  with bits flipped, as holt's `d9.rs`: no panic, no hang, no big allocation.
  Whole media with `..`, absolute links, a link then a file through it, a
  device in a file's place.
- **Writing**: in `unshare -Urm --map-auto` on a tmpfs, which gives real
  foreign owners, capabilities, ACLs, FIFOs and nested mounts here (run).
  Device nodes and `trusted.*` are refused there, which tests the report; they
  need a real root on the farm.  With no user namespaces the test skips and
  says why.  tmpfs takes `ENOSPC` tests too (`size=`), and a second one at
  `/boot` the links that can't be made.  FAT's and ext4's limits on links are
  played by `sys::make_link` itself.
- **Room** (`room.rs`, `layout/room.rs`, `media.rs`, `tests/cli.rs`): a file in the target
  takes the blocks that were counted for it, for each way there is to write one, and 600
  made-up files agree with a map of their blocks, for blocks of 512 bytes to 64 KiB; links
  within a set, across sets, across file systems and of big files; a path that comes twice,
  and one whose file has another name; two file systems, and one that is mounted twice; what
  inodes, maps, attributes and names take on each kind; a hole of 2^62 bytes; a file system
  that says 0.  Lists that are missing, empty or too short.  On a tmpfs that is too small
  nothing is written, on one with little to spare it's tried and said, and with plenty the
  sets are read only once.
- **Holes** (`write.rs`, `slices.rs`): which ranges are given back, once each and only
  those that were passed over; past 8192 of them; a file system that can't do it and one
  that fails; the map of ext2 and ext3.  On a real file
  system it is a test by hand: `BKO_MONDO_HOLES_DIR=DIR cargo test --lib
  on_a_real_file_system -- --ignored --nocapture`, where DIR is an empty directory on a file
  system with 3 GiB and nothing else going on.
- **What goes wrong late**: a sync that fails, an attribute that finds a full
  file system or only a full inode, and a mode stored otherwise than it was
  set (a run without `CAP_FSETID`, where the kernel drops setgid and says
  nothing).
- **The real backup**, when `BKO_MONDO_MEDIA` names it: `check` finds just the
  three known names (`tests/real_media.rs`).  The `unpack` is compared by hand
  with `fsmeta.py`'s record of the source: "Results".

The farm's cells are in mondo-options.md, "Testing".  The first restores judged
on the farm, those of stage 2, were approved by the user on 2026-12-24, those of stage 3
on 2026-12-25.  Any new restore output needs approval again.

## Results

2026-12-22, on an arm64 machine, the release build, from a RAM disk to ext4.
The backup is the one of "The trial by hand" in mondo-options.md: 101 afio
sets of 2.2 GB unpacked, one big file.

- `check`: 9.6 s, exit 4 for the file with a newline in its name, which is
  two items; 9 split links and one vanished device as notes.
- 15,935 files, 64 MB of the 2.2 GB, have no checksum: one more note.
- `unpack` in a user namespace with 65536 ids, onto a bind mount: 14 s.  Of
  afio's own table of contents, 42,757 paths, all came back but 173 device
  nodes, which a namespace may not make; each is on the report.
- With only the caller's own id mapped, 193 owners and 8 ACLs were refused as
  well, each on the report, and no setuid bit was left on a file with the
  wrong owner.

Compared with the source's record, outside `/dev` (42,359 paths in both):

| | Differences |
|---|---|
| owner, group, type, link target, xattrs, ACLs, capabilities | none |
| the big file: SHA-256, MD5, mtime and atime with nanoseconds, owner, mode | none |
| contents | 5 files the running system wrote after Mondo read them: 3 logs, a DHCP lease, the random seed |
| mode | `/proc` and `/sys`: the backup has them mounted |
| mtime to the second | 14: those 5 files, timesyncd's clock and 8 directories in use at the time |
| fraction of the mtime | lost, as afio has none |
| atime | not in the backup |
| hard links | the 9 split ones |
| holes | 2 small files came back full; the 200 MB sparse one has its 4 KB again |
| inode flags | the one immutable file |

Missing are 17 paths: the newline file, a device node (above), and 15 that
aren't in Mondo's own list (mount points, `/tmp`, Mondo's working files).

The tests pass with Rust 1.85.1 (Debian 13's) and 1.94.1.

### On the farm

The same day, the final code, built for x86-64, as real root in throwaway
VMs on chopin.  Four backups, all made by Mondo 3.2.2 itself:

| Backup | Media | `unpack` | Compared with the source |
|---|---|---|---|
| gzip, afio, the whole system (the trial's) | 1 | 14 s | as above, and the 173 device nodes are there |
| bzip2 (Mondo's default), afio, the whole system | 6 | 77 s | same |
| bzip2, star, `/etc /srv /usr/lib /var/lib` | 12 | 41 s | same, with nanoseconds kept |
| lzop, afio, `/etc /srv /usr/share` | 7 | 7 s | same |

- Each ends with exit 4 for the file with a newline in its name, and nothing
  else.  The media were given in reverse order.
- The first one was restored whole: `bko-holt load --through mount`, `unpack`,
  `--only boot`, `--only close`.  It booted: systemd `running`, no failed
  units, `dpkg --verify` clean.  The six wrong owners of the trial by hand
  are right.
- The second one with `/boot` on FAT: the contents are the same, a note says
  what FAT doesn't keep, and `/boot`'s own time is on the report.
- All 206 tests pass as real root.
- star 1.6 no longer knows the `-xattr` Mondo 3.2.2 passes, so that backup
  was made through a wrapper that passes `-xattr-linux`.

### Two more systems

On disks made by `layout`.  The same day, `ubuefi` and `rlvm`, each into file systems that
`bko-holt load` had made on a blank disk from the layout of `bko-mondo layout`
(mondo-layout.md, "Restored for real"):

| Backup | Sets | `unpack` | Target |
|---|---|---|---|
| `ubuefi`: Ubuntu 24.04, UEFI, afio + gzip | 166 on 1 medium | 53 s | ext4, and FAT at `/boot/efi` |
| `rlvm`: Rocky Linux 10, star + bzip2, SELinux | 96 on 1 medium | 131 s | XFS on LVM, XFS at `/boot` |

Both booted: systemd `running`, no failed units.  Rocky enforced SELinux with no
denial in its journal.  Compared with the sources' records, outside `/dev`,
only these differ:

- files the running systems wrote after Mondo had read them, and the times of
  their directories;
- `/proc`, `/sys`, `/run` and Mondo's own work disk at `/mnt/work`, which were
  mounted: the backup has what the mounted file system had ("Mount points");
- paths that aren't in the backup: `/tmp`, what is in Ubuntu's `/run`, the file
  with a newline, one made after the backup;
- hard links whose names are in different sets: 128 paths of `rlvm`, 9 of
  `ubuefi`;
- what Mondo doesn't store: inode flags, holes in small files (`ubuefi`, 15),
  and with them a few block counts.

Below `/dev` the source's record has what the root file system has under devtmpfs, and the
backup the running system's nodes.  A maker's image can have stand-ins there (`rocky9`): an
empty file `/dev/null`, and links `fd/0` to `fd/2` for `/dev/stdin`, `stdout` and `stderr`.
They come back as the device and as links to `/proc/self/fd/0` and so on.  That does no harm,
since devtmpfs is mounted over them.

openSUSE Leap 15.6 keeps the cache of libblkid in `/dev`, so that it goes with each shutdown:
`/etc/blkid.conf` has `CACHE_FILE=/dev/.blkid.tab`.  Mondo saves it, and the one before
(`.blkid.tab.old`), as the regular files that they are.  They come back in the root file
system's own `/dev`, where devtmpfs hides them.  `judge.py` allows these two names only, and
only if `/dev` was a devtmpfs, the set's own `blkid.conf` puts the cache there, every line in
the file is one of libblkid's, and what came back is byte for byte what the set has, `root`'s
and with mode 644.

Everywhere else owners, modes, ACLs, capabilities, SELinux labels and all other
attributes are the same, the root directory's too.

One more difference of this kind is there on btrfs (2026-12-24, seen on `debian13-sv`):
**the time of a place where something was mounted by hand**.  Where somebody
had mounted a subvolume at `/srv/byhand`, the backup has the owner, the mode and the time of
that subvolume's top, and `unpack` gives them to it.  Mondo never saw the directory below it.
`load` makes that anew, and the restored system, which doesn't mount the subvolume, shows it:
empty, of the time of the restore, `root`'s and with mode 755.  The report can't say so, since
the backup doesn't know.  At a place that `load` passes over, since the backup has the files of
that subvolume from its own place too, nothing is mounted: `unpack` makes the directory
with the owner, mode and time of the subvolume's top, and the second copy of the files in it.
A file with several names has them in two subvolumes then, so the names there are copies
("Hard links").

`rlvm`'s report said more than was true, now fixed: three sets were called
damaged for the old bytes behind them ("Sets that star wrote twice"), though each
of their files came back right, and the root's name in the two lists of set 0 was
`bad_name`.  Star's own records had given the root all it should have.  An afio
backup of such a system would have lost the root's attributes, its SELinux label
first of all.

The program before and after that fix, on an arm64 machine: `check` of all six
backups differs for `rlvm` alone, which now has the newline file as its only
fault (two items, exit 4), and notes about the old bytes and a device that was
gone.  `unpack` of `rlvm` and of the first backup in a user namespace gives the
same trees: every path, content, owner, mode, time, link and attribute.

The same evening, on x86-64 as real root, the final code restored `ubuefi`,
`rlvm` and the first backup (Debian 12) onto blank disks again, and all three
booted (Rocky with SELinux enforcing, no denial).  The only faults reported are
the newline file's two items.  `ubuefi` and `rlvm` came out as the first time,
but for the block counts of two files.  The first backup differs from its
source only in the kinds of things listed above, and in two of systemd's
temporary directories under `/var/tmp`, gone from the source by the time its
record was made.

### btrfs, F2FS and NILFS2

Stage 3 of mondo-testing.md.  Its six cells restored such systems, and each started: systemd
`running`, both Fedoras with SELinux enforcing (seen).  Five pass; `zorin18` differs by one
journal, where the source's own disk is behind (mondo-testing.md, "Stage 3: what came out").
That was the program from before the review of 2026-12-24, which changed nothing that `unpack`
writes.  **The user approved the output on 2026-12-25.**

- `unpack` writes to them as to any other file system; the subvolumes are made and mounted
  by `load`.  Only the refusal of a wrong subvolume and the numbers of "Room" are new.
- **The SELinux user of what the boot stage writes anew** (both Fedoras, seen).  `load`'s boot
  stage makes the initramfs images again, and the loader entries in `/boot/loader/entries`.
  They are new files, made in a rescue system without SELinux, so they have no label, and
  `setfiles` gives them the policy's: `system_u:object_r:boot_t:s0`.  Three images and three
  entries had `unconfined_u:object_r:boot_t:s0` on the source, as whatever `root` installs in
  a session has.  The type is the same, and by that the targeted policy decides (from
  knowledge).  Files the stage doesn't write anew keep what they had, the kernels beside them
  `unconfined_u` too.  Any restore by `bko-holt` on such a system does this, not only Mondo's.
- **The same of GRUB's own files on a BIOS system** (`rlvm`, Rocky 10, seen 2026-12-27).
  There the stage runs `grub2-install`, which writes its modules and translations again: 300
  files in `/boot/grub2/i386-pc` and 43 in `/boot/grub2/locale` had `unconfined_u` on the
  source, and have `system_u` now.  Their bytes, modes and owners are the same, their times
  new.  `grubmeta.rs` leaves a label that is there as `setfiles` set it.  `judge.py` names
  this only for a file with all of this:
  - it lies in the directory of the platform that the log has a `grub2-install` for, or in
    `locale` or `fonts`.  With a NILFS2 in the layout `load` runs that through a script, which
    counts too;
  - the restored system's GRUB package has it with these bytes, or it is one that
    `grub2-install` makes itself, such as `core.img`;
  - it has the source's bytes;
  - it is from before the backup on the source, and now has a time between the end of `unpack`
    and the copy of `load`'s log, which comes after GRUB.  The end of `unpack` is the time of
    its output, `restore/unpack.out`.  So a file that `unpack` left without its own time isn't
    taken for one of GRUB's.

  Anything else is a difference: `grub.cfg`, `grubenv`, a file of the user's own, another
  user or type, and a module whose bytes changed because the package was updated since.
- What Mondo saved from mounted file systems of the kernel's, `rpc_pipefs` and `mqueue`, comes
  back as files: "What the kernel shows in a mount".
- The labels of an ESP can't be set, and need not be: "FAT".
- The property `btrfs.compression` is in Mondo's attribute list (real, `debian13-sv`).  The
  lists come after all files, so from an afio set the files are packed as the mount options
  say, and the property holds for what is written later.  star's own come earlier: below.
- Which files btrfs packs isn't as on the source, though the mount options are: that goes by
  the kernel that writes.  The contents are the same (seen; the numbers are in
  mondo-testing.md, "Stage 3: what came out").
- NILFS2 has no attributes and no ACLs.  Its lists have none, and that is no loss.
- `chattr +C` is an inode flag, which no archive has: lost, as all of them.

### Changed on 2026-12-24

A restore writes two things differently.  The user decided on both on 2026-12-24.  The
output was compared by `fsmeta.py` in VMs ("Holes"), and the user approved it the same day.

1. On XFS the zeros that `unpack` passes over in a long file, and star's own holes, are
   holes at the end, not extents that nobody wrote.  That goes for the last block of a file
   too, where the file ends inside it.
2. A big file from ext2 or ext3 whose block count shows a hole behind the file system's own
   blocks gets its holes back.

Nothing else changed that is written.  (Stage 3 adds a refusal, for a btrfs that shows
another subvolume than the layout has: "Refusals".)  The three trial backups were unpacked
by the program before and after, as root on Linux 6.19 (arm64): the Debian 12 one and
`ubuefi` onto ext4, `rlvm` onto XFS.  Their 42,757, 142,267 and 51,647 paths are the same in
names, types, contents (`sha256`), length, blocks, holes, owner, mode, times, links, link
groups and every attribute, and so are the reports, but for the new words of the note
`made_sparse`.  None of the three has a file that the two changes are about. They were
unpacked again, by the program before and after the last block of a file was rounded up and
the count of "Room" was redone: identical trees and reports (but for the time and the
directory's name in them), and the same number of free blocks and inodes, but for one block
of `ubuefi`'s `/`, the file system's own.

### Changed since the first approval

Since commit 8b85a1bb a restore writes three things differently.  The user
approved all three on 2026-12-22.

1. What the lists have for the root under an empty name is applied to `/`.  It
   was refused before.  An afio backup of a system like Rocky 10 would have lost
   the root's attributes.
2. star's ACLs in XFS's form are set at the end.  Before, a directory's default
   ACL was there first, and on XFS all that was made in it later got entries the
   source never had, with exit 0.
3. On XFS an ACL that has to follow the mode really does.  Before, the list's
   second form of it undid that, while the report said it had been done.

2 and 3 were run on 2026-12-22 as real root on XFS (Linux 6.12, arm64), before
and after the change, on small made-up sets with the record of a real directory
of `rlvm`.  For `rlvm` itself nothing changes: its two directories with a default
ACL are empty.  Restored whole there, before and after, its 51,648 paths are the
same in contents, owner, mode, times, blocks, links and every attribute, and the
attributes, `security.*` and XFS's `trusted.*` too, are the source's.

Not proven yet: other `trusted.*` attributes than XFS's; a star set with a file that had no
`btrfs.compression` in a directory that has it (star stores that of the directory, it is set
before the files are made, and they may take it over: from knowledge of btrfs, not run.  On
`debian13-sv` a directory and its file both had it, and have it again: seen); xz sets
made by Mondo (its lzma ones were on `debian13`); star 1.5's own sets; other distributions and Mondo
versions; i386's slice 0 from a real machine.

## Open points

1. Exit 4 for one vanished file under, say, `/var/cache`: right by the rule
   that nothing is silent, but it will be common on a backup of a busy system.
   If it proves too common, bko-rescue can show `not_in_set` apart; the exit
   status should stay.
2. ia64, and slice 0 from Mondo before 512-byte names: refused until someone
   has a sample.
3. Whether the image carries the three programs (above).
4. One note instead of a line for each path where a FAT refuses `security.selinux` ("FAT"), as
   for owners and modes there (`file_system_limit`).  It's right, since the backup's label was
   never on the disk, and it would make a Fedora with UEFI end with exit 0 if nothing else is
   wrong.  Only for this attribute, on this file system, with this error.  It changes the
   report and the exit status, not what is written.  Not built.
