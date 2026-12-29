# bko-mondo

Restores a [Mondo Rescue](http://www.mondorescue.org/) backup, with bko-holt.
It reads Mondo's media itself; neither Mondo nor afio nor star is needed.

    bko-mondo check  --media DIR [--media DIR]... [--layout FILE] [--json]
    bko-mondo layout --media DIR [--media DIR]... [--set NAME=VALUE]... [--output FILE] [--json]
    bko-mondo layout --check FILE  --media DIR [--media DIR]... [--json]
    bko-mondo layout --accept FILE --media DIR [--media DIR]... [--hash HEX] [--json]
    bko-mondo unpack --media DIR [--media DIR]... [--target DIR] [--layout FILE] [--dry-run] [--json]
    bko-mondo systems [--json]

`check` reads a whole backup and writes nothing.  It needs no root.  With
`--layout` it also says whether the files fit on the layout's file systems.  They
can need more room than they took on the old machine: a file with several names (hard
links) comes back as one file for each of Mondo's sets that has a name of it.  So a
system with many of them, flatpak's for one, may not fit on a disk of the old size.
Where that is likely `layout` warns of it, and names the `--fit` for a larger disk.
`unpack` counts before it writes, and refuses what doesn't fit.

`layout` works out from Mondo's records how the disks were divided, and writes
that as a layout for `bko-holt load`.  It needs no root and touches no disk.
What the backup doesn't say is a guess, and is listed with the value that was
used, the reason, and what happens if it is wrong: first what can stop the
restore halfway, then what can keep the system from starting, then what will be
gone, then what may only differ.  The page also says whether restores of such a
system, with such disks and with Mondo's log, have been tested.

A layout with something to accept is a draft, and bko-holt refuses to load it.
Its message is `not a bko-holt dump (format "bko-mondo-draft", want "bko-holt")`:
the layout isn't damaged, it still needs `--accept`.  That shows the list again,
asks, and makes it one that bko-holt loads.
`--check` says whether a layout is good for a backup, and what in it was changed
since.  Run it before `bko-holt load`, which can't see a change made after the
acceptance.  `--help` lists what `--set` can answer.

`unpack` restores into a tree of file systems that are made, mounted and
empty, by default `/mnt/bko-target`.  It needs root, and it goes between two
steps of bko-holt.  After `--accept`, and after `--check` of an accepted layout,
bko-mondo prints the steps that are left, with what each does to the disk:

    bko-mondo layout --media /mnt/disc1 --media /mnt/disc2 --output machine.json
    bko-mondo layout --media /mnt/disc1 --media /mnt/disc2 --accept machine.json
    bko-mondo layout --media /mnt/disc1 --media /mnt/disc2 --check machine.json
    bko-holt load machine.json --map vda=/dev/disk/by-id/...
    bko-holt load machine.json --map vda=/dev/disk/by-id/... --through mount --commit
    bko-mondo unpack --media /mnt/disc1 --media /mnt/disc2 --layout machine.json
    bko-holt load machine.json --map vda=/dev/disk/by-id/... --only boot --commit
    bko-holt load machine.json --map vda=/dev/disk/by-id/... --only close --commit

bko-holt's `--map` says which disk to erase for each one of the layout.  It takes
the disk's link in `/dev/disk/by-id` or a name like `/dev/sdb`, not a bare serial
number.  Without `--commit` bko-holt only shows its plan.  The line with
`--through mount --commit` **erases the disk**; if that one isn't blank, bko-holt
wants `--erase DISK` as well.

Each DIR is one medium, mounted (an ISO file: `mount -o loop,ro`) or copied.
All of them are needed, in any order.

Whatever isn't as in the backup is listed at the end, path by path with the
reason.  With `--layout` the accepted guesses that only the restored system can
prove, and what is gone, come once more, under "Check these now:".  `--json`
gives the same as one document.

| Exit | Meaning |
|---|---|
| 0 | everything restored (`check`: no damage found, and with `--layout` the files fit); there may be notes |
| 1 | writing began and had to stop, a full disk for one: make the file systems again |
| 2 | bad arguments |
| 3 | refused, nothing was written |
| 4 | finished, but something isn't as in the backup |
| 7 | only `check --layout`: the files don't fit on the layout's file systems, or may not, whatever else is wrong |

For `layout`, 0 means that nothing waits for a yes, and 4 that something does.
4 is the usual end of a new layout: Mondo doesn't record which features a file
system had.  An unattended restore goes on only after `--check` ended with 0.

## For programs

- `systems` lists every system that `layout` takes, and needs no backup.  With `--json`
  each of `systems` has `name` (`Debian 12`) and `os`, which is what `--set os=` takes
  (`debian:12`; for Kali, which has no releases, `kali`).
- `check --layout FILE --json` has in `room`, for each file system of the layout, whether
  the files fit.  `larger_by_bytes` is how much larger than the old one the disk has to be,
  the number that `remedy` has in words.  It is null where the files fit, and where a larger
  disk alone doesn't help: nothing makes that file system larger, or it lacks inodes.
- `layout --check FILE --json` has in `room` what the layout alone says of each file system:
  `mounted_at`, `also_mounted_at`, `on`, `holds_bytes`, `holds_inodes` and `fit`, with the same
  values as `check`.  It doesn't read the whole backup, so it doesn't say what the files need.
  For the other two forms of `layout`, `room` is null.
- What isn't as in the backup is in `incomplete`: `items`, each with `code`, `path`,
  `path_hex` (the exact bytes of a path that isn't UTF-8, else null), `set` and `text`; and
  `unlisted`, how many more there were than there was room for.
- `check` and `unpack` give the same damage the same `code`, `path`, `path_hex` and `set`.
  The `text` can differ.  The codes of damage are `set_damaged`, `after_damage`,
  `data_damaged`, `mismatch` and `list_damaged`.
- `check` can name damage that `unpack` doesn't meet: in a partition image, which is never
  written, and in a second copy of a big file with several names, of which one good copy is
  enough.  `unpack` won't name damage that `check` didn't, unless the media or the new disk
  couldn't be read that time.  If `unlisted` isn't 0, the two lists can't be compared.

## Limits

- Full backups on ISO files, a share or a USB stick, made on x86-64, arm64 or
  32-bit x86.  Tape and differential backups are refused.
- Partition images (`-x`) are listed and never written.
- It restores files.  Partitions, file systems and the boot loader are
  bko-holt's part.
- `layout` is for whole x86-64 systems that start with GRUB 2, with ext2 to ext4, XFS, FAT,
  swap, F2FS, NILFS2 and btrfs of one device, on GPT or MBR partitions or on linear or
  striped LVM volumes.  LUKS, ZFS, md and a btrfs of several devices are refused, by any
  sign of them in the backup, and so are systems that bko-holt doesn't know.
  `tests/matrix.tsv` lists the Linux systems it knows, what `layout` answers there and how
  well that is tested; for most rows no backup was ever restored.  A backup that is refused,
  or one of some directories alone, has no layout; `unpack --target DIR` can still restore
  its files, with an empty file system mounted at DIR.
- btrfs, F2FS and NILFS2 were restored only with `/` on them and `/boot` on ext4 or XFS; for
  any other place `layout` says that it wasn't tested.  Mondo doesn't record btrfs
  subvolumes: `layout` makes those that fstab, the log or the loader name, and says
  which.  Any other one and a snapshot come back as directories, or not at all, and what lay
  beside the subvolumes in a top level that nothing mounted is gone.
- Real backups of 13 systems have made the disks again, in virtual machines,
  and the systems started: Debian 12 and 13 (13 also on btrfs), Ubuntu 24.04
  (with Secure Boot) and 26.04, Linux Mint 22 (also on F2FS), Zorin OS 18 (also
  on NILFS2), KDE neon 24, elementary OS 8, Devuan 6, Kali, Rocky Linux 10 (on
  LVM and without, with SELinux), Fedora 44 (on btrfs, with SELinux) and MX
  Linux 25.
  Each had the kinds of disks that `tests/matrix.tsv` names, and `layout` says
  so where a machine has others.  elementary OS needed a larger disk than it
  had.  No real hardware has been tried.
- What the backup never held can't come back: fractions of seconds in times,
  inode flags, most holes in files of up to 64 MiB, hard links between file sets, and in
  an afio backup made without Mondo's `-z` all xattrs, ACLs, capabilities and
  SELinux labels.  star's sets have their own.
- gzip is built in.  Backups packed otherwise, and all star ones, need
  `bzip2`, `xz` or `lzop`.  BackOtter's Linux rescue image has all three, and
  bko-mondo itself.
- Mondo keeps no checksum for files stored uncompressed (most under 3 KB), nor
  for names, owners, modes and times.  Damage there can't be seen, so `check`
  can't find it; a note in each run says how many files that is.
- A star backup without Mondo's `-z` lacks the ACLs of each file set that star
  had to write twice, as it does when a file was gone or has a name in another
  set.  Mondo leaves them out the second time.
- All the real backups that it has restored so far were made by Mondo 3.2.2:
  four of one Debian 12 system (afio with gzip, bzip2 and lzop, and star), one
  each of Ubuntu 24.04 (afio) and Rocky Linux 10 (star), and the eleven of
  stage 2 and six of stage 3 in `docs/design/mondo-testing.md`.

## Building and testing

No dependencies:
`RUSTFLAGS='-C llvm-args=-unroll-runtime=false' cargo build --release --offline`
(the flag is against a fault in Rust before 1.100.0, issue 164297:
`docs/rust-fault-164297.md`).  For the rescue image:
`HOLT_CRATE=mondo testvm/holttest1d/build-holt.sh linux` (a static program).

`cargo test` makes its own root and mounts with `unshare`, and says so where
it can't.  `BKO_MONDO_AFIO` and `BKO_MONDO_STAR` name afio and star for the
tests that compare with them; `tests/real_media.rs` says how to read a real
backup.

`tests/fixtures/layout` holds real backups, cut down to what `layout` reads,
among them the one behind each `proven` row of `tests/matrix.tsv`; its README
says how they were cut.  The first three have their layout and bko-holt's plan
of it beside them, and bko-holt plans them in `holt/tests/mondo_layouts.rs`.

The design, with the reason for each rule: `docs/design/mondo-unpack.md` and
`docs/design/mondo-layout.md`.  What is planned: `docs/design/mondo-testing.md`.
