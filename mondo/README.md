# bko-mondo

Restores a [Mondo Rescue](http://www.mondorescue.org/) backup, with bko-holt.
It reads Mondo's media itself; neither Mondo nor afio nor star is needed.

    bko-mondo check  --media DIR [--media DIR]... [--json]
    bko-mondo layout --media DIR [--media DIR]... [--set NAME=VALUE]... [--output FILE] [--json]
    bko-mondo layout --check FILE  --media DIR [--media DIR]... [--json]
    bko-mondo layout --accept FILE --media DIR [--media DIR]... [--hash HEX] [--json]
    bko-mondo unpack --media DIR [--media DIR]... [--target DIR] [--layout FILE] [--dry-run] [--json]

`check` reads a whole backup and writes nothing.  It needs no root.

`layout` works out from Mondo's records how the disks were divided, and writes
that as a layout for `bko-holt load`.  It needs no root and touches no disk.
What the backup doesn't say is a guess, and is listed as one: `--accept` shows
the list and asks.  `--check` says whether a layout is good for a backup, and
what in it was changed since.  `--help` lists what `--set` can answer.

`unpack` restores into a tree of file systems that are made, mounted and
empty, by default `/mnt/bko-target`.  It needs root, and it goes between two
steps of bko-holt:

    bko-mondo layout --media /mnt/disc1 --media /mnt/disc2 --output machine.json
    bko-mondo layout --media /mnt/disc1 --media /mnt/disc2 --accept machine.json
    bko-holt load machine.json --map vda=/dev/disk/by-id/... --through mount ...
    bko-mondo unpack --media /mnt/disc1 --media /mnt/disc2 --layout machine.json
    bko-holt load machine.json --map vda=/dev/disk/by-id/... --only boot ...
    bko-holt load machine.json --map vda=/dev/disk/by-id/... --only close ...

bko-holt's `--map` says which disk to erase for each one of the layout.  It takes
the disk's link in `/dev/disk/by-id` or a name like `/dev/sdb`, not a bare serial
number.  Without `--commit` bko-holt only shows its plan.

Each DIR is one medium, mounted (an ISO file: `mount -o loop,ro`) or copied.
All of them are needed, in any order.

Whatever isn't as in the backup is listed at the end, path by path with the
reason.  `--json` gives the same as one document.

| Exit | Meaning |
|---|---|
| 0 | everything restored (`check`: no damage found); there may be notes |
| 1 | writing began and had to stop, a full disk for one: make the file systems again |
| 2 | bad arguments |
| 3 | refused, nothing was written |
| 4 | finished, but something isn't as in the backup |

For `layout`, 0 means that nothing waits for a yes, and 4 that something does.
4 is the usual end of a new layout: Mondo doesn't record which features a file
system had.

## Limits

- Full backups on ISO files, a share or a USB stick, made on x86-64, arm64 or
  32-bit x86.  Tape and differential backups are refused.
- Partition images (`-x`) are listed and never written.
- It restores files.  Partitions, file systems and the boot loader are
  bko-holt's part.
- `layout` is for whole x86-64 systems that start with GRUB 2, with ext2 to
  ext4, XFS, FAT and swap on GPT or MBR partitions or on linear or striped LVM
  volumes.  LUKS, btrfs, ZFS and md are refused, and so are systems that
  bko-holt doesn't know.  A backup of some directories alone has no layout;
  `unpack` can still restore its files.  The layouts of three real backups agree
  with the machines, and bko-holt plans them.  All three have made the disks
  again, in virtual machines, and the systems started: Debian 12 with BIOS,
  Ubuntu 24.04 with UEFI and Secure Boot, and Rocky Linux 10 on LVM with
  SELinux.
- What the backup never held can't come back: fractions of seconds in times,
  inode flags, most holes in small files, hard links between file sets, and in
  an afio backup made without Mondo's `-z` all xattrs, ACLs, capabilities and
  SELinux labels.  star's sets have their own.
- gzip is built in.  Backups packed otherwise, and all star ones, need
  `bzip2`, `xz` or `lzop`.
- Mondo keeps no checksum for files stored uncompressed (most under 3 KB), nor
  for names, owners, modes and times.  Damage there can't be seen, so `check`
  can't find it; a note in each run says how many files that is.
- A star backup without Mondo's `-z` lacks the ACLs of each file set that star
  had to write twice, as it does when a file was gone or has a name in another
  set.  Mondo leaves them out the second time.
- It has restored six real backups so far, all made by Mondo 3.2.2: four of one
  Debian 12 system (afio with gzip, bzip2 and lzop, and star), and one each of
  Ubuntu 24.04 (afio) and Rocky Linux 10 (star).

## Building and testing

No dependencies: `cargo build --release --offline`.

`cargo test` makes its own root and mounts with `unshare`, and says so where
it can't.  `BKO_MONDO_AFIO` and `BKO_MONDO_STAR` name afio and star for the
tests that compare with them; `tests/real_media.rs` says how to read a real
backup.

`tests/fixtures/layout` holds three real backups, cut down to what `layout`
reads, with the layout and bko-holt's plan of each; its README says how they
were cut.  bko-holt plans them in `holt/tests/mondo_layouts.rs`.

The design, with the reason for each rule: `docs/design/mondo-unpack.md` and
`docs/design/mondo-layout.md`.
