# bko-mondo unpack: design

2026-12-22.  `bko-mondo unpack` restores the files of a Mondo Rescue backup
into a tree that `bko-holt load --through mount` has made, before `load --only
boot`.  `bko-mondo check` reads a whole backup and writes nothing.  Where this
fits, and what a Mondo backup is: mondo-options.md, "Restoring a Mondo
backup".  The crate is `mondo/`; it has no dependencies.

Status: built.  It has restored six real backups as root in virtual machines,
and three of the restored systems were booted ("Results").  The user approved
its restore output on 2026-12-22, first as it was at commit 8b85a1bb, then with
the three changes made after it ("Changed since the first approval").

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
bko-mondo check --media DIR [--media DIR]... [--json]
```

DIR is a medium, mounted or copied; any order.  Mounting ISOs is the caller's
job.  The default target is `/mnt/bko-target`.

`--layout FILE` names the layout the target was made from (mondo-layout.md).
`unpack` then starts only if that layout is of this backup and accepted, and its
file systems are mounted in the target.  It changes nothing in what is
restored.  At the end the report has the accepted points to look at: "The
report".

| Exit | Meaning |
|---|---|
| 0 | everything restored (`check`: no damage found).  Notes are possible, and one says what has no checksum: "Damage" |
| 1 | writing began and couldn't go on (no space, a write error, `syncfs` failed) |
| 2 | bad arguments |
| 3 | refused; nothing was written |
| 4 | it ran to its end, and something isn't as in the backup |

0 to 3 are bko-holt's numbers, with its meanings as near as they fit.

`--dry-run` makes every check of "Refusals", prints what would be restored
and stops.  It doesn't read the sets; `check` does.  What the media alone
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
  and `noauto` lines count too, since `load` mounts them.

The media are opened without following a symbolic link and only as regular
files, so a hostile medium can't have `archives/0.afio.gz` be a link to a
disk or to the rescue system's own files.  What is there is looked at with
`O_PATH` before it is opened, since opening alone can make a device do
something.

## The order

1. The refusals above.  A descriptor is opened on each file system of the
   target.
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
otherwise than the source was.  Then the link can't be made (EXDEV).  Nor can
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

Names in different sets are separate files in the backup and stay so.  afio
records the link count, so a group with fewer names in its set than its count
is noted (`split_link`), with the names.  It's a note and not a loss: the
backup itself holds copies, and the real one has 9 such names out of 11, as
any Debian system would.  star has no count; one note for the backup says
that such links can't be seen.

Big files are the exception, and not a guess: slice 0 has the source's own
device, inode, link count and ctime.  Two with the same device, inode, size,
owner, mode, mtime and ctime to the nanosecond, a link count over 1, and the
same MD5 (not absent) were one file, so the second is made as a link, if one
that came back whole still has a name on the target (above).

## Holes

Mondo records no holes, except in star's own sparse maps.

- **Big file**: slice 0 has the block count.  Fewer blocks than the size
  needs: it had holes, and each aligned 4 KiB block of zeros becomes one.
  Otherwise zeros are written.
- **star**: the archive's map, exactly.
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
MiB).  At the end of a file of up to 64 MiB, zeros are written into them.  A
file that goes past 64 MiB forgets the list, and `ftruncate` sets the length.
Files that got holes are noted (`made_sparse`).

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
  can tell; `check` doesn't compare the lists' paths with the sets.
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
- star stores no sockets: listed and not in the set, so reported.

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
Under `/dev` it's only a note (`device_gone`): the kernel makes those nodes
anew at each boot, and some vanish during any backup.  A line that doesn't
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

The rescue image must have `bzip2`, `xz-utils` and `lzop`.  None of the three
is named in the image's build scripts; whether its base brings some of them
wasn't checked.

## Running out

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
| directory times, star's ACLs and the names each file has now | 512 MiB; about 100 bytes and its path a directory, 430 and the path a file, 180 and the path another name.  `check`: 128 MiB, names only |
| the report's two lists | 128 MiB each; more are counted, and the report says so |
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

An item is `{"code", "path", "path_hex", "set", "text"}`.  `path` is absolute,
as on the source; where it isn't UTF-8 the bad bytes are U+FFFD and `path_hex`
has the exact bytes in hex, otherwise null.  Something unknown is null, never
left out.  The codes are `report::Code`'s names; one keeps its meaning.

`bko-mondo-error` has `code` and `text` and is what exits 2 and 3 give.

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
- **What goes wrong late**: a sync that fails, an attribute that finds a full
  file system or only a full inode, and a mode stored otherwise than it was
  set (a run without `CAP_FSETID`, where the kernel drops setgid and says
  nothing).
- **The real backup**, when `BKO_MONDO_MEDIA` names it: `check` finds just the
  three known names (`tests/real_media.rs`).  The `unpack` is compared by hand
  with `fsmeta.py`'s record of the source: "Results".

The farm's cells are in mondo-options.md, "Testing".  The first restore judged
on the farm needs the user's approval, as any new restore output does.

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

### Two more systems, on disks made by `layout`

The same day, `ubuefi` and `rlvm`, each into file systems that `bko-holt load`
had made on a blank disk from the layout of `bko-mondo layout` (mondo-layout.md,
"Restored for real"):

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
  mounted: the backup has what the mounted file system had;
- paths that aren't in the backup: `/tmp`, what is in Ubuntu's `/run`, the file
  with a newline, one made after the backup;
- hard links whose names are in different sets: 128 paths of `rlvm`, 9 of
  `ubuefi`;
- what Mondo doesn't store: inode flags, holes in small files (`ubuefi`, 15),
  and with them a few block counts.

Everywhere else owners, modes, ACLs, capabilities, SELinux labels and all other
attributes are the same, the root directory's too.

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

Not proven yet: other `trusted.*` attributes than XFS's; a btrfs target (there
a directory's `btrfs.compression`, which star stores, is set before its files
are made, and they may take it over: from knowledge of btrfs, not run); lzma and
xz sets made by Mondo; star 1.5's own sets; other distributions and Mondo
versions; i386's slice 0 from a real machine.

## Open points

1. Exit 4 for one vanished file under, say, `/var/cache`: right by the rule
   that nothing is silent, but it will be common on a backup of a busy system.
   If it proves too common, bko-rescue can show `not_in_set` apart; the exit
   status should stay.
2. ia64, and slice 0 from Mondo before 512-byte names: refused until someone
   has a sample.
3. Whether the image carries the three programs (above).
