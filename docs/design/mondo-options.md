# Mondo Rescue's options in bko-rescue

Status: draft for discussion.  Nothing here is built.  It proposes a
command-line mode for bko-rescue that takes a subset of the options of Mondo
Rescue's `mondoarchive` and `mondorestore`, so that someone used to Mondo can
back up and restore with BackOtter without learning a new command line
first.  Open questions are at the end.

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

- Reading Mondo's archives (afio/star sets, biggie slices, `all.tar.gz`).
  Old Mondo backups stay with Mondo.
- Writing anything Mondo can read.
- Any shared code with Mondo, any Mondo branding, or any change to Mondo.
  BackOtter states compatibility with its options and nothing more.
- Optical media, tape, OBDR and PXE boot (see "Refused").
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
  (`mount.nfs`, `mount.cifs`, `sshfs`).  Which of those the Linux image has
  today is to be checked before this is built.  bko-rescue unmounts at the
  end only what it mounted.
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
| `mbr` | reinstall the boot loader only | load's boot stage alone, if load can run it alone (open question 11) |
| `iso` | restore the files into the existing filesystems | files only, into the disks as they are (new; open question 12) |

`nuke` erases disks.  bko-rescue's screens make the user type the disks'
serials on Review (rescue-screens.md).  On the command line, `-Z nuke`
prints the same plan and asks for the same typed serials unless both `-F`
and a new `--yes-erase SERIAL...` naming every disk are given.  No Mondo
option skips that check.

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
- `t2 self-test` stays green.

## Order of work

1. The parser and the printed long form, with the tables as data, and the
   unit and golden tests.  No backup or restore behind it yet: `--dry-run`
   prints what it would run.
2. `-O`/`-V` with `-U` (the booted stick), reusing bko-stick-backup's steps.
3. `-i -d` and `-n`.
4. `-Z interactive` and `-Z nuke`.
5. `-Z compare`, `mbr`, `iso`, as their open questions are settled.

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
11. `-Z mbr`: can `bko-holt load` run only its boot stage on disks that
    already hold the restored system?
12. `-Z iso` (files only): restore into filesystems as they are, without
    `load`'s disk stages; what does bko-holt need for that?
