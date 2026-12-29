# One generic stick, per-machine config on it

Status: draft for discussion. Nothing here is built yet.

## Goal

Build the rescue image once per Ubuntu point release, not once per machine or per
backup.  Everything machine-specific lives in a small writable partition on the
stick, which the backup tool updates in place whenever the stick is plugged in.

Non-goals: the backup tool never partitions or rewrites the stick, formats
only the config partition and only to repair it, and never stores secrets on it.

## Where the config lives

The stick is the image written raw (`dd`, Etcher, GNOME Disks).  Today the image
has two GPT partitions:

| # | Contents                 | Size   |
|---|--------------------------|--------|
| 1 | ISO9660 (read-only)      | 847 MB |
| 2 | EFI system, FAT          | 5 MB   |

`make-img.sh` will append a third:

| # | Contents                                   | Size   |
|---|--------------------------------------------|--------|
| 3 | FAT16, volume label `BACKOTTER`, writable  | 256 MiB |

GPT type "Microsoft basic data", so Linux, macOS and Windows all mount it and a
user can look at the config from any machine.

That's the Linux image.  The BSD, illumos and Haiku images (`make-img-bsd.sh`,
built inside a VM of each system, the BSDs' and Haiku's from their official
media) carry the
same FAT16 partition, made by the same `marker.py`, wherever their own layout
leaves a slot:

| Platform  | Table | Config partition | Root, read-only                 |
|-----------|-------|------------------|---------------------------------|
| linux     | GPT   | 3                | ISO9660 (casper, overlay in RAM) |
| freebsd   | MBR   | slice 3          | UFS2 in a BSD label (slice 2)    |
| netbsd    | GPT   | 3                | FFSv2                            |
| openbsd   | MBR   | 2 (entry 4 is OpenBSD's own) | FFS in OpenBSD's disklabel |
| dragonfly | MBR   | slice 3          | UFS in a disklabel64 (slice 2)   |
| illumos   | GPT   | 4 (illumos slice s3) | UFS RAM disk, loaded from UFS partition 3 |
| haiku     | MBR   | 3                | BFS (partition 1), **read-write** |

None of the BSD, illumos or Haiku images boot with Secure Boot on: their EFI
loaders aren't signed.  Haiku's root is the one that isn't read-only: Haiku
puts a write overlay over its boot volume only on read-only media, so its
image's BFS is mounted read-write, as Haiku's own live USB sticks are (the
system itself is packagefs, read-only; see stick/haiku/README.md).  The illumos image is OmniOS's own USB layout (ESP, boot,
root) with the config partition after it; its root is a copy in RAM, so
nothing on the stick but the config partition is ever mounted.  Below, "the config partition" is that partition whatever its number;
the marker's `config_partition.number` says which.  Because the partition is
part of the image, every raw write of the image creates it; nothing has to edit
a partition table afterwards (the image's GPT is already awkward: its backup
header sits at the end of the image, not the end of the stick).

Writers that copy files instead of the raw image (Rufus in ISO mode, Ventoy)
won't create the config partition.  Both the backup tool and the stick detect
this and say so; such a stick still boots and can restore if the user types in
the backup location by hand.

### Layout of the config partition

```
/backotter/stick.json
/backotter/settings.json
/backotter/machines/<install-id>/system.json
/backotter/machines/<install-id>/system.json.sha256
/backotter/machines/<install-id>/system.prev.json
/backotter/machines/<install-id>/system.prev.json.sha256
/backotter/machines/<install-id>/restore-logs/<timestamp>.log
/backotter/reports/bko-report-<date-time>.txt  bko-rescue's bug reports, 5 newest kept (and -UNREDACTED)
/backotter/bin/{bko-holt,rustic-bko}     Linux image only
/backotter/realworld/<date-time>/...     Linux image only; bko-realworld-1a's logs
/backotter/authorized_keys               Linux and FreeBSD images; optional, see below
/backotter/boot.env                      Linux image only; optional, GRUB's boot default, see below
/README.txt        what this partition is, for someone who finds it in a file manager
```

Every image's partition is 256 MiB: the Linux image's from the start, to
hold the two programs and those logs; the BSDs', illumos' and Haiku's since
2026-11-26 (32 MiB before; holt-json.md's open question 13).  It holds a
system.json of up to 64 MiB, the one before it, and each machine's restore
logs ("Room on the partition" below).  bko-rescue's bug reports take what
is left: the 5 newest, each with its `-UNREDACTED` twin, each file up to
64 MiB, and never a save that leaves under 22 MiB free, the restore logs'
room (holt-json.md's open question 17).  Under a wrong clock there may be
more than 5 (open question 20).  The GRUB entries pass `nopersistent`, or casper would
add a partition in the stick's free space on first boot, moving the backup GPT.

`authorized_keys` is for driving a restore from another machine.  With it,
`key-access` starts sshd at boot and lets those public keys in as `backotter`,
with passwordless sudo (on the FreeBSD image, stick/bsd/key-access: `mdo`
through mac_do(4), base FreeBSD having no sudo; the other BSDs' images don't
have it yet).  Without it sshd stays off until someone turns on remote
access at the console.  `stick/add-ssh-key.sh` writes it, to an image or a stick;
release images don't have one.  Its `--host-key` adds
`/backotter/ssh_host_ed25519_key`, so a test bench can pin the stick's identity
across boots.  That's a private key in the open, and for test benches only.

There is no index of machines; the directory listing is the index, so nothing
can disagree with it.

### boot.env: a per-stick boot default

For boxes reached only over the network (docs/design/boot-menu.md, approved
2026-12-11).  The Linux image's GRUB menu waits for a key, with no timeout.
If `/backotter/boot.env` exists, GRUB reads it with
`load_env --skip-sig --file ($bko_disk,gpt3)/backotter/boot.env bko_default bko_timeout`:
only those two variables, never commands.  It is a GRUB environment block
(1024 bytes: a `# GRUB Environment Block` line, then `bko_default=ID` and
`bko_timeout=N`, padded with `#`).

GRUB uses `bko_default` only when it is one of the harmless ids, which boot
the BackOtter menu and never back up or restore:
`other>bko-rescue`, `other>bko-rescue-nomodeset`, `other>bko-rescue-serial`,
`other>bko-rescue-toram` and `other>bko-rescue-toram-serial`, or the same
entries' paths in the older menus, before Other Options (`advanced>bko-rescue`,
`advanced>bko-rescue-nomodeset`, `advanced>more>bko-rescue-serial`,
`advanced>more>bko-rescue-toram` and `advanced>more>bko-rescue-toram-serial`)
and with Advanced inside Other Options (`other>advanced>bko-rescue` and so on),
which it takes as aliases (boot-menu.md, "Automatic low-RAM mode").  Any other value is ignored and the menu waits as usual.  Remote access then needs `authorized_keys` as well.

`bko-holt stick --boot-default ID [--boot-timeout N]` writes the file;
`--boot-default none` removes it.  It runs only on Linux started off that
very stick (holt/src/stick/boot.rs): it finds the partition through the
disk the running system was started from (`/cdrom`, or `live-media=`), so
it can't write a stick that is merely plugged in, nor from another
computer; README.txt says so for someone who finds the partition in a file
manager.  No image ships one, so a stick boots nothing by itself unless
someone asked.

## The image marker, inside the image

`make-img.sh` adds `/.disk/backotter.json` to the ISO9660 filesystem (and to
`md5sum.txt`); the BSD images have it at the same path in their root file
system.  It's read-only, so it describes the image, not the stick:

```json
{
  "format": "backotter-image",
  "schema": 1,
  "image_id": "6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10",
  "built": "2026-10-29T17:12:39Z",
  "platform": "linux",
  "base": {"os": "ubuntu", "release": "26.04.1"},
  "kernel": "7.0.0-30-generic",
  "zfs": {"version": "2.4.1", "features": ["allocation_classes", "..."]},
  "system_schemas": [1],
  "dump_schemas": [1],
  "holt_features": ["no_commit_env", "stop", "…", "luks_headers", "snapshot_layout", "…", "layouts_since"],
  "config_partition": {"number": 3, "sectors": 524288, "label": "BACKOTTER",
                       "fat_serial": "3F2A-9C71"}
}
```

- `image_id` is a fresh UUID per build.  It ties the config partition to the
  image it was built with (see `stick.json`).
- `platform` is the family of systems the image restores: `linux`,
  `freebsd`, `netbsd`, `openbsd`, `dragonfly`, `illumos` and `haiku`.  It's the
  same word as in the file name (see "Image file names"), but the backup tool
  reads it from here, since a file can be renamed.  `base` is what the image
  happens to be built from (`ubuntu` 26.04.1, `freebsd` 15.1-RELEASE, ...).
- `zfs.features` is OpenZFS's own list for that release
  (`/usr/share/zfs/compatibility.d/openzfs-2.4`).  It and `kernel` let the
  backup tool warn when the stick is too old for the machine (see "Is this
  stick good enough?").  `zfs` is null on an image without ZFS.  illumos' ZFS
  isn't OpenZFS and has no version of its own: its `version` is
  `illumos-<OmniOS release>` (`illumos-r151058`), and its features are what
  that system's `zpool upgrade -v` lists.
- `system_schemas` lists the `system.json` schema versions the stick's restore
  code can read.
- `dump_schemas` lists the dump schemas (the `bko-holt dump` in system.json's
  `layout`) the image's bko-holt load reads.  The image build takes it from
  that bko-holt itself: `marker.py --holt-api` reads its `bko-holt --version
  --json`.  A marker without it is from before 2026-11-26, and its image
  reads dump schema 1 only; so does a bko-holt whose api document has none.
  An image build refuses such a bko-holt (its image would fail the boot
  test): refresh holt-bin first.  A Linux image takes the api document from
  the layer build, which runs the layer's bko-holt in its chroot
  (`ubuntu-server-minimal.backotter.holt-api.json`); the other platforms run
  theirs in the build VM.  Each image's boot test checks the marker's list
  against its bko-holt's (`dump-schemas`); none on both sides passes only
  for a marker with no `dump_schemas` (an image from before them).
- `holt_features` is the image's bko-holt's api `features`, in its order,
  taken from the same `--version --json` (holt-json.md's open question 21,
  approved 2026-11-26).  The backup tool warns when it lacks
  `snapshot_layout`: such a stick restores every backup from the stick's
  copy of the layout and brings the backup's `/.bko-holt/system.json` back
  onto the restored disks (below, "Is this stick good enough?").  It
  warns on its own when the list lacks `layouts_since` (open question 32,
  `layouts_since_missing`): such a stick can't tell a backup made since
  the machine's backups began to keep their own layout (below, "Is this
  stick good enough?").  A marker without `snapshot_layout` is from
  before 2026-12-07; its image may or may not have the
  feature (marker.py refused one without it since 134286f), and the
  warning says it can't tell.  Each image's boot test checks the marker's
  list against its bko-holt's (`holt-features`); a marker with no
  `holt_features` passes, so the images in use today still pass.  Since
  RT10o the list has `open_stage` (`load --only open` and status's
  `resume.stages`: Go on after a reboot); a stick without it offers Start
  again alone after a reboot.  The backup tool needn't warn of it: no
  backup depends on it.
- `config_partition` describes the config partition as built: its number, size,
  FAT label, and FAT volume serial (random per build, in the form `blkid`
  shows). A stick that was repartitioned or reformatted afterwards no longer
  matches and is refused.  The start sector isn't recorded: the marker is inside
  the image, and adding it moves the partitions that follow.
- There's no BackOtter version field yet, because BackOtter has no releases.
  It comes with the first one.

The ISO9660 volume ID stays Ubuntu's.  GRUB and casper may look for it, and a
marker file is enough to recognise the stick.

## Image file names

```
backotter-live-<platform>-<version>-<arch>.img
backotter-live-linux-0.1.0-amd64.img
backotter-live-freebsd-0.1.0-amd64.img
backotter-live-illumos-0.1.0-amd64.img
```

- `platform` is `linux`, `freebsd`, `netbsd`, `openbsd`, `dragonfly`,
  `illumos` or `haiku`, as in the marker.  One Linux
  image covers every Linux distribution, so the name doesn't say which distro
  or Ubuntu release it's built from; the marker does.
- `version` is BackOtter's, one number for all platforms: the backup tool and
  the stick are matched by schema, and the schemas are shared.  Until the first
  release it's `dev.DATE.COMMIT`, for example `dev.20261030.7230d49`, with
  `.dirty` added when `stick/` has uncommitted changes.  A copy of `stick/` on a
  test host isn't a git checkout: there COMMIT comes from the
  `.backotter-commit` that `testvm/sync-hosts.sh` writes.
- `arch` is `amd64` or `arm64`, the names Debian and FreeBSD both use.
- All lowercase, and no `-` inside a field, so a name splits on `-` into a
  fixed prefix and three fields.  `live` leaves room for other kinds of image
  (`backotter-netboot-...`).

- `.img` on every platform: the image is for writing raw to a USB stick, not
  for burning to a disc.  The Linux one is still a hybrid ISO9660 image inside,
  so it also boots as a CD, as a BMC's virtual media may present it.

`make-img.sh` picks this name when it isn't given a file to write.

## stick.json

Shipped in the image with `stick_id` set to null:

```json
{
  "format": "backotter-stick",
  "schema": 1,
  "image_id": "6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10",
  "stick_id": null
}
```

Every stick written from one image is identical, so the backup tool sets
`stick_id` to a new UUID the first time it writes to a stick.  After that, two
sticks from the same image can be told apart, and the backup tool can remember
which stick it last updated for each machine.

## settings.json, and editing by hand

Decided 2026-12-09 by the user (holt-json.md's open question 4, rescue-tui.md's
open question 4) and built 2026-12-09: the stick's settings are JSON, in
`settings.json`, read by `bko-holt stick` with the crate's own JSON reader.
The TOML file this section once described (`settings.toml`, read with
Python's `tomllib`) never had a reader on the stick: bko-rescue is Rust with
no crates, and Python is only on the Linux and Haiku images.  Sticks reach
it at the next image round.

The stick is meant to be written once and reused for years: the backup tool
replaces files on the config partition in place, and a person can open the
partition from Linux, macOS or Windows and edit it with any text editor.  The
files are split by who writes them:

- `stick.json` and everything under `machines/` are written by BackOtter only,
  as JSON.  `system.json` has a checksum, so a damaged or hand-edited copy is
  reported instead of used.
- `settings.json` is for people, and has no checksum.  JSON has no comments,
  so the shipped file explains itself through the partition's `README.txt`
  (which shows the file as shipped and an edited example) and a `_help` key:
  readers ignore every key starting with `_`, at any level, without a word,
  so a user may leave notes that way.  Shipped in the image
  (`stick/config-partition/settings.json`) as:

```json
{
  "_help": "Settings you may edit: README.txt, at the top of this partition, says how. BackOtter ignores keys starting with _, such as this one.",
  "format": "backotter-settings",
  "schema": 1,
  "name": null,
  "machines": {}
}
```

and edited, as README.txt's example has it:

```json
{
  "format": "backotter-settings",
  "schema": 1,
  "name": "drawer stick",
  "machines": {
    "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90": {
      "repository_url": "sftp://nas.local/backotter/lovelace"
    }
  }
}
```

The schema (1): `format` is `backotter-settings`; `schema` is a whole
number this reader knows (1).  `name` is a label for the stick ("drawer
stick", "offsite"): null, `""` or absent is no name; a string of at most 128
bytes with no control character.  `machines` (absent or null: none) maps an
install ID, the name of the machine's directory under `backotter/machines/`
(a UUID, either case), to that machine's overrides; schema 1 has one,
`repository_url` (null or absent: none), for when the repository has moved
since the last backup.  It replaces the URL of the machine's system.json
for the stick's restore; the repository's kind is kept when the URL starts
with it and a colon (`sftp:`), else it is unknown.  A URL is passed on as
system.json's is (at most 4096 bytes); one that is empty, has a blank or a
control character, or holds a password (`user:password@`: never in a URL,
the stick asks for it) is refused: that machine's own URL stands, the rest
of the file applies, and a note names the machine, never the URL.

An `sftp://[USER@]HOST[:PORT]/PATH` URL's PATH is always from `/` on the
server, never from the login's home as restic's `sftp:` takes it
(approved 2026-12-10 by the user): rustic-bko reaches sftp through
opendal, whose root is absolute.  The login name is the URL's USER, else
root; the login is by key only (no password), and the server's key must
be in root's known_hosts in RAM first (bko-rescue's host-key screen).
bko-rescue does so (built 2026-12-10), and bko-holt's own runs too
(built 2026-12-14: holt/src/sftp.rs, `--ssh-key FILE`; holt-json.md's
open question 49, backup-store.md's open question 3).

Readers (`bko-holt stick`, holt-json.md's "bko-holt-stick") strip a UTF-8
byte-order mark first, since some Windows editors write one and JSON
doesn't allow it, and read the file with the same 64 KiB limit as
stick.json.  An unknown key (not starting with `_`) is a note
(`settings_unknown_keys`), not an error, so a newer stick's settings don't
stop an older one.  A file that can't be read, isn't JSON, isn't a
`backotter-settings` document of a known schema, or breaks the schema (a
key twice in one object counts) gives nothing, fail closed: the note
`settings_unreadable` says why, with the line and byte where the JSON
stops, the stick has no name and no override applies, and the stick stays
usable.  An older stick's `settings.toml` is never read; when it is there
and `settings.json` isn't, the note `settings_ignored` says so and nothing
applies.  bko-rescue reads none of the notes (nor, yet, the name); it uses
the URLs `bko-holt stick` passes on.  The image's checks: marker.py checks
the shipped file against this schema before it copies it; each platform's
`config-settings` boot check reads its `format` and `schema` with what that
image has (Python on Linux and Haiku, flua on FreeBSD, the text with its
blanks taken out elsewhere); the Linux copy made at boot (rescue-ram.md,
R5a) holds `settings.json`, and `settings.toml` when there is one.

BackOtter never rewrites `settings.json`: it belongs to the user, and the
backup tool replaces only its own files.  A future `backotter stick write
--name` may fill in `name` when it writes a fresh stick, from the shipped
template.

Anything else on the partition is ignored; macOS leaves `._*` files and
`.fseventsd/` behind.

## system.json

One per machine, under that machine's install ID.  The install ID is a UUID
BackOtter creates on first run and keeps in `/var/lib/backotter/install-id`.
It's not `/etc/machine-id`, which is copied along when someone clones a VM
template, and not the DMI UUID, which changes when the hardware is replaced:
the replacement machine is exactly the case BackOtter exists for.

This document fixes the envelope.  The disks and the boot are recorded in
`layout`, the machine's `bko-holt dump` (below), the one record of the
disks and the boot, the pools' features included.  Schema 1 has no
`storage` or `boot` section of its own (approved 2026-11-26 by the user,
holt-json.md's open question 10).  `backup` depends on the backup engine, still to be
chosen (restic or borg).

```json
{
  "format": "backotter-system",
  "schema": 1,
  "sequence": 42,
  "written": "2026-10-29T21:14:03Z",
  "written_by": "backotter 0.1.0",
  "machine": {
    "install_id": "0b7e…",
    "hostname": "lovelace",
    "dmi": {"system_uuid": "4c4c4544-…", "vendor": "LENOVO", "product": "21CB"}
  },
  "os": {"id": "ubuntu", "version_id": "26.04", "kernel": "7.0.0-30-generic",
         "boot_mode": "uefi", "secure_boot": true},
  "backup": {
    "engine": "restic",
    "repository": {"kind": "sftp", "url": "sftp://nas.local/backotter/lovelace"},
    "repository_id": "a3f9…",
    "credential": {"kind": "prompt"}
  },
  "requirements": {
    "zfs_features": ["encryption", "draid"],
    "kernel_modules": ["nvme", "e1000e", "iwlwifi"]
  },
  "layout": {"format": "bko-holt", "schema": 1, "…": "the bko-holt dump of this machine, whole"},
  "layouts_since": "2026-12-01T02:00:03Z"
}
```

- `layout` is the machine's disk layout: the whole `bko-holt dump`
  document, as a JSON object.  The restore reads it with `bko-holt stick
  --copy INSTALL_ID OUT --json`, which checks the file's `.sha256` and
  writes this member to OUT for `bko-holt load` (holt-json.md,
  "bko-holt-stick-copy").  OUT is printed again as dump prints it: the
  same JSON, and the same bytes only when `layout` is held as dump
  printed it.  Approved 2026-11-26 by the user (holt-json.md's open questions 8
  and 10).  A system.json
  without `layout` gives the restore no layout from the stick: `stick
  --copy` refuses it (`no_layout`).  Since RT10m the dump has each
  mount's size and space used on every platform and each pool's
  `allocated`, so the stick's size verdicts (`plan --json`'s `sizes` and
  `largest`) carry the space used at that backup.  No screen shows it
  for a disk that can't be resized yet (holt-json.md's open question
  36).  The backup tool's part is only to run a bko-holt with RT10m:
  nothing else to copy, and no new section.
- `layout_left_out` is in the stick's copy only, when the backup tool
  left the layout out for the stick's room (below, "Room on the
  partition"; holt-json.md's open question 16): `{"code": CODE, "bytes":
  N}`, CODE `system_too_big` or `stick_full`, N the whole file's size in
  bytes.  The backup's own copy always has `layout`.  `stick --copy`'s
  `no_layout` then says why in plain words: the backup holds the layout,
  and this stick can't restore the machine's disks until it comes from
  the backup.  `stick --json` says the same in each machine's row
  (`layout`: present, left out with the code and size, or none;
  holt-json.md's open question 18), so bko-rescue says it on the Machine
  screen, before the password.  The backup tool writes `layout_left_out`
  only as `without_layout` makes it: CODE one of the two, N an integer.  Any other
  code is passed on as none named.  A dump that kept LUKS2 headers has them in the backup, not
  on the stick (below, "LUKS2 headers in the backup"; holt-json.md's open
  question 12, built 2026-11-26).

- `layouts_since` is the time of the machine's first snapshot that held its
  own system.json: the `time` the archiver recorded for the first snapshot
  whose `snapshot-layout` read-back passed ("Which copy wins", step 3), in
  UTC, whole seconds rounded down, `YYYY-MM-DDTHH:MM:SSZ` (holt-json.md's
  open question 22).  Absent until there is one: the tool leaves the key
  out (bko-holt reads a null as absent).  bko-backup leaves it out too
  while only backups that it can't read may say it, and writes
  `layouts_since_unread: true` instead (no restore reads that key).  bko-rescue takes a
  backup at or after it that holds no system.json for a failed one, never
  for one from before (below, "A snapshot whose read-back failed").  A
  stick's bko-holt passes it on only from 26a79e4a; its api lists the
  feature `layouts_since` from 385dda00 (holt-json.md's open question
  32), and the backup tool warns of a stick whose marker lacks it.
  `stick --json` passes it on in the machine's row; any other value makes
  the row `unreadable`.
- `keyboard` and `time` (top level, beside `layout`) are what the stick
  reads before any password: the layout to offer for the repository
  password and the zone to show the machine's times in (holt-json.md,
  "The dump's new facts (J15)"; rescue-screens.md, items 6 and 7).  The
  backup tool's part: copy the dump's own `keyboard` and `time` sections
  (`bko-holt dump` writes both on every platform since RT10l), as they
  are, into system.json's top level, so they survive a `layout` left out
  for room; and in `keyboard` fill `at_setup` with the layout active when
  the repository password was typed at set-up (`{"layout": L, "variant":
  V}` in XKB's names, or `"ssh"`), from a set-up hook that isn't built
  (rescue-screens.md's open question 12), null until then.  It runs
  `dump --keyboard-desktop` at every backup (holt-json.md's open question
  33, answered 2026-12-07: always; not built yet).  `keyboard.prompts`
  (which start-up prompt asks for which container's passphrase, in which
  layout; open question 34, built 2026-12-08) comes with the section as
  it is: the tool adds nothing to it.  Each section stays under 16 KiB
  (bko-holt's `SECTION_MAX`).  The dump keeps them well under it
  (`desktop` at most 16 lists of 8 layouts, `prompts` at most 32 entries
  and null rather than past the limit,
  each value in `why` at most 64 bytes; the review of RT10l); should one still be bigger, the tool leaves that section out of
  system.json: one of system.json's own over the limit makes the
  machine's row unreadable.  Until the tool writes them, `stick --json`
  passes on the sections in `layout` (built at RT10l: a machine whose
  layout was dumped by a bko-holt with RT10l gets its layout offered and
  its zone shown already); one there over the limit is passed as null,
  and the row stays choosable.
- `sequence` goes up by one with each backup of that machine, so "which copy is
  newer" never depends on clocks.
- `repository_id` lets the stick confirm it reached the right repository and
  not just one at the same URL.
- `credential.kind` is `prompt` in schema 1: the stick asks for the repository
  password at restore time.  No secret ever goes in this file.  `kind` is an
  enum on purpose: a later schema could add an opt-in `keyfile` for unattended
  restores, and a stick that doesn't know the value refuses it.  Nothing like
  that is planned; network boot suits unattended restores better than a stick.
- `requirements` is what the stick must support to restore this machine.
  `zfs_features` lists every feature enabled or active on any of the machine's
  pools, not only the ones in use, so the stick can recreate each pool exactly
  (see "A stick newer than the machine").
- The dump in `layout` records, per pool, its feature list and its
  `compatibility` property (`grub2` on Ubuntu's `bpool`, for example), in its
  own `storage`.
- `system.json.sha256` is in `sha256sum` format.  Cheap sticks get corrupted
  when yanked, and a damaged config should be reported, not half-used.

### LUKS2 headers in the backup

A dump made with `--keep-luks-header DEV` (an Ubuntu Core's encrypted
partitions always) keeps each LUKS2 header as a file, its size and SHA-256
in `layout.storage.luks_headers`, and load writes it back: the volume key,
the keyslots and the tokens (a TPM's, a recovery key's) come back, so what
opened the disk opens it again.  A header backup is 16 MiB or more by
default, and key material: it goes in the repository (encrypted, no size
limit), never on the stick (approved 2026-11-26 by the user, holt-json.md's
open question 12).

What the backup tool must do (not built: it comes with the backup tool):

1. Run `bko-holt dump --luks-header-dir D`, D a new directory of its own,
   mode 0700, in RAM (dump's default, `/run/bko-holt/luks-headers`, is in
   RAM too).  The dump names each file (`luks2-header-UUID.img`; another
   container's with that UUID, a cloned disk's, `luks2-header-UUID-sdb3.img`).
2. Back up those files in the same snapshot as the system's files, at
   `/.bko-holt/luks-headers/FILE` (`luksfetch::REPO_DIR` in bko-holt).
   Same snapshot: the headers and the layout are from one moment.  With a
   `SNAPSHOT:SUBPATH` backup they go under SUBPATH, where `luks-headers`
   reads them.  The backup tool writes nothing to the system's disks: no
   mount point is made, or left, on the backed-up root, and a read-only
   root (Ubuntu Core's base snap) works.  It stages them in a staging root
   in RAM, every backup's since open question 15 (holt-json.md's open
   question 14, approved 2026-11-26; built for reference as
   `testvm/rescue/stage-backup.sh`, 289e231 and "rescue, holt-json,
   stick-config: review fixes for oq14", and proven with both archivers
   by `stage-test.py`, "What the staging root built"):
   1. Enter a private mount namespace (`unshare -m`, then `mount
      --make-rprivate /`), and check it is one: neither init's namespace
      nor the caller's.  No mount made in it is seen outside it.  The
      archiver runs as the tool's child, under a parent-death signal
      (SIGTERM), and gets the tool's SIGTERM and SIGHUP; its exit status is
      the backup's.  When it exits, every process left in the namespace
      (an ssh ControlMaster an sftp backend left, say) gets SIGTERM, then
      SIGKILL, and the stage is unmounted, so nothing keeps the backed-up
      file systems busy (a `cryptsetup close` or `zpool export` after the
      backup works).  Only a tool killed by SIGKILL can't: the archiver
      then gets SIGTERM, but what it started may stay.  Linux only: off
      Linux, sub-step 10 (no staging: the archiver's `--add-file`).
   2. Mount a tmpfs (64 MiB, mode 0700) at `/run/bko-holt/stage`.  Before
      that, the nearest of it and its parents that is there (`/run` on a
      normal boot, which has no `/run/bko-holt` until a dump made it) must
      be in RAM (tmpfs or ramfs; else refuse, and make nothing).  The
      missing ones are made, mode 0700 (bko-holt's own `/run/bko-holt` is
      0700).  S is `/run/bko-holt/stage/root`, mode 0755 until step 4 gives
      it the root's.  The path is fixed, so restic-bko finds the parent
      (below).  The empty `/run/bko-holt/stage` stays after (in RAM):
      removing it could detach another backup's staging, in its own
      namespace.
   3. Bind each file system backed up read-only at its own path under S,
      parents first: `mount --bind SRC S/PATH`, then `mount -o
      remount,bind,ro S/PATH`.  The bind is not recursive: that file
      system alone.  SRC is the file system's mount point, or a snapshot of
      it mounted elsewhere.  A child's mount point is a directory of its
      parent already (it is mounted there); one that isn't, under a
      read-only parent, is refused.  No symbolic link may be on S/PATH's
      way (a bind follows it, out of S).  Each SRC is walked into (`stat
      SRC/.`) before the namespace is made, so an expired automount (a
      systemd automount's `/efi` or `/boot`) is mounted again where
      systemd can see it; a bind that still finds the autofs mount (read
      from mountinfo, which triggers nothing) is refused, not backed up
      empty.
   4. The root file system can't be bound at S itself: S would then have
      no room of its own for `/.bko-holt`.  So it is bound read-only once
      inside the tmpfs (`/run/bko-holt/stage/rootfs`), and each entry of
      its top directory is: a directory, or any other file but a symbolic
      link, bound read-only at S/NAME (on an empty directory or file of
      S's tmpfs); a symbolic link, which can't be bound, copied with its
      target, owner, mode, times and extended attributes, and its SELinux
      label where SELinux is on (`cp -P
      --preserve=mode,ownership,timestamps,xattr[,context]`: named, so a
      failure to keep any of them is an error, as `cp -a`'s isn't), then
      checked (`getfattr -h -d -m -` of both the same).  Not its ctime or
      inode number.  On Fedora, Rocky and Leap, `/bin`, `/sbin`, `/lib`
      and `/lib64` are such links, each with its label.  S gets the root's
      owner, mode and times (neither archiver keeps the root directory's
      own).  A `/.bko-holt` of the root file system's own (a mount point
      an older backup left?) is left out, with a note: the name is the
      backup tool's.
   5. Make S/.bko-holt, mode 0700, in S's tmpfs; bind D read-only at
      `S/.bko-holt/luks-headers` and the machine's system.json ("Which
      copy wins", step 1) read-only at `S/.bko-holt/system.json`.
   6. Back S up.  rustic-bko: `rustic-bko ... backup [OPTIONS] --as-path /
      S`; the snapshot's `paths` is `["/"]`.  restic-bko has no
      `--as-path` (stock restic hasn't, nor our fork, 0.20.0+backotter.1):
      `cd S && restic-bko ... backup [OPTIONS] .`.  restic replaces `.`
      with S's entries, each at the tree's top (its
      `resolveRelativeTargets`), so the tree's paths are the system's.
      The snapshot's `paths` is S's own, `/run/bko-holt/stage/root`; it is
      the same every backup, so restic finds the parent.  Since restic
      runs in S, every path given to it (the repository, the password
      file, `RESTIC_PASSWORD_FILE`) is absolute.  A chroot into S was
      rejected: the archiver, its cache, its password file and what it
      reaches the repository with (ssh, DNS, certificates) would all have
      to be in S, so in the snapshot.
   7. Excludes: both archivers match an absolute pattern against the path
      they read, which is S's, never the system's.  rustic-bko applies
      `--glob` while it walks S, before `--as-path` maps the paths
      (rustic_core's ignore overrides); restic-bko matches `--exclude`
      against the absolute path in S.  So the backup tool writes each
      exclude as a system path and gives it with TOP before it, TOP the
      directory whose tree is the system's (S, or S/P for restic-bko's
      SUBPATH, sub-step 9): rustic-bko `--glob '!TOP/var/cache/**'`,
      restic-bko `--exclude 'TOP/var/cache/**'`.  `--glob '!/var/cache/**'`
      would leave out nothing, and say nothing.  A relative pattern (no
      leading `/`) matches anywhere, as it is.
   8. Neither archiver gets `--one-file-system` (`-x`, in any form: a
      bundle like `-vx`, `--one-file-system=true`, or a rustic profile's
      `[backup] one-file-system`): S is a file system of its own, so it
      would leave out everything.  The binds choose the file systems.  A
      mount not bound (`/proc`, `/run`, a scratch disk) shows as the root
      file system's own empty directory, as `-x` shows it.  The archiver's
      cache and the repository are its own, outside S.  (A profile's
      one-file-system would also leave out the binds under `/.bko-holt`,
      so the read-back after the backup, step 3 below, fails.)
   9. With a `SNAPSHOT:SUBPATH` backup P, rustic-bko gets `--as-path P`
      (`paths` `["P"]`).  restic-bko's tree is built at S/P, and it backs
      up P's relative path from S (`cd S && restic-bko ... backup sub` for
      `/sub`): the tree's top is P, and `paths` is S/P's
      (`/run/bko-holt/stage/root/sub`).  So each SUBPATH, and the whole
      system, has `paths` of its own, under both archivers: each finds its
      own parent, and `forget`'s default grouping (host and paths) keeps
      each one's history apart.  A machine's first staged restic-bko
      backup after unstaged ones (`paths` `["/"]`) finds no parent, and
      reads every file once; the backup tool can name one (`--parent
      ID`).
  10. Off Linux (the BSDs, illumos, Haiku) there is no private mount
      namespace: a nullfs or lofs mount would be seen by the whole system,
      and OpenBSD and Haiku have no bind mount.  So nothing is staged and
      nothing is mounted (holt-json.md's open question 23, approved
      2026-11-26; built for reference as `testvm/rescue/addfile-backup.sh`
      (POSIX sh), "What open question 23 built" and "What the review of
      open question 23 changed"; stage-backup.sh hands over to it off
      Linux only where bash is installed, which the BSDs' base systems
      don't have).  The archiver walks the system's own paths from `/`, and
      adds the tool's files with `--add-file PATH=FILE`, an option of
      both our archivers (a BackOtter patch of each fork): FILE is read
      read-only, from outside the tree, and goes in the same snapshot at
      PATH:
      1. `--add-file /.bko-holt/system.json=FILE` for the system.json in
         RAM, and `--add-file /.bko-holt/luks-headers/NAME=D/NAME` for
         each file of D (none off Linux today: those disks keep no LUKS2
         header).  FILE and D must be in RAM, on a mount that isn't
         backed up (below), so they aren't in the snapshot a second time
         at their own path.  The script refuses (exit 2) a FILE or D whose
         real directory (`cd -P`) is on a file system the backup walks;
         that it is in RAM, and where that is on systems that mount no
         tmpfs by default, is the backup tool's (holt-json.md's open
         question 31).
      2. Each added file keeps FILE's own mode, owner, times, extended
         attributes and flags, as the Linux bind keeps them.  The
         directories on its way that the tree hasn't (`/.bko-holt`,
         `/.bko-holt/luks-headers`) are made: mode 0700, the owner of the
         first FILE below them (by PATH), and that file's mtime as each
         of their times.  A directory the tree has keeps its own.  An
         added file is never taken from the parent snapshot: it is read
         every backup, and counted as new.
      3. The archiver refuses (exit 1, no snapshot saved) a PATH the tree
         has (unless an exclude or a read error left it out), a PATH
         with a non-directory of the tree on its way, a PATH not below
         the snapshot's path (`/`, or P under `--as-path P`), a PATH
         given twice or below another's, and a FILE that isn't a regular
         file (a symbolic link isn't followed).  PATH is absolute, with no
         empty, `.` or `..` part, and no `=` (the first `=` splits).  It
         refuses `--add-file` with stdin or a command's output, on
         Windows, and (rustic-bko) with `--ls`.  An added file that can't
         be opened or read when it is saved fails the backup too (exit 1,
         no snapshot), though a file of the tree's own that can't is
         only warned about and left out (restic-bko's exit 3): a snapshot
         without its system.json would be planned from the stick's copy.
      4. A `/.bko-holt` of the root file system's own is excluded, with a
         note (rustic-bko `--glob '!/.bko-holt'`, restic-bko `--exclude
         /.bko-holt`); the made `/.bko-holt` takes its place.
      5. The file systems backed up are the ones given, `/` always among
         them.  Every other mount point in the mount table (FreeBSD and
         DragonFly `mount -p`, NetBSD and OpenBSD `mount`, illumos
         `/etc/mnttab`, Haiku `df`) keeps its directory, its contents
         excluded (rustic-bko `--glob '!M/*'`, restic-bko `--exclude
         'M/*'`), as `-x` keeps a mount point.  Unlike Linux's binds, the
         directory's node is the mounted file system's root's, not the
         one under it.  A file system given below a mount that isn't is
         refused (only a bind could take it alone), and so is a mount
         point an exclude pattern can't name exactly (`*`, `?`, `[` or
         `\`).  Neither archiver gets `-x` (sub-step 8).  What lies under
         a mount point (files hidden there) can't be read off Linux, and
         isn't backed up (holt-json.md's open question 30).  A mount
         point that is a file, not given and not below another mount
         that isn't (`M/*` would leave out nothing): illumos' mntfs
         (`/etc/mnttab`) and sharefs (`/etc/dfs/sharetab`) are kept as
         the file they show, with a note (the restored file is the table
         at backup time, under the mount the system makes over it at
         every boot); any other is refused (exit 1), since the archiver
         would keep the mounted file in place of the one under it.
         Haiku's packagefs (`/boot/system`, `/boot/home/config`) is
         refused (exit 1): the packages, settings and the rest of the
         system lie under it, readable off Linux only through it, mixed
         with the packages' contents (holt-json.md's open question 29).
         So no Haiku backup is made yet.
      6. Excludes are system paths, as the archiver reads them: no TOP
         before them (sub-step 7 is the staging's).
      7. rustic-bko: `rustic-bko ... backup [OPTIONS] --add-file ... /`
         (`paths` `["/"]`); with a `SNAPSHOT:SUBPATH` backup P, `--as-path
         P /` and each PATH under P.  restic-bko: `restic-bko ... backup
         [OPTIONS] --add-file ... /` (`paths` `["/"]`); a SUBPATH backup is
         refused, since restic-bko has no `--as-path` (holt-json.md's open
         question 27).
      8. The archiver runs as the tool's child, with the tool's stdin (a
         password piped in, restic-bko's prompt; sh gives a command it
         starts in the background /dev/null unless told), and gets its
         SIGTERM and SIGHUP.  Nothing was mounted, so nothing is
         unmounted; a process the archiver leaves (an sftp backend's ssh)
         isn't stopped, as there is no namespace to sweep.
      Stock restic and rustic read such a snapshot as any other (a plain
      tree; `paths` `["/"]`): tested with stock restic 0.18.0 and 0.20.0
      and stock rustic 0.12.0 (restores), and since the review with stock
      restic 0.20.0's and stock rustic 0.12.0's `check --read-data`.

   load's restore leaves `/.bko-holt/luks-headers`, its files, and
   `/.bko-holt` when no raw volume is under it out of every tree, whatever
   the layout kept, so not even a bare mount point comes back.
3. Read them back from the new snapshot with `bko-holt luks-headers
   LAYOUT DIR --repo REPO --password-file FILE --snapshot ID` (DIR a new
   private directory; LAYOUT the snapshot's own, read back by
   `snapshot-layout`, "Which copy wins" step 3): exit 0 means the snapshot
   holds every header the layout names, each its size and SHA-256.
   Both read-backs run rustic-bko (the default `--archiver`), a restic-bko
   backup's too: bko-holt's restic-bko argv can't run yet (holt-json.md,
   "What the snapshot's own layout built"), and rustic-bko reads
   restic-bko's repository (stage-test.py).
   Anything else is a failed backup of that machine: the restore couldn't
   keep the disks' keys.  The snapshot stays in the repository, tagged
   `bko-unchecked` and never forgotten (below, "A snapshot whose read-back
   failed"; holt-json.md's open question 22).  Then wipe D and DIR (each
   file zeroed, then removed).
4. Only then write system.json (with that `layout`) to the stick, as
   below.  The backup's own copy went in the snapshot with the headers
   ("Which copy wins", step 1).

At the restore, bko-rescue fetches them once the repository's password is
in and the snapshot chosen, before the first plan: `bko-holt luks-headers`
into `h/` in its session's directory (0700, each file 0600), then every
`load` gets `--luks-header-dir` that directory.  Each file is checked
against the layout's size and SHA-256.  The layout is the snapshot's own
("Which copy wins" step 2, built: holt-json.md's open question 15), so an
older snapshot's headers are its own.  Only a snapshot from before the
backup tool kept its system.json uses the stick's copy, and its headers
may then differ (`header_mismatch`).  load's restore leaves `/.bko-holt/luks-headers` and its
files out of every tree, whatever the layout kept (and `/.bko-holt`, with
no raw volume under it), so the headers never land on the restored
disks, even when the layout given is another backup's.  A layout that kept headers needs a bko-rescue and a
bko-holt from 2026-11-26 or later: an older bko-holt's `stick --copy`
refuses it (`layout_refused`).  So every image's marker.py refuses a
bko-holt whose api `features` lack `luks_headers` (3100b25 or later), or
`snapshot_layout` (134286f or later: it reads each snapshot's own layout
and leaves its system.json out of the restore).

### Which copy wins

The backup tool writes `system.json` into the backup itself first, and only
then to the stick.  So the stick's copy is never newer than the newest backup.
It is often older: the stick gets a copy only from the backups made while it
was plugged in.

Where the backup keeps it (approved 2026-11-26 by the user, holt-json.md's
open question 15): in every snapshot, at `/.bko-holt/system.json`, beside
the kept headers' `/.bko-holt/luks-headers` (`snaplayout::SYSTEM_PATH` in
bko-holt).  With a `SNAPSHOT:SUBPATH` backup, under SUBPATH.  It is the
same document as the stick's copy, always with its `layout` (never
`layout_left_out`: the backup has no stick's room to fit).

What the backup tool must do (not built: it comes with the backup tool):

1. Write the machine's system.json, with this backup's `sequence` and the
   dump it just made as `layout`, to a private file in RAM, and stage it
   at `S/.bko-holt/system.json` ("LUKS2 headers in the backup", step 2's
   staging root, for every machine now, not only one that kept headers).
   Nothing is written to the system's disks.
2. Back up S, so the file is in the same snapshot as the system's files
   and the headers: the layout, the headers and the files are from one
   moment.
3. Read it back from the new snapshot with `bko-holt snapshot-layout OUT
   --repo REPO --password-file FILE --snapshot ID --install-id ID --json`
   (OUT a new private file): exit 0 means the snapshot holds this
   machine's layout, one load takes.  Anything else is a failed backup of
   that machine.  Then the headers' read-back ("LUKS2 headers in the
   backup", step 3) against that OUT.  A failed read-back leaves the
   snapshot in the repository, tagged `bko-unchecked` and never forgotten
   (below, "A snapshot whose read-back failed").  The first read-back
   that passes sets the machine's `layouts_since`.
4. Only then write system.json to the stick (below, "How it writes").

load's restore leaves `/.bko-holt/system.json` out of every tree, and
`/.bko-holt` when no raw volume is under it (built, 134286f), so the
record never lands on the restored disks.  An image built before that
doesn't (holt-json.md's open question 21, approved 2026-11-26): the
write-time check warns of such a stick (`snapshot_layout_missing`, below,
"Is this stick good enough?"), by the marker's `holt_features`.

At restore time:

1. Read the stick's copy and use its `backup` section to find the repository.
2. If the repository is reachable and its `repository_id` matches, use the
   `system.json` stored with the backup being restored (the newest one, unless
   the user picks another).  Built (holt-json.md's open question 15,
   "bko-holt-snapshot-layout"): once the password is in and the snapshot
   chosen, bko-rescue runs `bko-holt snapshot-layout` on that snapshot,
   the newest too, with the chosen machine's install ID.  bko-holt checks
   the file as `stick --copy` checks the stick's and writes its `layout`
   for load; bko-rescue then fetches the headers from the same snapshot
   against it.  A snapshot from before the backup tool kept the file
   (`no_system_json`) uses the stick's copy, as below.
3. If not, restore from the stick's copy, and say how old it is (`written`,
   `sequence`).  Built: Disks says "This backup holds no disk layout of its
   own (it was made before backups kept one): the stick's copy is used,
   written ..." with the stick's `written` in the machine's zone
   (`sequence` isn't in `stick --json`'s machine rows).  When the
   backup's own differs from the stick's copy, Disks says the backup's is
   used (rescue-screens.md, Snapshot).  A kept header then may be another
   backup's: the fetch is `header_mismatch`, and bko-rescue says to
   choose the newest backup.

### A snapshot whose read-back failed

Approved 2026-11-26 by the user (holt-json.md's open question 22).  A
read-back after the backup that fails ("Which copy wins" step 3,
`snapshot-layout`; "LUKS2 headers in the backup" step 3, `luks-headers`)
makes it a failed backup of that machine.  The snapshot stays in the
repository, and bko-rescue lists it.  If its staging failed, it holds no
`/.bko-holt/system.json`, and bko-rescue would take it for a backup from
before and plan it from the stick's copy: some other backup's layout.

What the backup tool must do (not built: it comes with the backup tool):

1. Tag the snapshot `bko-unchecked`: `rustic-bko ... tag --add
   bko-unchecked ID`, or `restic-bko ... tag --add bko-unchecked ID`.
   Both archivers save the tagged snapshot anew, under a new ID, and
   remove the old one; its `time`, tree, `paths` and other tags stay.  The
   tool says the backup failed, that the snapshot stays in the
   repository tagged `bko-unchecked` (its files may still be good), and
   names both IDs.  If the tag fails too (the repository can't be reached
   any more, say), it says that as well; `layouts_since` (step 4) still
   catches the snapshot when it holds no system.json.
2. Never forget it: every `forget` the tool runs keeps such snapshots,
   whatever its policy says: rustic-bko `forget --keep-tags bko-unchecked`
   and restic-bko `forget --keep-tag bko-unchecked`, beside the policy's
   own keep options (a snapshot so kept stays, both archivers' rule).  The
   tool never forgets one by ID, and never removes the tag.  Only the user
   removes one, by hand (`forget ID`).  The tool's status says how many it
   keeps.  (The tool's forget policy itself isn't designed yet; this is
   the one rule it must keep.)  One exception (the user, 2026-12-22): a
   snapshot labelled `bko-raw` is one raw volume's image, not a backup, and
   bko-stick-backup removes those its own stopped run left (stick-backup.md,
   "Raw volumes").
3. Write nothing to the stick for that backup (step 4 of "Which copy
   wins" isn't reached): the stick keeps the copy of the last backup that
   passed.
4. `layouts_since`: once a `snapshot-layout` read-back passes for the
   first time, keep that snapshot's `time` (UTC, whole seconds rounded
   down) in the tool's own state (`/var/lib/backotter/layouts-since`,
   beside the install ID), and write it as `layouts_since` in every
   system.json after (the stick's copy and the backup's own), never
   moved.  It belongs to the repository: a machine moved to another
   repository (another `repository_id`) gets it again from that
   repository's first such snapshot.  The state file is part of the
   system the tool backs up, so a restore or a reinstall can take it
   back or remove it (review of open question 22).  So before it writes
   a system.json, the tool takes the earliest `layouts_since` it can find
   for the same `repository_id`: its state file's (kept with the
   `repository_id` it is for), the stick's copy's, and, when neither has
   one, the newest own system.json among the machine's snapshots (read
   by `snapshot-layout`).  When that system.json has
   `layouts_since_unread: true`, a backup that may say the time couldn't
   be read: bko-store writes the same key on, and no time, and bko-backup
   looks in the backups before it.  It sets a new time only when none has
   one, and keeps the earliest in its state.  Otherwise a lost state file
   would move `layouts_since` later, and a failed backup between the two
   times whose tag (step 1) failed too would look older.  The snapshot's
   time is the machine's clock: a clock set back after it can make a later failed
   backup look older, which the tag (step 1) still catches.

At the restore (built 2026-12-07, bko-rescue): Snapshot shows
"unchecked" in a tagged backup's tag column, before "newest" or its other
tags, and a line under the list says what it means.  When the newest is
unchecked, a first row "(none: choose a backup)" takes the focus, and
Enter there chooses nothing and says to pick a backup (holt-json.md's
open question 28, built 2026-12-07).  On Disks, for a
snapshot tagged `bko-unchecked`, or one at or after the chosen machine's
`layouts_since`, bko-holt's `no_system_json` is a problem screen ("this
backup's layout is missing": Back, Report; no Try again, which would say
the same), never the stick's copy.  A backup before `layouts_since`, or
of a machine whose stick copy names none, falls back to the stick's copy
as before.  A typed address has no `layouts_since`: only the tag tells
there.  A
`layouts_since` bko-rescue can't read counts as the earliest time (every
backup must then hold its own).  A stick's bko-holt whose api doesn't
list `layouts_since` drops the time (holt-json.md's open question 32,
built 2026-12-08): when the machine's row then has none, the stick's
copy is still used, and Disks says the backup may be one whose check
failed and that a newer image on the stick can tell.

bko-stick-backup (docs/design/stick-backup.md) doesn't do the same, and
needn't: its snapshots hold no `/.bko-holt/system.json` (each run's
layout is saved beside the repository, `layouts/STAMP.json` and
`layout.json`), bko-rescue never reads its repository, it forgets
nothing, and bko-stick-restore already restores the last snapshot whose
read-back passed (README.txt's "Checked snapshot:", restorable.json),
marking newer ones "not checked".  A tag would be one more write to a
repository whose check just failed, for nothing that reads it.

That held for the old stick layout.  backup-store.md (approved
2026-12-07, built 2026-12-09) changes it: in the one layout every backup
location uses, "checked" is the `bko-unchecked` tag alone (bko-stick-backup
now saves each snapshot tagged and removes the tag once its read-back
passes; restorable.json stays only as GRUB's flag), and bko-rescue reads
bko-stick-backup's repository.
Until an old stick's folder has moved (backup-store.md, open question
2), bko-rescue reads the old layout read-only.  That reader must keep
open question 28's row right: it treats every snapshot of a machine
newer than the machine's README.txt "Checked snapshot: ID" as tagged
`bko-unchecked` (bko-stick-restore's own rule, "not checked").  So an
old stick whose newest run failed its read-back gets the "(none: choose
a backup)" row.  holt-json.md open question 46 (approved 2026-12-08,
built 2026-12-09): before the move, bko-stick-backup tags such snapshots
`bko-unchecked` (all of them with no README.txt; the newest only with a
README.txt that names no usable ID).  As built, bko-rescue's scan lists an
old stick's folder that hasn't moved but doesn't open it (its snapshots
are of `/mnt/bko-src` and carry no layout): its next backup moves it, and
bko-stick-restore reads it meanwhile.

## Finding the stick at backup time

The backup tool writes to a stick only if all of these hold:

1. It's a whole disk whose image file system (partition 1's ISO9660 on the
   Linux image; the root UFS/FFS on a BSD image, see the table above) contains a
   readable `/.disk/backotter.json` (mounted read-only, `nosuid,nodev,noexec`).
2. Partition `config_partition.number` exists with exactly the recorded size,
   is FAT with the recorded label and serial, and holds `/backotter/stick.json`
   whose `image_id` matches the marker's.
3. Nothing on the disk is in use: no partition mounted (except by the tool
   itself), no holders in sysfs (md, LVM, LUKS, device-mapper), not part of a
   ZFS pool, and not the disk holding `/`, `/boot` or the ESP in use.
4. It's removable or on USB (`lsblk` RM=1 or TRAN=usb).  Otherwise the tool
   refuses unless given `--allow-fixed-disk /dev/X` naming that exact device,
   which tests in QEMU need.
5. Exactly one disk passes.  If several do, the tool lists them (`stick_id`,
   `name`, size, serial) and needs `--stick`.  It never picks one itself.

If 1 passes but 2 doesn't, the message depends on why: no partition with the marker's number at all
means "written with a file-copying tool, write the image raw"; a partition
that's there but different means "repartitioned or reformatted since writing".

### How it writes

1. Mount the config partition with `-o flush` (and the same
   `nosuid,nodev,noexec`).
2. Write `system.json.new`, fsync it, rename the current file to
   `system.prev.json` (with its `.sha256`), rename `.new` into place, write the
   new `.sha256`, fsync the directory.  bko-holt's `write_steps` gives these
   steps for each answer of `stick_write` (below), in order (holt-json.md's
   open questions 24 and 44).  Some answers remove older copies first.
3. Unmount, mount again read-only, check the sha256, unmount.

### Room on the partition

A system.json is read up to 64 MiB (bko-holt's `SYSTEM_MAX`), and each
machine's restore logs may take 22 MiB: the 10 newest of 2 MiB, and the
one being written (more under a wrong clock: holt-json.md's open question
26).  So before step 2, with the partition mounted, the backup tool calls
`stick_write` (below), which checks the room with `room_check(marker,
len, room)` in bko-holt's `src/stick.rs` (holt-json.md's open question
13, approved 2026-11-26):

- `len` is the new system.json's size in bytes.
- `room` is what the mounted partition says: `free` (statvfs `f_bavail`
  times `f_frsize`), `cluster` (`f_frsize`), whether this machine's folder
  is there (`folder`), the sizes of its `system.json` and
  `system.prev.json` (None where one is missing), whether
  `system.prev.json.sha256` is there (`prev_sum`), the size of each file
  in its `restore-logs/` (None when that folder isn't there), whether
  other machines have folders on the stick (`others`), and the size of
  each of bko-rescue's bug reports in `backotter/reports` (`reports`,
  empty when there are none): exactly the files bko-rescue counts and
  removes, `bko-report-YYYYMMDD-HHMMSS.txt` and
  `bko-report-YYYYMMDD-HHMMSS-UNREDACTED.txt` (`report.rs`'s
  `report_stamp`); other files there aren't reports.  The backup tool
  never removes reports: only bko-rescue does.  A
  `system.json.new` left by a write that failed is removed first.
- It refuses `system_too_big`, a system.json over `SYSTEM_MAX`: a stick's
  bko-holt wouldn't read it.  It refuses `stick_full` when the file and
  its `.sha256` don't fit: step 2 makes the machine's folder if it isn't
  there, writes the new file while the old two stand, and frees the old
  `system.prev.json` (and its `.sha256`, if there) only after.  The
  approved text said the tool warns when the partition can't hold the
  file; it refuses, since that write would fail anyway.
- The backup tool doesn't call `room_check` itself.  It calls
  `stick_write(marker, system, len, room)` (holt-json.md's open question
  16, approved 2026-11-26), `system` the machine's system.json as it
  wrote it into the backup and `len` its size as printed.  The answer is
  one of three.  It tries, in order (holt-json.md's open questions 24
  and 44, approved 2026-12-07 and 2026-12-08): the whole file beside the
  machine's older copies, the whole file once only its
  `system.prev.json` is gone, the whole file once both are gone, `body`
  beside them, `body` once they are gone, then nothing.
  - `Whole`: `room_check` took the file.  Write it as "How it writes"
    says, and say its warnings.  With `remove_prev` (holt-json.md's open
    question 44, approved 2026-12-08): it fits only once the machine's
    `system.prev.json` is gone, and the machine has both copies.  Remove
    `system.prev.json` and its `.sha256` first, fsync the directory, then
    write the whole file as above while the old `system.json` stands: it
    becomes `system.prev.json` as usual.  Say `text`.  Not for `body`:
    it is a few KiB.  With `remove_old` (holt-json.md's open
    questions 19 and 24, approved 2026-11-26 and 2026-12-07): it fits
    only once the machine's older copies are gone (`body` may fit beside
    them; the layout comes first).  Remove them first, as for
    `WithoutLayout`'s `remove_old` (the folder stays), fsync the
    directory, then write the whole file as above (nothing becomes
    `system.prev.json`), and say `text`.
  - `WithoutLayout`: the whole file was refused, even once the older
    copies are gone.  Write `body` in its
    place, as "How it writes" says, its `.sha256` of `body`'s bytes.
    `body` is system.json without `layout`, with `layout_left_out`
    saying why (a few KiB; `without_layout` makes it).  So the stick
    still finds the backup, and it never plans onto an older layout.
    Say `text`: why, and that bko-rescue reads the layout from the
    backup at restore time ("Which copy wins" step 2, open question 15);
    and what makes room, when room would help.
    Say `body`'s own warnings too.  With `remove_old`, `body` fits only
    once the machine's older copies are gone, as they would be for
    `RemoveOld`, and the whole file doesn't fit even then: remove them first (the folder stays), fsync the
    directory, then write `body` as above.  With no system.json there,
    nothing becomes `system.prev.json`.
  - `RemoveOld`: even `body` doesn't fit, even once the older copies are
    gone.  Write nothing.  Remove the machine's `system.json`,
    `system.prev.json`, their `.sha256` files and a `system.json.new`,
    then its folder if nothing else is in it (its `restore-logs/` stay).
    Say `text`: what was removed and why, and that this stick can no
    longer find the machine's backup.  fsync the machine's folder, or
    `machines/` when the folder itself went (`write_steps`' `SyncDir`),
    then unmount.
  Without `remove_old`, the old `system.json` stands until the new file
  is written and fsynced: a write cut off before then leaves the stick
  choosing it (with `remove_prev`, the old `system.prev.json` is already
  gone).  Only the two renames and the small `.sha256` come after,
  when the stick can choose no copy for the machine.  With `remove_old`,
  it can choose none from the removal until the new `.sha256` is
  written, the whole write of the new file included; if the power goes
  or the stick is pulled then, the stick can't find that machine's
  backup until the next backup writes one.  That is the price of keeping
  the layout (restore fidelity first).
  On any answer the backup itself succeeds: its own system.json, layout
  and all, was written first.  The schema check of "Is this stick good
  enough?" takes what is written: `system` for `Whole`, `body` for
  `WithoutLayout` (it has no dump, so only its own schema is checked),
  nothing for `RemoveOld`.  `system.prev.json` may still hold an older
  layout after `WithoutLayout`; nothing reads it at restore time.  The
  next write tries the whole file once both copies are gone before
  `body` beside them, so the stick gets the whole file back at the first
  backup where it fits then.
- It warns `stick_room_short` when, once written, the partition can't
  also hold the machine's 22 MiB of logs, less what its logs take now,
  but never less than one more log of 2 MiB (under a wrong clock more
  than 10 may be there, none goes, and the next log still needs its own
  room: holt-json.md's open question 26); plus a cluster for
  `restore-logs/` when it isn't there.  The tool writes, and says the
  warning's words, as for "Is this stick good enough?".
- Each file and folder is counted in whole clusters, each `.sha256` as
  one.  The words round the room down and the need up to 0.1 MiB, so the
  two never print equal.  They say to remove other machines' folders,
  and to copy bko-rescue's bug reports off the stick and remove them
  (with the room they take, rounded up), each only when there are some;
  else to free room on the partition.  On an older image's smaller
  partition they say to write a newer image, by its size (256 MiB), not
  its date.
- bko-rescue's bug reports (`backotter/reports`) take room from the same
  partition (holt-json.md's open question 17, approved 2026-11-26 and
  built that day as far as it can be before the backup tool).  bko-rescue keeps the 5 newest (`REPORTS_KEPT`), each
  `bko-report-STAMP.txt` with its `bko-report-STAMP-UNREDACTED.txt` as one
  pair, newest by STAMP (a UTC time); the pair it just wrote always stays.
  It removes older pairs after it writes a new file, as it does the logs,
  but only when the new stamp is later than every other pair's: else a
  clock is wrong, it removes nothing, and the screen says so (open
  question 20, built 2026-12-07, 17df585b).  So a pair stamped in the future
  stops the removal until it is copied off, and there may be more than 5
  pairs.
  Before it saves one, it refuses when the save would leave the partition
  under 22 MiB free (`REPORT_ROOM_MIN`, `LOG_MAX` x (`LOGS_KEPT` + 1)),
  the pairs it removes after counted as freed, and when the file doesn't
  fit beside them first; the report stays in RAM, and the screen says to
  copy the other reports off the stick on another computer (when there
  are none, files not needed).  A folder it can't list doesn't stop the save:
  the copy goes ahead unchecked and nothing is removed, as when statvfs
  fails.  A file over 64 MiB
  (`REPORT_MAX`) isn't copied.  Each file and folder counts in whole
  clusters, as statvfs gives them on the mounted partition.  So reports
  never take the room a machine's logs need, and `room_check` keeps no
  room for reports to come: those there now are in `free` already.  Five
  pairs at their cap would be 640 MiB, more than the partition: the
  22 MiB floor, not a reserve, is what bounds them.

## Finding the config at boot

On the stick, the restore code looks only at the disk it booted from:

1. The medium casper mounted at `/cdrom` gives the boot disk: `findmnt`'s
   SOURCE, then `lsblk`'s PKNAME, or SOURCE itself if casper mounted the whole
   disk (the hybrid image is valid ISO9660 from sector 0 too).  Its
   `/.disk/backotter.json` gives the config partition's number.  That
   /cdrom is the stick the firmware booted, even with other sticks plugged
   in, is the image's doing since 2026-12-05: each build has its own casper
   UUID, GRUB passes casper `live-media=` with its own stick's partition 1,
   and `bko-stick-backup`'s first run gives the stick its own GUIDs
   (ro-boot.md, "Two sticks").  `bko-stick-backup` and `bko-realworld-1a`
   also refuse when that can't be trusted, and since 2026-12-09 so does
   `bko-holt stick` (`two_sticks`, the same rules, read-only).  The BSD
   images find the boot disk from the device their root is mounted from, the
   Haiku image from the device of `/boot` (its marker is
   `/boot/.disk/backotter.json`).
   illumos' root is a RAM disk, on no disk: there the boot disk is the one
   whose partition of the marker's number has the marker's size, and whose
   first sector has its FAT label and volume serial (random per build, so a
   disk of the machine being rescued doesn't carry it by chance).  Only that
   sector of each disk is read; nothing is mounted to find it.  Every stick
   written from one image matches, so if two do, it can't tell which one it
   booted from: it says so and asks for the other to be removed, rather than
   pick one.
2. It never scans other disks for a `BACKOTTER` label: a second stick, or a
   disk of the machine being rescued, could carry one.
3. The config partition is read through bko-holt, mounted nowhere (`bko-holt
   stick --json`, and `stick --copy` for the layout), and mounted read-write
   only to save a restore log.
4. If there's one machine directory, it's proposed.  If there are several, the
   one whose `dmi.system_uuid` matches this machine is preselected, otherwise
   the user chooses.  Before anything is written, a confirmation screen shows
   the hostname, the date of the backup being restored, and every disk that
   will be overwritten (model, serial, size).  Restoring is destructive, and
   with several machines on one stick, picking the wrong one is the real risk.
5. If the checksum fails, the schema isn't in `system_schemas`, or the config
   partition is missing, the stick says so and offers to continue by typing the
   backup location by hand.

### Restore logs

When a restore fails, the repository may be unreachable, the machine's disks
half-written, and the stick's root filesystem is in RAM: the config partition is
the only storage left that survives a reboot.  So every restore, successful or
not, writes `restore-logs/<UTC timestamp>.log.gz` under its machine directory,
capped at 2 MiB compressed, keeping the 10 newest.  The new log is written
before the oldest is removed, so a machine's logs take up to 22 MiB.  A log
whose stamp isn't later than every other log there removes none
(holt-json.md's open question 26): a clock is wrong, this computer's or the
one that saved the later log, and the end screen says so, with the latest
stamp.  The log just written is never removed.  So under a wrong clock a
machine may keep more than 10 until the far-off log is copied off; the
backup tool's room check still keeps room for the next one.  The
backup tool warns when the partition can't hold them (holt-json.md's open
question 13, "Room on the partition" above).  It's also copied to the
repository when that's reachable.  Logs name hosts, devices and paths, never
passwords.

## Repairing the config partition

Cheap sticks yanked mid-write are how FAT gets corrupted.  `backotter stick
repair` makes the same checks as a write (marker present, the config partition's
number and size as recorded) and runs `fsck.vfat -a` on the config partition.
When the file system is then clean, its label and serial are the recorded ones
and only `stick.json` is bad, it writes that file again, nothing else, and asks
nothing (decided by the user, 2026-12-22; bko-backup.md, "Stick update").
Only if more than that is wrong, or that file can't be written, and only
after the user confirms, it reformats the config
partition with the recorded label and serial and writes `stick.json` again,
keeping `stick_id` if it could still be read.  It is the one command that
formats anything, and it never touches the rest of the stick.

## Is this stick good enough?

A generic stick can sit in a drawer for years.  At each write, the backup tool
compares `system.json`'s `requirements` with the marker:

- every `zfs_features` entry must be in the marker's `zfs.features`, or the
  stick can't import the pool;
- the schema must be in `system_schemas`, and `layout`'s schema (the dump's)
  in `dump_schemas`, or that stick's restore refuses it (holt-json.md's open
  question 11, built 2026-11-26).  A marker with no `dump_schemas` counts as
  `[1]`.  The check is `schema_warnings(marker, system)` in bko-holt's
  `src/stick.rs` (codes `system_schema_unread` and `dump_schema_unread`,
  each with its words): the backup tool calls it before each write, on
  the document it writes (`body` when "Room on the partition" leaves the
  layout out).  A
  `layout` that isn't an object gets no dump warning, and the dump's
  `format` isn't checked here (the restore refuses a foreign one);
- the marker's `holt_features` must list `snapshot_layout` (holt-json.md's
  open question 21, built 2026-12-07): every snapshot the backup tool makes
  holds `/.bko-holt/system.json`, and a stick's bko-holt without it
  restores the file onto the disks and plans every backup from the
  stick's copy.  `schema_warnings` gives `snapshot_layout_missing`, on any
  document (with or without `layout`), with its words; a marker with no
  `holt_features` (from before 2026-12-07) is warned too, as it can't tell;
- the marker's `holt_features` should list `layouts_since` (holt-json.md's
  open question 32, built 2026-12-08, 385dda00): a stick's bko-holt
  without it drops the machine's `layouts_since`, and an older bko-rescue
  doesn't know `bko-unchecked`, so a backup whose read-back failed and
  that holds no system.json is planned from the stick's copy, perhaps
  with no warning (a bko-rescue newer than the image's bko-holt says it
  can't tell).  `schema_warnings` gives `layouts_since_missing`, on any
  document, with its words; a marker with no `holt_features` is warned
  too.  marker.py only says so on standard error, so an image built from
  an older holt-bin is still made;
- when system.json's repository is on a rest-server that wants a login (a
  user's name in its address), the marker's `holt_features` should list
  `repo_file` (bko-backup.md, BB12, 2026-12-22): without it the stick
  can't log in, and bko-rescue stops at Repository.  `schema_warnings`
  gives `rest_login_unsupported`, for a marker with no `holt_features`
  too;
- for kernel modules, the backup tool can't check the stick's module list from
  the marker alone; schema 1 only warns when the machine runs a newer kernel
  series than the stick (say 7.2 against 7.0);
- a machine with a bcachefs file system can be restored from the Linux image
  only with Secure Boot off: the image's bcachefs module is built by DKMS and
  isn't signed.  The tool warns when the machine has bcachefs and booted with
  Secure Boot on.

A failure is a loud warning, not an error: the config is still written, since
an old stick that can fetch the repository location is better than nothing.

### A stick newer than the machine

The check above only catches a stick that is too old.  A stick whose OpenZFS is
newer than the machine's (2.4 against Debian 12's 2.1, say) passes it, and is
the more dangerous case: a plain `zpool create` enables every feature the
stick knows, some of which go active at once (`spacemap_v2`, `log_spacemap`).
The restored machine's own, older OpenZFS then refuses to import its root pool,
and a restore that looked fine leaves a machine that won't boot.  The same
happens to a `bpool` created without `compatibility=grub2`: GRUB can't read it.

So the restore never creates a pool with the stick's defaults.  It creates each
one with exactly the features the dump's `storage` recorded, starting from none:
`zpool create -d -o feature@X=enabled …` for each, plus `-o compatibility=…`
when the pool had one.  A recorded feature the stick doesn't know is left off
(the write-time check already warned about it), and the restore says so; it
fails only when the pool's layout or properties can't do without it (`draid`,
`zstd_compress` for `compression=zstd`, `longname` for names over 255 bytes).
The stick never runs `zpool upgrade` on a pool, new or imported.

Importing a pool that already exists follows OpenZFS's own rules: an unknown
feature that is only enabled doesn't matter, an unknown active feature that is
only needed for writing allows a read-only import, and any other unknown active
feature means the stick can't import the pool at all.

## What's built

- `marker.py` makes the marker and the config partition's image (`mkfs.vfat` and
  mtools, so no root or loop mount) for every platform; `make-img.sh` appends
  it to the Linux image and adds `/.disk/backotter.json`, and
  `make-img-bsd.sh` hands both to a BSD's own `build.sh`.
- `boot-test.py` boots the image as a USB stick by default (`--media cdrom` for
  the old way), runs `stick/PLATFORM/checks.sh`, and checks from inside that the
  live system finds the config partition the way "Finding the config at boot"
  says, and can write to it.
- The restore side's config reader is bko-holt's (`stick --json`, and
  `stick --copy` for a machine's layout); bko-rescue writes the restore logs.
- The schema half of "Is this stick good enough?" is built, as a function
  for the backup tool (`stick.rs`'s `schema_warnings`); the marker carries
  `dump_schemas` from the image's own bko-holt.
- "Room on the partition" is built, as a function for the backup tool
  (`stick.rs`'s `room_check`), and every image's build script makes a
  256 MiB partition (marker.py's `CONFIG_MIB`; each BSD, illumos and Haiku
  `build.sh` checks config.img has its `CONFIG_SECTORS`).  The images in
  use are older: their next build gets it.
- What the stick holds after a refused write is built as far as it can be
  before the backup tool: `stick.rs`'s `stick_write` and `without_layout`
  (the decision and the layout-less copy, with their words, in the order
  of open questions 19, 24 and 44: the whole file beside the older
  copies, the whole file once only `system.prev.json` is gone, the whole
  file once both are gone, `body` beside them, `body` once they are
  gone, then nothing), `write_steps` (the steps the backup tool takes
  for each answer, in order), `stick --copy`'s words for a
  `layout_left_out`, each `stick --json` row's `layout` (open question
  18), and bko-rescue's words for a system.json with no layout: on
  Machine before the password, and on Disks, each with the advice for its
  reason (holt-json.md's open questions 16 and 18).
- Bug reports on the stick (holt-json.md's open question 17): bko-rescue
  keeps the 5 newest pairs (more under a wrong clock: open question 20)
  and refuses a save that would leave under 22 MiB (`report.rs`, statvfs
  in `ffi.rs`); `room_check` takes the
  reports' sizes in `Room.reports` for its words.
- The restore side of "LUKS2 headers in the backup": `bko-holt
  luks-headers` (`src/luksfetch.rs`, also the backup tool's read-back),
  `stick --copy`'s `luks_headers` count, load's restore leaving the
  headers out of the tree, and bko-rescue's fetch before the first plan.
- The staging root ("LUKS2 headers in the backup", step 2; holt-json.md's
  open question 14), for reference: `testvm/rescue/stage-backup.sh` does
  it for both archivers, and `stage-test.py` proves it (289e231 and
  "rescue, holt-json, stick-config: review fixes for oq14",
  `stage-recorded.txt`): the default stage path, excludes at S's path,
  SUBPATH backups with paths of their own, the archiver's leftovers
  stopped.  The backup tool's own staging waits for it.
- Off Linux (step 2, sub-step 10; holt-json.md's open question 23):
  `--add-file PATH=FILE` in both our archivers, and for reference
  `testvm/rescue/addfile-backup.sh` (stage-backup.sh runs it off Linux
  where bash is installed), proven on Linux by `addfile-test.py`
  (`addfile-recorded.txt`); its mount table readers are checked on each
  system's format by `addfile-mounts-test.py`, not yet on the systems.
  It needs new releases of both forks before any image has it; the
  backup tool's own call waits for the backup tool.  Haiku is refused
  until open question 29 is answered.
- "Which copy wins" step 2 on the restore side (holt-json.md's open
  question 15): `bko-holt snapshot-layout` (`src/snaplayout.rs`, also the
  backup tool's read-back), load's restore leaving `/.bko-holt/system.json`
  out of every tree, and bko-rescue asking the chosen snapshot for its own
  layout, then its headers, before the first plan; the stick's copy only
  for a snapshot without one.
- The marker's `holt_features` (holt-json.md's open question 21):
  marker.py writes it, every platform's boot test checks it
  (`holt-features`), `stick --json` gives it in `image`, and
  `schema_warnings` warns when it lacks `snapshot_layout`.  The images in
  use are older: their next build gets it.
- "A snapshot whose read-back failed" on the restore side (holt-json.md's
  open question 22): `stick --json`'s `layouts_since`, and bko-rescue's
  mark on Snapshot and its problem screen for such a backup.  Its review
  (4edd89f8): a null `layouts_since` is read as absent; a lost state
  file never moves it later (step 4).  A stick built before open
  question 22 knows nothing of either: holt-json.md's open question 32,
  built 2026-12-08 (385dda00, b90af307): the api feature `layouts_since`,
  the write-time warning `layouts_since_missing`, and bko-rescue's words
  on Disks when its bko-holt lacks the feature.  The image round's check
  that holt-bin and rescue-bin go together waits for RT9.
- Not built: the backup tool's stick module (and so no system.json carries a
  `layout` yet), its keeping of the LUKS2 headers in the snapshot (steps
  1 to 4 above, step 2's staging as stage-backup.sh does it), its
  staging and read-back of each snapshot's
  system.json ("Which copy wins", steps 1 to 4), its tag and forget rule
  for a snapshot whose read-back failed and its `layouts_since` ("A
  snapshot whose read-back failed", steps 1 to 4), its call of `stick_write` (with `Room.reports` filled
  from `backotter/reports`) and its doing of `write_steps` on the mounted
  partition for the answer, the rest of the write-time check (ZFS features, kernel,
  bcachefs), and `backotter stick repair`.  They come with the backup
  tool.

## Decisions (2026-10-29)

1. The config partition is 32 MiB, FAT16 (FAT32 needs about 33 MiB or more).
   The marker records the size, so a later image can change it.  Changed
   2026-11-26: 256 MiB on every image, still FAT16 (holt-json.md's open
   question 13).
2. Restore logs go on the stick, capped as above, and to the repository.
3. Several machines per stick are supported from schema 1.
4. No key file on the stick; `credential.kind` leaves room for one.
5. `backotter stick repair`, not a reset: fsck first, reformat only on failure.
