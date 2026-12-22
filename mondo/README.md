# bko-mondo

Restores the files of a [Mondo Rescue](http://www.mondorescue.org/) backup.
It reads Mondo's media itself; neither Mondo nor afio nor star is needed.

    bko-mondo check  --media DIR [--media DIR]... [--json]
    bko-mondo unpack --media DIR [--media DIR]... [--target DIR] [--dry-run] [--json]

`check` reads a whole backup and writes nothing.  It needs no root.

`unpack` restores into a tree of file systems that are made, mounted and
empty, by default `/mnt/bko-target`.  It needs root, and it goes between two
steps of bko-holt:

    bko-holt load --through mount ...
    bko-mondo unpack --media /mnt/disc1 --media /mnt/disc2
    bko-holt load --only boot ...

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

## Limits

- Full backups on ISO files, a share or a USB stick, made on x86-64, arm64 or
  32-bit x86.  Tape and differential backups are refused.
- Partition images (`-x`) are listed and never written.
- It restores files.  Partitions, file systems and the boot loader are
  bko-holt's part.
- What the backup never held can't come back: fractions of seconds in times,
  inode flags, most holes in small files, hard links between file sets, and
  without Mondo's `-z` all xattrs, ACLs, capabilities and SELinux labels.
- gzip is built in.  Backups packed otherwise, and all star ones, need
  `bzip2`, `xz` or `lzop`.
- Mondo keeps no checksum for files stored uncompressed (most under 3 KB), nor
  for names, owners, modes and times.  Damage there can't be seen, so `check`
  can't find it; a note in each run says how many files that is.
- It has restored four real backups so far, all of one Debian 12 system by
  Mondo 3.2.2: afio with gzip, bzip2 and lzop, and star.

## Building and testing

No dependencies: `cargo build --release --offline`.

`cargo test` makes its own root and mounts with `unshare`, and says so where
it can't.  `BKO_MONDO_AFIO` and `BKO_MONDO_STAR` name afio and star for the
tests that compare with them; `tests/real_media.rs` says how to read a real
backup.

The design, with the reason for each rule: `docs/design/mondo-unpack.md`.
