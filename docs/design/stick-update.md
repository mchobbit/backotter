# Updating a rescue stick and keeping its backups (`bko-backup stick update`)

Status: approved by the user 2027-01-02, with U1 to U4 as recommended. Built
("As built", at the end); not yet tried in QEMU or on a real stick.

Words used here: partitions 1 to 3 are the **rescue system**; partition 3 also holds the stick's
**settings**; partition 4, `BKOBACKUP`, holds the **backups**. "The PC" is the computer the command
runs on.

## In short

    sudo bko-backup stick update --serial SERIAL IMAGE

It runs on a Linux PC with the stick plugged in. It replaces the rescue system, puts the settings
back, never writes in partition 4, and then proves that the backups still open. If it is stopped,
the stick may not start a computer until the same command is run again. The backups are whole
all the time.

It is a second command beside `bko-backup stick write` (distribution.md, "Writing the USB stick"),
which erases a stick and refuses one that holds backups. The two share the code that checks the
image, finds and locks the stick, and saves the settings. So no second program has to be kept right.

## Decisions (the user, 2027-01-02: all as recommended)

| | Question | Recommendation | Why, and the alternative |
|---|---|---|---|
| U1 | Where does it run? | On another Linux PC only, for now | The settings are then saved on that PC's disk, which survives a power cut. Started from the stick itself, they would be in memory only, and a power cut would lose them and leave a stick that starts nothing. |
| U2 | Which images does it take? | A signed release, or your own image with `--sha256 SUM` | `stick write` takes signed releases only, and no release keys exist yet, so a signed-only tool couldn't be used today. With `--sha256` it says that the image isn't signed. |
| U3 | How does it prove that the backups open? | It asks for the backup password before the first write, opens the backups with it, and opens them again at the end | Without a password it can only see that the files are there. Pressing Enter skips this, and the result then says "not proven". |
| U4 | A stick with the old layout and too little room? | Refuse, with advice | A "move the backups to 5 GiB" command could be built later. It isn't part of this design. |

## What the user sees

1. Without `--serial`, it changes nothing. It lists each BackOtter stick (model, size, serial number,
   name) and the command to type. Two sticks with the same serial number: it refuses, and asks for
   one to be taken out.
2. With `--serial`, it does every check below, asks for the backup password (U3), and shows:
   the stick; the computers that have backups on it, with the newest backup of each; the date of the
   old and of the new rescue system, with a warning when the new one is older; what is kept and what is
   lost on partition 3; and that the stick may not start a computer until the update has finished.
3. Only the word `UPDATE`, typed at a terminal, starts it. No option skips that.
4. It ends with "updated", what was compared, and what was proven about the backups.

## What it will do

- **Check the image** before anything else: its signature, or its SHA-256 sum; that it is a BackOtter
  rescue image for Linux with partitions 1, 2 and 3 and nothing more; and its tables' checksums.
- **Check the fit.** Partition 3 of the image must end before partition 4 starts. What follows
  partition 3 in the image's file (padding and the image's own end table) is never written: the
  stick's end table is at the stick's end. So an old stick is refused only if it truly has no room.
  The stick's end table keeps its place and its size (today 63 sectors), after partition 4.
- **Keep partition 4's entry** as it is: number, start, size, type, GUID, name and attributes.
- **Keep the IDs** of the disk and of partitions 1 to 3, so that a computer's firmware entry for this
  stick still works.
- **Keep the settings:** everything in partition 3's `backotter/` folder but the items below. That is:
  - `authorized_keys`, `ssh_host_ed25519_key`, `boot.env`;
  - `settings.json` (the stick's name, and where a computer's backups have moved to);
  - `machines/` (each computer's record and restore logs), `reports/`, `realworld/`;
  - any other file the user put in that folder.
- **Keep the stick's ID** (`stick_id` in `stick.json`). Partition 4 names it, and `bko-stick-backup`
  refuses a stick where the two differ.
- **Take from the new image:** `bin/`, `README.txt`, and the rest of `stick.json`.
- **Read back** everything it wrote from the stick itself, past the cache, and compare it.

## What it won't do

- Write in partition 4, mount it writable, or repair it. Every write goes through one function that
  refuses an address in partition 4.
- Start a write when the backups don't open. They are in danger already, so copy them off first.
- Keep files at the top of partition 3, outside `backotter/`, or the old partition tables in
  `backotter/stick-backup/`. The question names what will be lost.
- Take a stick without partition 4 (use `stick write`), one whose partition 4 isn't
  `bko-stick-backup`'s, or one whose backups an earlier `dd` has hidden from the partition table.
  **The test PCs' sticks are such a case:** their partition 4 is BackShot1's ext4 drive.
- Take a stick that the running system uses, or that a program has mounted.
- Run on a PC whose kernel has no btrfs (Red Hat's family): it couldn't open the backups.
- Update a BSD stick ("BSD sticks", below).

## The order of work

Steps 1 to 3 write nothing to the stick.

1. All checks; partition 4 is opened read-only, without replaying its log, and the backups are opened.
2. `UPDATE` is typed. The stick is locked, and looked at again: still the same one, with the same on it.
3. The PC saves, on its own disk, for root only: the settings, the stick's ID, and both partition
   tables. It makes the new partition 3 there as a file, with the settings already in it.
4. **Closed.** The stick's partition table is replaced by one that lists partition 4 alone, and its
   boot code is cleared. First the table at the end, then the one at the start; each is flushed and
   read back before the next. So one good table with partition 4 in it exists at every moment.
5. The rescue system is written and compared. Its settings are in it from the start.
6. **Open.** The full table is written in the same order, and the boot sector last of all.
   From here on the stick starts computers again.
7. The backups are opened again from the stick, and partition 4's entry, and its first and last
   MiB, are compared with what they were in step 1. Only then does the PC forget its saved copy.

### If it is stopped

Pulled out, Ctrl-C, `kill -9` or a power cut:

| Stopped in | The rescue system | The backups | Running the same command again |
|---|---|---|---|
| steps 1 to 3 | the old one, unchanged | whole | starts over |
| steps 4 and 5 | **starts no computer** | whole; the table lists them | finishes it |
| step 6 | may not start yet | whole | finishes it |
| step 7 | the new one, complete | whole | proves the backups |

- While a table itself is being written, for a moment only the other one is good. Linux may then not
  show partition 4 until the command is run again, which reads both tables and mends this first.
- A stopped stick is known by partition 4's entry, its file system's ID and the stick's ID, never by
  the rescue system, which may be half written.
- On **another PC**, or if the first one's saved copy is gone, the rescue system can still be finished,
  but the settings are missing. It says so, and asks a question of its own before it goes on. The
  stick's ID is then read from partition 4.

## Sticks with the old layout

Before 2027, partition 4 started right after partition 3, or at another place. Such a stick is
updated when the new partition 3 ends before it. Otherwise it is refused, nothing is written, and the
message says how many MiB are missing, and what to do: make a new stick, which keeps 5 GiB free for
the rescue system, and go on with backups there. Keep the old stick as long as its backups are
needed; it still restores them.

A command that moves the backups to 5 GiB is possible (U4). It would shift or copy the whole
partition, which takes long, and it needs its own answer to a power cut. It needs the user's word.

## BSD sticks

Not in this version. What they would need:

- **Another table.** They have an MBR: four entries in the first sector, and no second copy. That
  one sector would be the only place where partition 4 is listed.
- **Another start for the backups.** `feat/freebsd-stick-backup` still starts slice 4 at 4 GiB; the
  user's rule is 5 GiB. Settle that before the first such stick is in use.
- **Another way to open the backups.** They are on UFS2, which many Linux kernels can't read. The
  tool, or at least the proof, would have to run on FreeBSD.
- **The same promises** as above, in the shared list of promises for both sticks.

## Tests

- **Unit tests:** the table with partition 4 alone, and the full one; damaged tables on either side;
  the write guard; each refusal; a fit to the last sector, and one sector too few.
- **Image files:** an update is cut after every single write, and then run again. Each time the
  tables, the settings, and every byte of partition 4 are compared.
- **QEMU, on a farm host** (`pick-host --reserve`, never on Bigfoot), with virtual USB sticks:
  1. A stick is made from the older image, with a real backup by `bko-stick-backup` and all settings.
  2. Refused, and not a byte changed: a wrong checksum, an image that is too big, an old layout with
     too little room, two sticks with one serial number, a wrong password, an answer that isn't `UPDATE`.
  3. Pulled out, Ctrl-C, `kill -9` and a power cut, at each step; then run again.
  4. The updated stick starts by UEFI and by BIOS, `bko-stick-backup` adds a backup to it, and the
     **older** backup is restored, started, and compared with its source.
- **Not without the user's word:** a real stick in a real computer.

## As built

All of it is in `bko-backup`, in Rust. It adds no program and no library.

### Files

| File in `backup/src/stick/` | What it does |
|---|---|
| `renew.rs` | the command: the list, the checks, the question, the order of work, the messages |
| `gpt.rs` | reads and makes the partition tables |
| `carry.rs` | every write, in the order above, each through `Guard`, which refuses partition 4's bytes |
| `pending.rs` | the copy saved on the PC |
| `proof.rs` | finds the computers on partition 4, asks for the password, opens the backups with the bundled rustic-bko |
| `iso.rs` | reads the image's marker from its partition 1, without mounting it |
| `raw.rs`, `live.rs`, `find.rs`, `kept.rs`, `image.rs` | shared with `stick write` |

Writes go past Linux's cache (`O_DIRECT`), so they touch the sectors they name and no other.
Through the cache, Linux writes whole pages, and a page can reach into partition 4.

### The saved copy

It is in `/var/lib/backotter/stick-update/STICK_ID-KEY/`, for root only. KEY is made of the stick's
serial number and size. A stick that was copied with `dd` has the same stick ID, but another serial
number or size, so each has a saved copy of its own, and neither gets the other's settings.

| Name | What it holds |
|---|---|
| `note.json` | format `bko-backup-stick-update`, schema 1: the stick in words, the time, the stick's ID, serial number and size, partition 4's entry and its file system's ID, the GUIDs of partitions 1 to 3, whether the settings were saved, whether an earlier run lost them. And `began`, below |
| `files/` | the settings |
| `start.bin`, `end.bin` | the stick's first 64 and last 63 sectors. No program reads them. They are for a person, if all else fails |
| `started` | empty. It is there once the stick may have been written. A copy without it is removed by the next run |
| `whole` | the SHA-256 sum of the image that is complete on the stick: only the last look at the backups is missing |
| `changed` | why the backups aren't what they were, once a run has seen that |
| `p3.img` | the new partition 3, removed when the writes end |

`stick write` keeps its copy in another folder, `stick-saved`. Neither command reads, changes or
removes the other's.

A saved copy is used only when partition 4's entry and its file system's ID are the same too. When
the stick has settings of its own, those count. A saved copy with files that the stick lacks is then
moved to `STICK_ID-KEY.old-1`, and the command says so.

The saved settings are put back only on a stopped stick: one whose table lists no partition 3. If the
stick has a partition 3 that can't be read, and there is a saved copy, the command refuses and names
both. The stick may have been used since, and the copy may be older.

A stopped stick may have no copy of its own, while this computer has another one for the same stick ID:
saved for another serial number or size, or set aside as `.old-N`. What happens then:

- **Exactly one of them fits** (it has settings, and partition 4's entry and file system ID are the
  same): the command names it, with its date and disk, and asks for the word `SETTINGS`. Then it copies
  those settings into the stick's own folder, and goes on. The copy that they came from stays, and the
  result says so.
- **More than one fits, or the answer is another one:** the `NOSETTINGS` question names each of them,
  and says how to use one: give its folder the name of the stick's own.
- **The stick has a copy of its own, and one that was set aside fits too:** the settings of its own copy
  are put back. The `UPDATE` question names the other one, with its date, and says how to use it.

### What the backups are compared with

Before the first write, `note.json` gets what the backups are, in `began`: the time, the SHA-256 sums
of partition 4's first and last MiB, and for each computer its backups (or that they weren't opened). A
computer is known by its install ID, and a backup by the ID that it was first saved with. So normal use
between two runs is no harm: `bko-stick-backup` can move an older stick's folder from `backups/machines`
to `backotter/machines`, and a changed tag gives a backup a new ID. A later run keeps these values, and
compares with them, until an update is finished.

| What is found | What the command does |
|---|---|
| A backup, or a computer, is gone | Ends with `backups_changed` (exit 1), and keeps the saved copy. If the stick is a stopped one, it finishes the rescue system first. Else it writes nothing. |
| There are more backups | Nothing: that is normal. |
| Backups that `bko-backup` made are gone, but not all of a computer's backups | Nothing, if it was between two runs: its keep policy removes old ones. `bko-stick-backup` removes no backup. |
| A copy for another serial number or size, of the same backups, tells of such a thing, or shows it | The same as if it were the stick's own copy. The message names both folders, and the disk that the other one is for. |
| Partition 4's first or last MiB is another than when this run began | `backups_changed` (exit 1): nothing else can have written to it. |
| ... is another than when an earlier run began | Says so, and doesn't say "as before". It is no failure: a desktop that mounts the stick changes it. |
| An earlier run ended with `backups_changed` | Ends the same way again, until the person moves the saved copy away. The message says how. |
| The last opening fails: wrong password, no `config` file, or the backups of another stick | `backups_changed` (exit 1). |
| The stick can't be read any more, as when it was pulled out | No sign of harm, and none is noted. Exit 5 once the rescue system is complete; before that, the command refuses. |
| The last opening fails for another reason: rustic-bko couldn't run, or took too long | Says why, and ends with exit 5. The same command then only proves the backups. |

"Proven" is said only of a computer whose backups were opened in this run, and only if there is at
least one.

### What was chosen without asking

Each is marked `DECISION(name)` in the code.

| Name | Chosen |
|---|---|
| `stick-update-usb-only` | Only a disk on USB, as for `stick write`. |
| `stick-update-mounted` | A mounted stick is refused. The command unmounts nothing by itself. |
| `stick-update-rescue-system` | Refused on any rescue system, also one that runs from memory. |
| `stick-update-no-skip` | Only `UPDATE`, typed at a terminal, starts it. |
| `stick-update-not-proven` | Exit 0 when the person pressed Enter at the password. The result says "not proven". |
| `stick-update-status-5` | Exit 5 when the rescue system is good, but the backups couldn't be mounted or opened again, and nothing says that they are damaged. The same command then only proves them. |
| `stick-update-no-id` | Settings that name no stick ID (`stick repair` can leave them so), or a damaged `stick.json`: the stick gets the ID that its backups name, and the question says so. Only another valid ID is refused. |
| `stick-update-copied-sticks` | A stick with another serial number or size is another stick, though its ID is the same. Each has its own saved copy. |
| `stick-update-unfinished-repo` | A computer's folder with no `config` and no snapshot is passed over: a first backup was stopped there. |

Also chosen:

- **Another PC, or no saved copy:** the word for that question is `NOSETTINGS`. After it comes the
  usual question, with `UPDATE`.
- **Several computers:** a password that opened one is tried on the next. Otherwise each is asked for,
  three times at most. Each computer is reported as "proven" or "not proven".
- **Hidden backups:** it looks for a `BKOBACKUP` file system at each whole MiB before partition 4, or
  in the first 9 GiB when the table names no partition 4.
- **A file name that can't be kept** in `backotter/` (only plain letters, digits and signs can): the
  command refuses, names the file, and says to rename it or move it. The same goes for a name that is
  there twice. As damage can make such names, it also gives the advice on `stick repair`. `NOSETTINGS`
  is only for settings that are gone or can't be read. Folders that are too deep, or too many, count as
  damaged, so as unreadable.
- **A stick that may not start a computer:** each message that says "Nothing was written" also says
  this, when an earlier run left the rescue system incomplete, or the first table is damaged.
- **Two good partition tables that differ:** refused, unless one of them lists partition 4 alone and
  is otherwise the same. That is what a stopped update leaves. A stick that was copied from one of
  another size is refused with a message of its own.
- **Sleep** is held off from `UPDATE` to the end, as `bko-backup run` does it. Where that can't be
  done, the command says so.
- **The processor:** the image's `.disk/info` must name this PC's, as `stick write` asks of a release.

### Known limits

- **The first table damaged:** Linux then shows no partitions, and partition 4 is mounted through a
  loop device at its place on the disk. A `mount` from busybox may not be able to do that. Another
  PC can finish it.
- **`stick write` on a stopped stick:** it knows backups by what Linux shows. While the first table is
  damaged it may not see them. Finish the update first.
- **The first and last MiB** are compared, not all of partition 4. The guard, the writes past the cache
  and the opened backups stand for the rest.
- **Opening a backup** proves the password and the list of snapshots. It doesn't read every file.
- **Pressing Enter at the password** in a later run: the IDs of that computer's backups aren't compared
  then. The result says "not proven".
- **Cheap flash:** no byte of partition 4 is ever written. But a stick that is pulled out during a write
  can damage sectors beside the written ones, inside its own flash. No order of writes prevents that.
  The end of partition 4 lies beside the last table. That is why its last MiB is compared.
- **A card that is swapped in a reader** is noticed by the kernel's number for it (`diskseq`). Linux
  before 5.15 has no such number. There, only the kernel's own errors tell. `stick write` has the same
  limit.
- **Another card reader** shows a card under another serial number. The command can't know that it is the
  same card. So it asks before it uses the settings that were saved for the first one.
- **Two copied sticks with one serial number and one size** can't be told apart. They share a folder.
  If the updates of both are stopped, the one that is finished first can get the other one's settings
  and keys. The question names the copy that was set aside, with its date: only a person can tell which
  is right. If they don't have the same backups, the command can also tell of missing backups that this
  stick never had.
- **A copied stick with fewer backups** than the one it was copied from can be told of missing backups
  too, as long as an update of the other one isn't finished. The message says that this may be why.
- **Backups that a person removes** between two runs look like harm. The message says that this may be
  why, and how to go on.
- **Core dumps** could hold the password. `bko-backup` turns them off for itself and for rustic-bko
  (`RLIMIT_CORE` 0), in every command. Some systems give each dump to a program of their own; that
  one has to keep to the limit. systemd's does.
- **The image is read twice** before the question when it is signed: for the release, and for the sums
  of its pieces.

### Tests

- `backup/src/stick/carry.rs`, `gpt.rs`, `pending.rs`, `proof.rs`, `iso.rs`, `live.rs`: unit tests.
- `backup/tests/stick_update.rs`: the whole command on a stick that is a file, without root. It is cut
  at every write and every flush, with four ways in which the last write may have landed, and run again.
  With `BKO_BACKUP_TEST_RUSTIC=/path/rustic-bko` it also opens a real repository that can't be written.
  It also harms partition 4 during the writes and between two runs, and swaps the stick at each moment.
  It moves a stopped stick to another card reader, and mixes up two copies with one serial number.
  With `BKO_BACKUP_TEST_IMAGE=/path/IMAGE.img`, `iso.rs`'s test reads a real rescue image.
- `backup/tests/stick_update_root.rs`: the whole command on a real loop device, with real mounts and a
  real btrfs. It needs root. Without root it tests nothing, and says so loudly; as root it fails when
  a tool or btrfs is missing.

**To test** in QEMU: `testvm/stick-update-check.py` plugs virtual sticks into a guest, which are plain
files, and runs the command there. It never touches a USB device of the host. `build OUT` makes the
programs from the checkout. `run RUN GUEST OUT OLD_IMG NEW_IMG [CASE...]` takes two real images made by
`make-img.sh --test`. It starts OLD_IMG, makes a real backup with this checkout's `bko-stick-backup`
(so that partition 4 starts at 5 GiB), and gives each case a copy of that stick. What a stick holds
is read from its file on the host, by Python and mtools, and not by `bko-backup`. `list GUEST` prints
the cases:

| Cases | What they prove |
|---|---|
| `update`, `old-layout` | every byte of partitions 1 to 3 and of both tables, every setting, and all of partition 4, compared |
| `refuse-...`, `no-serial` | each refusal, with the sum of the whole stick the same before and after |
| `cut-HOW-WHEN` | pulled out, Ctrl-C, `kill -9` and a power cut, at nine moments; partition 4 and the tables looked at after the cut; then the same command again |
| `other-pc` | a cut, then finished on a PC without the saved copy |
| `after` | the updated stick starts by BIOS and by UEFI and takes another backup; the older backup is restored, compared and started |
| `root` | `stick_update_root.rs`, as root in the guest |

debian13 runs all of them. alpine325 (no udev) and kubuntu2604 (a desktop's udisks) run a few.
