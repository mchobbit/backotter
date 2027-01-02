# Updating a rescue stick and keeping its backups (`bko-backup stick update`)

Status: approved by the user 2027-01-02, with U1 to U4 as recommended. Being built.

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
