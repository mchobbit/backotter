BackOtter rescue stick: configuration partition

The rest of this stick is the rescue system, which is read-only.  This
partition holds what the stick needs to know about the machines it can
restore.  BackOtter's backup tool updates it whenever the stick is plugged in.

  backotter/settings.json   yours to edit with any text editor: a name for
                            this stick, and per-machine overrides (below)
  backotter/stick.json      written by BackOtter; don't edit
  backotter/machines/       written by BackOtter; don't edit
  backotter/bin/            copies of bko-holt and rustic-bko, which
                            bko-realworld-1a runs; replace them to try other
                            versions
  backotter/realworld/      one directory of logs per bko-realworld-1a run
  backotter/authorized_keys optional, and yours: public SSH keys, one per line.
                            With it, the stick starts SSH when it boots and
                            lets those keys in as "backotter", with sudo (on
                            the FreeBSD stick with mdo)
  backotter/ssh_host_ed25519_key
                            optional, for test benches: the host key the
                            stick presents instead of making a new one
  backotter/boot.env        optional, Linux stick only: what the boot menu
                            starts by itself (below)

Editing backotter/settings.json

It is JSON, which has no comments: keep the quotes, the colons and the
commas between entries (none after the last one in a {...}), and save it as
plain text.  BackOtter only reads this file and never rewrites it.  As
shipped it reads:

  {
    "_help": "...",
    "format": "backotter-settings",
    "schema": 1,
    "name": null,
    "machines": {}
  }

Leave "format" and "schema" as they are.  Keys starting with _ are notes for
you; BackOtter ignores them.  "name" tells this stick apart from others: put
a name in quotes in place of null.  "machines" holds overrides for one
machine each, under the machine's install ID: the name of its directory
under backotter/machines/.  The one override there is, "repository_url", is
where that machine's backups are now, for when they have moved since the
last backup was written to this stick.  For example:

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

Never put a password in the URL: the rescue system asks for it, and refuses
a URL that holds one.  If the file can't be read, the stick uses no name and
no override, and still restores from what the backup tool wrote ("bko-holt
stick --json" says why, with the line).  Eject the stick before unplugging
it.

Backing this PC up to the stick itself (Linux and FreeBSD sticks)

Two of BackOtter's sticks can back up the PC they are started on, to the
stick itself.  Use the Linux stick for a PC with Linux, and the FreeBSD
stick for a PC with FreeBSD, GhostBSD or HardenedBSD.  Each stick reads only
the backups that it made itself.

What you need

  - A USB stick of 16 GB or larger, with room for all the files on the PC.
  - To write the image to the stick.  That erases the whole stick.  Some
    programs that write images also erase the space after the image.  So
    before you write a newer image to a stick with backups on it, copy the
    backups to another place.  On the FreeBSD stick the image itself leaves
    the backups alone, and the stick finds them again.  On the Linux stick a
    larger image can write over their beginning: that stick then can't use
    them any more.

How to make a backup

  1. Shut the PC down normally, and start it from the stick.
  2. Choose "Back up this PC" in the first menu.  (On some PCs the FreeBSD
     stick's menu is plain text, and that line ends in "to this stick".)
     If the FreeBSD stick has started BackOtter already: on its first screen
     press Tab and then s, for the shell.  Type menu there, and press Enter.
     Then choose item 5, "Back up this PC to this stick".
  3. Type a password for the backups.  Without it nobody can read them, and
     nobody can recover a lost password.  Keep it somewhere safe.
  4. Read the list on the screen.  It names the disks, and what the backup
     will leave out.  Type YES to start.  (On the Linux stick, if you are
     asked first what to do about too little room, your choice starts it.)
  5. Wait for the result.  Leave the stick plugged in until then.

The result

  PASS      the backup was read back and checked.
  PARTIAL   the backup was checked, but something is missing from it.  The
            screen says what.
  FAIL      don't rely on this backup.

On the Linux stick, for now, PASS can also come when something is missing: a
folder or an empty partition that you left out, the contents of ZFS volumes,
a file system that wasn't open, or another boot environment that couldn't be
saved.  So read the list in step 4 there, also when the result is PASS.

What only you can check

BackOtter can't know about a disk that isn't plugged in, or about data that
it can't see.  Look at the list in step 4:

  - Are all the PC's own disks there?
  - Are all the folders and file systems there that you care about?

USB disks and SD cards are left alone: they are named, and not backed up.
The Linux stick takes a PC's built-in eMMC storage for an SD card, so it
can't back up a PC that runs from that.

Never saved: ZFS snapshots, holds, bookmarks and clones, the contents of ZFS
volumes, sockets, and swap.  The FreeBSD stick doesn't save other boot
environments either, and names them.  The Linux stick doesn't yet tell you
about the snapshots, holds, bookmarks and sockets.

Encrypted disks

The Linux stick asks for the passphrase.  A disk that only a TPM chip or a
security key opens is refused.  The FreeBSD stick can't back up an encrypted
PC yet (GELI, or ZFS's own encryption): it says so and stops.

On some older PCs with an encrypted FreeBSD disk, the FreeBSD stick asks for
that disk's passphrase before its first menu comes up.  Just press Enter:
the stick then goes on.

What BackOtter won't do

  - It writes nothing to the PC's disks during a backup.
  - It doesn't repair the PC's disks.  If the PC wasn't shut down cleanly, it
    refuses, and says what to do.
  - It never deletes older backups to make room.
  - It never restores onto the stick itself.

Keep a second copy: damaged backups can't be recovered

BackOtter can't recover a damaged backup, or repair a damaged partition 4
(where the backups are).  A USB stick can break or get lost.  Keep a second
copy, on another disk, of everything that you can't afford to lose.

If a backup was cut off, by a power cut or because the stick was pulled out,
start it again.  The older backups are still there.

A known fault: if the beginning of partition 4 is damaged, the stick can take
it for empty or unfinished.  If the screen says that, and you know that there
are backups on the stick, DON'T type YES: that would erase them.  On the
FreeBSD stick, after you wrote a newer image to it, the words can also be
"Partition 4 will be added": for a stick with backups they should be "This
stick has older backups".  The rescue program then lists none of them, and
can say "none has been backed up to it".

How to restore

  1. Start the PC from the stick.
  2. On the Linux stick, choose "Restore this PC", or use the rescue program
     as below.  On the FreeBSD stick, choose "Restore this PC" too, with
     Enter: the rescue program starts and lists the backups by computer and
     date.  (Item 6 of BackOtter's menu, "Restore this PC", starts it too.)
  3. Pick a backup and type its password.  One that wasn't checked is marked
     "unchecked", and one that lacks something "incomplete".
  4. Pick the disk to restore to.  EVERYTHING ON THAT DISK IS ERASED.  The
     stick asks you to confirm before it writes.
  5. When it is done, take the stick out and start the PC.

The rescue program doesn't yet compare the owners, modes and times of the
restored files with the backup.  "Restore this PC" on the Linux stick does,
and says if they differ.

Starting by itself: backotter/boot.env

BackOtter's boot menu waits for a key on both sticks; it never starts anything
on its own.  The FreeBSD stick has no setting to change that; where BackOtter's
menu can't come there, FreeBSD's own plain menu does, and that one starts
"Restore this PC" after 10 seconds.  (That writes nothing by itself.)  On the
Linux stick,
for a machine with no screen or keyboard, reached only over the network,
boot.env names one menu entry to start after a few seconds.  Write it with
bko-holt, not a text editor (it is a fixed 1024-byte block).

bko-holt writes it only from Linux started off this very stick: it finds
the partition through the disk the running system was started from, so it
can't do it from your own computer, from another stick, or with this one
merely plugged in.  Boot the machine from this stick, choose the boot menu's
Other Options... > BackOtter menu, press s on bko-rescue's first screen (a
shell; press Tab first if the cursor is in a field), and run as root:

  bko-holt stick --boot-default 'other>bko-rescue' --boot-timeout 10
  bko-holt stick --boot-default none        (removes it)

Keep the quotes, or the shell reads > as a redirect.  Only entries that
start the BackOtter menu are allowed:

  other>bko-rescue                 BackOtter menu
  other>bko-rescue-nomodeset       the same, safe graphics
  other>bko-rescue-serial          the same, serial console
  other>bko-rescue-toram           the same, run from RAM
  other>bko-rescue-toram-serial    run from RAM, serial console

The same entries' names in older menus (advanced>bko-rescue,
advanced>more>bko-rescue-serial, other>advanced>bko-rescue and so on)
still work.  The menu ignores any other value, so a stick never backs up or
restores on its own.  To log in over the network, add backotter/authorized_keys too.

BackOtter puts no passwords or private keys here.  A host key is here only if
someone added one on purpose, with stick/add-ssh-key.sh --host-key.
