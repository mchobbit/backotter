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

Starting by itself: backotter/boot.env

The Linux stick's boot menu waits for a key; it never starts anything on its
own.  For a machine with no screen or keyboard, reached only over the
network, boot.env names one menu entry to start after a few seconds.  Write
it with bko-holt, not a text editor (it is a fixed 1024-byte block).

bko-holt writes it only from Linux started off this very stick: it finds
the partition through the disk the running system was started from, so it
can't do it from your own computer, from another stick, or with this one
merely plugged in.  Boot the machine from this stick, choose the boot menu's
Other Options... > Advanced... > BackOtter menu, then 1) Shell, and run as
root:

  bko-holt stick --boot-default 'other>advanced>bko-rescue' --boot-timeout 10
  bko-holt stick --boot-default none        (removes it)

Keep the quotes, or the shell reads > as a redirect.  Only entries that
start the BackOtter menu are allowed:

  other>advanced>bko-rescue                 BackOtter menu
  other>advanced>bko-rescue-nomodeset       the same, safe graphics
  other>advanced>bko-rescue-serial          the same, serial console
  other>advanced>bko-rescue-toram           the same, run from RAM
  other>advanced>bko-rescue-toram-serial    run from RAM, serial console

The same entries' names from before Other Options (advanced>bko-rescue,
advanced>bko-rescue-nomodeset, advanced>more>bko-rescue-serial and so on)
still work.  The menu ignores any other value, so a stick never backs up or
restores on its own.  To log in over the network, add backotter/authorized_keys too.

BackOtter puts no passwords or private keys here.  A host key is here only if
someone added one on purpose, with stick/add-ssh-key.sh --host-key.
