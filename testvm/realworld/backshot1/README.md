# BackShot1

A bare-metal backup and restore of a real laptop, driven over SSH by a Claude
session.  The person's only jobs are booting the rescue stick and clicking Done.

The machine is one of three testbeds, named in each command ("Testbeds"
below), on its one internal disk, backing up to a drive named by its label
(`mybig512`, below, is the one the A100 had until 2026-12-13; the drive
left the farm 2026-12-14, and its copy is on Bigfoot).  Everything acts on the disk with the conf's serial number, never on
a `/dev` name.

It handles any Linux `bko-holt` supports, on any stack of partitions, LUKS, LVM,
md, btrfs and ZFS on that disk, booted by UEFI or BIOS (an ostree system such as
Bazzite by UEFI, without LUKS or LVM: "ostree" below).  It backs up every real
filesystem the running system has mounted from the disk, and stops, before
changing anything, if the disk holds a filesystem that isn't mounted.  Not
covered: the other BSDs, illumos and Haiku, which need their own rescue
images, and btrfs subvolumes or ZFS datasets that aren't mounted.  FreeBSD
has a lane of its own on the A100 ("FreeBSD: the a100-bsd lane" below),
which the X13 can borrow for MidnightBSD ("MidnightBSD (G7)" there).

An encrypted install needs its passphrase, in plain text with no final
newline (`printf '%s'`), in `backshot1/keys/disk-passphrase` on the backup
drive.  `bs1-adopt` sets its initramfs to unlock with that file whenever the
drive is plugged in, so nobody types it, not even at the restored system's
first boot ("Unlocking from the drive" below).

Unlike `bko-realworld-1a`, which does everything from the stick, the backup is
of the running system.  ext4 has no snapshots, so files that change meanwhile are
caught at different moments; `bs1-manifest` tells those from real differences.

## Testbeds

| conf | machine | internal disk | onboard MAC | backup drive | cleared for wiping |
|---|---|---|---|---|---|
| `a100.conf` | Lenovo A100 (F0J6006UFR) | Samsung PM9C1a 512 GB, `S7XMNF0Y787118` | `1c:83:41:e8:f7:38` | `bs1-a100` | yes |
| `a100-bsd.conf` (FreeBSD lane) | the same | the same | the same | its own, `BS1BSD` (UFS) | yes; no FreeBSD stick for now (below) |
| `x13.conf` | ThinkPad X13 | Micron 256 GB, `214532A60C34` | `84:a9:38:9f:66:52` | `bs1-x13` | yes |
| `x13-bsd.conf` (FreeBSD lane, for MidnightBSD) | the same | the same | the same | its own `BS1BSD` (a 125 GB Lexar stick, `5403529639613871`, since 2026-12-28) | yes; no FreeBSD stick for now (below) |
| `g3.conf` | GMKtec NucBox G3 Pro (`choubox` until 2026-12-13) | TWSC TSC10N512-H6Q10S, `TTSMA259LX00914` | `e0:51:d8:20:b1:d5` | `bs1-g3` | yes (user, 2026-12-13); its screen may be dark ("g3's screen", below) |

`backshot1 --on x13 STEP` names one (or a conf's path); `BS1_CONF=x13` in the
environment is the same.  **There is no default**: with neither, every step
refuses, so a forgotten name can't wipe the wrong machine.  Each step that
changes something, or takes the lock, first prints the testbed's name and its
disk's serial.  Two USB Ethernet adapters move between the machines, so the
driver looks for those MACs on each.  A conf with `USB_MACS_NONE=yes` leaves
them out and sweeps its `ONBOARD_MACS` alone (bs1-d7's g3-d7.conf, which must
never ask the A100); `backshot1 macs` prints the list a conf makes.

**No FreeBSD stick for now** (2027-01-02).  g3's rescue stick `FC27186B4E209`
was faulty and is retired.  The user agreed to erase the FreeBSD lane's stick,
the PNY `07188A90D1861099`, and it is g3's now.  So `STICK_SERIAL` is empty in
`a100-bsd.conf` and `x13-bsd.conf`, and the lane's disk guard refuses any stick
plugged in: no install, `format-lane`, `to-stick` or `phase2`.  Asked for a
FreeBSD, GhostBSD or MidnightBSD run, say so.  For a new stick: put its serial
in both files, and undo this note and the two rows above.

### g3's switch

Measured on g3 on 2026-12-13 (firmware "G3 Pro" 1.01), with its rescue stick
plugged in:

- the firmware starts the stick whatever BootNext and `BootOrder` say, also
  with the BIOS setup's boot list at hard disk first and USB last.  BootNext
  isn't used up then: it stays pending;
- once the stick's GRUB leaves with `exit 1`, the firmware goes on, and then
  does follow BootNext, else `BootOrder`, to the internal disk;
- starting Debian's shim or GRUB from the stick's GRUB didn't work.

So the stick decides.  Its ESP's `boot/grub/grub.cfg` begins with a few lines
that look for `boot/grub/bs1-internal.cfg`: with that file there the stick
says "leaving the stick for the internal disk", waits 5 s and leaves; renamed
to `bs1-internal.off`, the stick starts its rescue system.  Tested there the
same day, four times each way: `bs1-to-stick` (run on g3 through sudo, as its
Debian isn't adopted, so not by the driver's own `to-stick`), `find-rescue` and
`reboot`.  The first full BackShot1 run on g3 passed on 2026-12-13: TUXEDO OS
24.04, `tuxedo-24.04-20261213-191827` (docs/design/tuxedo.md).

`STICK_SWITCH=yes` in `g3.conf` turns it on; the X13 and the A100 follow
BootNext and have none.  `bs1-stick-switch` sets it:

- `to-stick` (with `--no-drive` too) sets it to "stick" once the stick's keys
  and `boot.env` are right.  If that or a later step fails there is no reboot,
  and the switch goes back to "internal"; also should the installed system
  still be up after the 7 min.  A stick written anew gets the lines by itself
  there;
- `reboot` sets it to "internal", over SSH, so it doesn't matter whether the
  drive is mounted, and restarts only if that worked.  It also deletes
  `to-stick`'s "BKO rescue" entry, with BootNext if it still names that, as
  the firmware would follow it back to the stick.  The restore's BootNext
  stays.  (On the X13 and the A100 `reboot` deletes that entry too, by
  `bs1-rescue-entry`: "The run", `reboot`.)

It rests at "internal", so a system under test that restarts itself comes
back to itself.  Three things follow:

- leave the stick by `backshot1 --on g3 reboot`, also after an install from
  it: restarted any other way after a `to-stick`, it starts again;
- to reach the rescue system by hand, press Esc while the stick says it is
  leaving;
- a stick written anew starts its rescue system until its first `to-stick`
  and `reboot`, or until, as root, with its drive mounted, `bash
  .../backshot1/bs1-stick-switch internal`.

The switch is written only to the stick whose serial is `g3.conf`'s
`STICK_SERIAL`: another stick for g3 needs its own there.  A second BackOtter
stick plugged in is refused, at `to-stick` and at `reboot`: the firmware could
start that one, which has no switch.  After a change of the conf or the
scripts, `stage` again; `to-stick` stops if the drive's are from before the
switch.

**The X13's stick goes in one of its own USB ports, not a hub**: on a hub it
dropped off the bus for 10 s (2026-12-13) and took the live system's root with
it.  Its Ethernet is always a USB adapter: it has no usable socket, so its
onboard MAC never answers.

The first whole run on these confs, and through the REST server, passed on the
X13 on 2026-12-13: KaOS, attended, `kaos-20261213-162117` (docs/design/kaos.md).

### Asking for a run

"Run BackShot1 on x13" (or a100, or g3) is `--on x13` (user, 2026-12-13).
A request that names no testbed is answered by asking which one, never by a
default.  g3 is the former farm host choubox, out of the farm since
2026-12-13, its data saved on Bigfoot.  "Cleared for wiping" isn't a request:
no testbed is run on until the user asks for a run there.

g3 is for hands-free runs only (user, 2026-12-31): its external screen can't be
relied on, so no run that needs a passphrase typed, and no system's first
restore (bs1-all.md, "g3 is hands-free only").  Asked for one, say so and ask
which other testbed.

**g3's screen** may go black midway through booting; for that g3 was out of use
from 2027-01-01 to 2027-01-02 (user).  When Linux's i915 driver takes over, both
HDMI ports read "disconnected" with an empty EDID, so no mode is set.  The
monitor works once a mode is forced:

- **On the kernel line,** as in g3's installed Debian since 2027-01-02:
  `video=HDMI-A-1:1024x768@60e video=HDMI-A-2:1024x768@60e`
- **On a running system,** as root: `echo on` into
  `/sys/class/drm/cardN-HDMI-A-1/status`, and the same for `-2`.

The rescue stick's GRUB menus show, and its "safe graphics" entry should avoid
the fault.  A system that a test installs may have a dark screen.
BackShot1 works over ssh, so a dark screen alone isn't a failed restore.

It may name an OS and layout: "Run BackShot1 on x13 for Debian 13 with LUKS
and XFS root".  The session checks holt/README.md's list of supported systems,
then takes the first of:

1. an existing backup with that layout (a library row of
   `bs1-all/rows.json`, which holds docs/design/bs1-all.md's old table since
   2026-12-14), restored onto the testbed, the run starting from there.
   mybig512's old runs restore over the network once `bs1-import-library`
   has copied them from the drive's copy on Bigfoot into the REST server
   ("BackShot1All", below).  None had been imported on the morning of
   2026-12-14; a dry run on Bigfoot at 16:13Z that day found all 44
   `import: copy` rows there, each with its record.  A backup taken on
   another testbed: "A backup from another testbed", below;
2. a `testvm/realworld/*-bootstrap.sh` that installs that layout ("Putting a
   bootstrap on the drive", below);
3. the user's own install: they install it, boot it, run `bs1-adopt` from the
   stick's partition 4 and say so (an encrypted one with the testbed's
   `keys/disk-passphrase`).

Before anything is erased it says in one line what it resolved: testbed,
system, layout, source.  A clear match goes ahead; a layout that differs from
the request is asked about; an unsupported system is refused, with a pointer
to docs/os-branches.md.  No OS named: the system already installed.

### Putting a bootstrap on the drive

`stage` goes through the installed system; `stage --rescue` goes through the
booted stick, the FreeBSD lane's or (for ZimaOS, so far only in QEMU; g3's
commands are in docs/design/zimaos.md, "Real run") the Linux one.  Neither sends a bootstrap.  So on a Linux testbed with no system
to keep, the bootstrap, its inputs and the keys go onto the drive by hand,
from the booted stick, and `stage` waits for the installed system's first
boot (ZimaOS: `stage --rescue`, from the stick).  For `x13` and KaOS, say, on
the controller:

    cd testvm/realworld
    backshot1/backshot1 --on x13 find-rescue        # prints RESCUE=ADDRESS
    K=~/.ssh/backshot1 B=/mnt/bs1-backup/backshot1
    rescue() { ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
        -o UserKnownHostsFile=$K/known_hosts backotter@ADDRESS "$@"; }
    put() { rescue "sudo sh -c 'umask 077; cat >$B/$2'" <"$1"; }
    rescue "lsblk -dno NAME,SERIAL"                 # x13.conf's INTERNAL_SERIAL is there
    rescue "sudo sh -c 'mkdir -p /mnt/bs1-backup; mount -t ext4 LABEL=bs1-x13 /mnt/bs1-backup && mkdir -p $B/kaos && mkdir -p -m 700 $B/keys'"
    put kaos-bootstrap.sh kaos/kaos-bootstrap.sh
    put KaOS-2026.11-x86_64.iso kaos/KaOS-2026.11-x86_64.iso
    put $K/id_ed25519.pub keys/authorized_keys
    put $K/ssh_host_ed25519_key keys/ssh_host_ed25519_key
    put $K/ssh_host_ed25519_key.pub keys/ssh_host_ed25519_key.pub

An encrypted layout needs `keys/disk-passphrase` there too, with no final
newline: `put` it from a file, never in an argument.  If the drive is mounted
elsewhere already (`findmnt -S LABEL=bs1-x13`), that is `B`'s start.  Then the
bootstrap runs as root on the stick, as its own header says (it ERASES the
disk), and after the installed system's first boot: `wait-host`,
`stage TOOLS_DIR`, `adopt`.  TOOLS_DIR's `bko-holt` and `rustic-bko` are the
testbed's kind, x86-64, whatever the controller is (Bigfoot is arm64); `stage`
stops if one doesn't run there.  **Untested** as written.

### A backup from another testbed

It comes up under the name that testbed had.  `thinkpad` (a backup from
before 2026-12-13) is in both `a100.conf` and `x13.conf`, so the driver finds
it; `a100`, restored on the X13, it doesn't look for.  Its record is saved
under the other machine's serial, too.  So, for a run `RUN` of the A100's on
the X13, step by step and not by `cycle`:

1. copy the record, keeping its modes (it holds the repository's password):

       cd ~/backotter-work/backshot1-runs
       mkdir -m 700 -p 214532A60C34 && cp -Rp S7XMNF0Y787118/RUN 214532A60C34/

2. `put-run RUN`, `to-stick`, `plan RUN`, `phase2 RUN`, `reboot`, all with
   `--on x13`;
3. find the restored system's address (the router's list, or `find-rescue`'s:
   the MAC is the same), and

       BS1_HOST=ADDRESS backshot1 --on x13 wait-host
       BS1_HOST=ADDRESS backshot1 --on x13 verify RUN

   The address, not `a100.local`, which is the A100's own if it is up.  The
   disk's serial is checked there as everywhere, and `verify` wants the name
   the backup had, so it goes before step 4.  Of an encrypted run it calls the
   checks that the drive's key opened each volume `n/a`, and says in its
   RESULT how many: they can't pass here (below);
4. `BS1_HOST=ADDRESS backshot1 --on x13 adopt` makes it `x13`.  EasyOS and
   Puppy first need that by hand, as adopt sets no name there and refuses one
   that isn't the testbed's, as phase 1 does.  On the machine, as root:

       echo x13 >/etc/hostname; echo x13 >/proc/sys/kernel/hostname

`cycle` does only where the one `BS1_HOST` address holds for the system before
the restore and after it.  An encrypted system looks for the drive it was
adopted from (`LABEL=bs1-a100`, or `mybig512`), so someone types its
passphrase until step 4 has moved it to this testbed's.  The same goes for a
testbed's own runs from `mybig512`, restored with only the new stick there:
restore such a run by hand, not by `cycle`, which can't see it (a run's record
says that the drive opened the volumes, not which label it had) and would stop
at `wait-host`.  **Untested** on the machines.

### How the driver keeps them apart

- **The drive** is partition 4 (ext4) of the machine's own rescue stick:
  `keys/`, the conf, the tools and `runs/`, which unlocking LUKS at boot and
  the restore need locally.  The repositories go to Bigfoot's REST server
  (`BACKUP_REPO`).  `BACKUP_FSTYPE` is the drive's file system, `ext4` or
  `xfs` (the default), and it is mounted as that by name.
- **Refused**: a conf with `TESTBED_READY=no` or an empty `BACKUP_LABEL`
  (a machine the user hasn't cleared for wiping, or has taken out of use;
  none now), and one with
  `BACKUP_REPO` beside scripts too old for it (no `bs1-rustic`).
  `find-rescue` and `wait-host` run all the same.
- **Which machine** answers is checked by its internal disk's serial before
  every step that changes it or the drive, or reboots it.  Every testbed and
  stick presents the one host key, still pinned as `bs1-thinkpad` (a new
  alias would break every controller's `known_hosts`), so the key can't tell.
  Another testbed up as `thinkpad` meanwhile is passed over: while this one is
  on its stick the steps go there, and `wait-host` waits for this one's disk.
- **State** (`rescue-ip`, `net`) is in `$TMPDIR/backshot1-state-SERIAL`, so
  two testbeds' never mix; `BS1_STATE` is used as given.
- **One driver at a time per testbed**: the steps that change something, and
  `verify` and `check-boot`, take a lock in
  `~/backotter-work/backshot1-locks/` (`BS1_LOCK_DIR`), which says who has it
  and goes when that process ends.  It is this controller's alone: the Mac and
  Bigfoot don't see each other's.  A detached `phase1` or restore goes on
  when its driver dies, without the lock.
- **One controller at a time per testbed**: whoever takes that lock then takes
  the testbed's **claim** (`bs1-claim`), a file per internal disk on Chopin,
  `/bkoscratch/test2/testbed-claim/SERIAL/claim.json`, kept by `farm-claim
  --testbed SERIAL`.  It is the farm claim's protocol, but nothing to do with
  the farm claim: each is taken without the other.  The claim is the
  machine's, whatever `FARM_CLAIM_OWNER` says, so the sessions of one
  controller share it, the lock between them.
  - It lasts 12 h from a step's start (longer for a step whose own limit is),
    is refreshed while a step polls and between a cycle's steps, and is
    **left when a driver ends**, since a detached backup or restore may
    outlive it.  A refresh never makes it end earlier.  To hand a testbed over
    sooner: `backshot1 --on x13 claim release` on the controller that has it
    (refused under another driver there, while a backup or restore is seen
    running on the testbed, and while the testbed answers but can't list its
    processes).  `farm-claim release --testbed` refuses, and names that word.
    `backshot1 --on x13 claim show` says who has it.
  - Refused, a step has changed nothing; it names the holder, its machine,
    what for and until when.  The words that take no lock take no claim.
  - Another machine's claim that **ran out** is taken over only after a look
    at the testbed (`claim job`): refused while a BackShot1 backup, restore,
    bootstrap or D7 job runs there, and while the testbed answers but can't
    list its processes.  A testbed that doesn't answer can't be asked: the
    step says so, loudly, and goes on.  That is also what a kexec installer at
    work looks like.
  - **Chopin unreachable**: this controller goes by its own record of its
    claim (`SERIAL.claim`, beside the lock).  A new step starts, with a
    warning, only while the record is good for 2 h more, or for the step's own
    limit where that is longer (300 min for `phase1` and `phase2`, 2 h more
    for a `cycle`, a `bootstrap`'s `--limit`); else it is refused.
    `wait-install` only waits, so it needs no such time.  A step already under
    way is never stopped.  `BS1_IGNORE_CLAIM=1` goes on all the same.  **It is
    the user's override alone**, as is forcing a live claim (next): a session
    never does either by itself.
  - **Forcing a live claim** (`testvm/ottergrind/farm-claim take|release
    --testbed SERIAL --force`; the user alone).  The controller that loses it
    learns of it only from Chopin: cut off from Chopin, it goes on by its own
    record.  So **first, on the controller that is to lose it**:
    1. End its drivers of that testbed: `bs1-all stop`, or Ctrl-C to a
       `backshot1` or `bs1-d7`; and look that no backup or restore runs on
       the testbed (`backshot1 --on x13 claim job`).
    2. `backshot1 --on x13 claim release`.  If that passes, nothing needs
       forcing.
    3. If Chopin doesn't answer it there: `rm
       ~/backotter-work/backshot1-locks/SERIAL.claim`.

    Then force it from the other controller.  If the losing controller can't
    be reached at all, keep it from being used until the time its claim ended
    (`claim show` says when, before the force): its record ends with it.
  - What the claim **doesn't stop**: a checkout from before it (an older
    branch's `backshot1` knows only the lock), a bootstrap script or a
    `bko-stick-*` tool started by hand on the machine, and ssh.  Merge
    `origin/main` before driving a testbed.
  - Tests and rehearsals keep theirs in their own directory:
    `FARM_CLAIM_HOST=local` and `TESTBED_CLAIM_DIR`, set beside
    `BS1_LOCK_DIR`, which doesn't imply them.

**a100 was `thinkpad`** until 2026-12-13 (and until 2026-11-17 "the Thinkpad"
was the X13; dated records here and in docs/ keep the old name).
`--on thinkpad.conf` and `thinkpad-bsd.conf` still work, and say so.  The
machine itself was renamed that day too; its backups from before carry the
host name `thinkpad`, and restoring one brings the name back, until the next
`bs1-adopt` (on EasyOS and Puppy adopt sets no name, and takes the old one).
So a conf's `FORMER_NAMES` are names it may have: the driver tries
`a100.local`, then `thinkpad.local`, and takes the one with the right disk;
phase 1 backs the machine up under either; and `verify` wants the name the
backup had.  Where both the X13 and the A100 are up as `thinkpad`, avahi calls
one `thinkpad-2.local`: give its address in `BS1_HOST`.

**mybig512's runs.**  Until 2026-12-13 the A100's drive was `mybig512`, XFS,
with each run's repository on it, and `a100.conf` (so `thinkpad.conf` too) no
longer means it.  The drive left the farm on 2026-12-14 (taken off Chopin)
and can't be plugged in any more.  Its whole file system is on Bigfoot,
`/media/DantePool/backotter-backshots/mybig512-20261213/tree` (`rsync
-aHXS` on 2026-12-13, checksums compared; root's files, `keys/` and the run
logs among them, still root's): `backshot1/` (the runs, `keys/`, the
bootstrap trees) and `slackware-cache/`.  Its runs reach a testbed only
through the REST server, after `bs1-import-library` (BackShot1All, below),
which reads that copy.  Until then, with the drive plugged in, those runs
(`list`, `verify`, `to-stick`, `phase2`, `cycle`) took a conf of one's own,
kept outside the repo:

    cd testvm/realworld/backshot1
    sed -e 's/^BACKUP_LABEL=.*/BACKUP_LABEL=mybig512/' -e 's/^BACKUP_FSTYPE=.*/BACKUP_FSTYPE=xfs/' \
        -e '/^BACKUP_REPO=/d' a100.conf >~/backotter-work/a100-mybig512.conf
    ./backshot1 --on ~/backotter-work/a100-mybig512.conf list

`mybig512` was a rescue disk as well from 2026-12-06 to 2026-12-13; then
a plain backup drive again (its partition 4, the runs; the image's
partitions 1-3 gone) until it left, so the A100's own stick stays in.
Install commands in docs/ and below that read an ISO, a bootstrap tree or
Slackware's `slackware-cache` from mybig512 at `/mnt/bs1-backup` need it
copied from Bigfoot's copy to the testbed's drive first.

## Before a run

- `bko-holt` must have `dump --only-disk`.
- The controller is the user's Mac or a Linux machine (Bigfoot).  On Linux it
  needs libarchive's tar (`bsdtar`, Debian's `libarchive-tools`: `stage`'s
  stream; GNU tar lacks its options), `ping` (`iputils-ping`), and `arp`
  (`net-tools`; `find-rescue` adds `/usr/sbin` to PATH for it) or, without it,
  `ip neigh` (`iproute2`), and mDNS for `a100.local` (avahi, nss-mdns).
- `make-keys`, once, on the controller, makes BackShot1's own keys in
  `~/.ssh/backshot1`: a login key, and one fixed host key that every install and
  the stick present, pinned under the name `bs1-thinkpad`.  So a reinstall never
  trips a host-key warning, and the controller never talks to an unverified
  machine.  The host key's private half sits unprotected on the drive and the
  stick: fine for this testbed, nowhere else.
- The stick needs a Linux image with `key-access`, and those keys:

      stick/add-ssh-key.sh --host-key ~/.ssh/backshot1/ssh_host_ed25519_key IMG ~/.ssh/backshot1/id_ed25519.pub

  With them on the stick, it starts SSH at boot and lets the key in as
  `backotter`, with sudo.  Nobody types a password anywhere.  The keys
  live in the stick's BACKOTTER partition (`backotter/authorized_keys`,
  `backotter/ssh_host_ed25519_key`), so a reflashed stick has none: run
  `add-ssh-key.sh` on it again (IMG is then the stick's `/dev` name on the
  Mac, unmounted).  Without them the stick boots to its menu with SSH off;
  `to-stick` checks first (below).
- After each OS install, once, on the testbed, from the backup drive:

      sudo sh /PATH/TO/DRIVE/backshot1/bs1-adopt

  (`sh`, because Alpine has no bash until this installs it, and as root without
  the `sudo` on systems that have none.)  It sets the hostname, installs the
  keys, and adds sshd, mDNS and the tools the scripts use if missing, under
  systemd, OpenRC, sysvinit, runit, dinit or s6 (on Gentoo by `emerge
  --getbinpkg --noreplace`, from the binhost; an install like the
  Thinkpad's has them all, so nothing is emerged).  On NixOS it writes
  `/etc/nixos/backshot1.nix`, imports it from `configuration.nix` and rebuilds
  (on LUKS the LUKS step adds `backshot1-luks.nix` and rebuilds once more);
  a system built from a flake needs those settings added by hand.  On Guix
  System it writes `/etc/backshot1/system.scm`, which loads
  `/etc/config.scm` and adds BackShot1's settings, and reconfigures from it
  (the first time ~17 min: Guix clones its own repository); reconfigure from
  that file afterwards, not `/etc/config.scm`, or they're gone
  (docs/design/guix.md, "What GX8 found").  BackShot1's bko-holt must be
  static there, as on NixOS.  On TrueNAS the hostname, the host key,
  sshd at boot and mDNS go into its middleware's database, and the
  preflight wants a reboot after it ("TrueNAS", below).  On an
  install with LUKS it then sets up unlocking from the drive (below), and
  stops if the drive's key doesn't open every volume.  Reboot once after
  it, with the drive plugged in: the preflight wants a boot the drive
  unlocked.
- **The testbed never sleeps.**  GNOME's idle auto-suspend (15 min after
  the last input, at GDM too) suspended the Thinkpad during a phase 1's
  `check --read-data`, and the controller's SSH timed out (Fedora 45,
  2026-11-20).  So adopt first writes `/etc/systemd/sleep.conf.d/90-backshot1.conf`
  (under elogind `/etc/elogind/sleep.conf.d/`), `AllowSuspend=no` and the
  rest: logind refuses every desktop's suspend from then on, between the
  steps too, and the restored system has the same file.  `backshot1 adopt
  --sleep-on` (`bs1-adopt --sleep-on`) removes it (on SteamOS there are two:
  its section, below).  The preflight, phase 1,
  verify and check-boot also hold a logind block inhibitor (sleep, idle,
  the lid switch; `systemd-inhibit --list` shows BackShot1's) while they
  run, which needs no adopt; without logind (no elogind under runit,
  OpenRC, sysvinit or shepherd) neither is there, and they say so.
- The USB Ethernet adapter stays plugged in: the images are wired-only.

## The run

`x13` below stands for the testbed asked for; the text after the examples
leaves `--on` out of a step's name.

    backshot1 --on x13 stage TOOLS_DIR       scripts and tools onto the backup drive
    backshot1 --on x13 phase1                back up; check --read-data; prints RUN=...

or, where the SSH connection may drop during phase 1 (a long backup, Wi-Fi,
a controller that sleeps):

    backshot1 --on x13 phase1 --detach       the same, apart from the SSH session, polled

`phase1 --detach` (GF3, docs/design/gentoo-finish.md) is phase 2's pattern
on the installed system: `bs1-backup --detach` starts phase 1 with `setsid
-f` (FreeBSD: `daemon`), on systemd inside a scope of its own (`systemd-run
--scope`, out of the SSH session's, which logind kills at its end where
`KillUserProcesses` is set), and returns; its output goes to
`/run/backotter/phase1.out` (FreeBSD: `/var/run/backotter`), its exit status
to `phase1.exit` once it ends.  The controller polls that every 20 s, as
`phase2` polls `restore.exit`, through dropped connections (it gives up once
the machine hasn't answered for 10 min, or after `BS1_PHASE1_LIMIT` minutes,
300; phase 1 then goes on there, and nobody saves its record here: once it
has passed, `save-run NAME`, below), then prints the output's last 30 lines,
`UNLOCK=` and `RUN=` among them, and exits with phase 1's status.  A second
`--detach` is refused while the first one's pid lives.  If the connection
drops while it is being started, the driver stops and says that it may be
running, its record unsaved.  Detaching replaces the
A100's hand-started phase 1s (`systemd-run`, `setsid nohup`), one of which
failed on its own log written into `/` (Gentoo, below): the output stays in
`/run`.  Not on Puppy, whose `/run` is in the save layer phase 1 backs up,
nor on EasyOS, whose `/run` is in its session on the working partition.
So far tested by `test_bs1_phase1_detach.py` only: its `bs1-qemu.py`
rehearsals (`--detach --ssh-drop`, gentoo-finish.md GF3) haven't run yet.

The person clicks Done, which authorizes erasing the internal disk.  The stick and
the backup drive stay plugged in.

    backshot1 --on x13 to-stick              reboots into the stick, once, by BootNext,
                                             waits for it (7 min) and runs find-rescue

Before it changes any boot variable, `bs1-to-stick` mounts the stick's
BACKOTTER partition read-only and stops, naming the `add-ssh-key.sh` line
above, unless `backotter/authorized_keys` has a key line (as `key-access`
reads it) and `backotter/ssh_host_ed25519_key` is an OpenSSH private key; and,
where the drive has `backshot1/keys/` from `stage`, unless the first holds the
controller's key and the second is the pinned host key (`ssh-keygen -y`;
without `ssh-keygen` that comparison is skipped, and it says so).  A
reflashed stick without its keys cost two 7-min waits before this
(2026-11-21).  Before that, it stops if more than one disk has a BACKOTTER
partition (two BackOtter sticks plugged in: BootNext could name the wrong
one), naming each by /dev name, model and serial; `STICK_SERIAL` in bs1.conf,
where set, picks the stick by its serial instead (not on g3: "g3's switch").

The rescue image's boot menu (docs/design/boot-menu.md, since 2026-12-11)
waits for a key; before, it booted "BackOtter rescue" after 10 s, and the
7-min wait counts on that.  So, once the keys check out and still before any
boot variable changes, `bs1-to-stick` writes `backotter/boot.env` on the
stick's BACKOTTER partition naming `advanced>bko-rescue` (the "BackOtter
menu" entry, which writes nothing without a person) with a 10 s timeout:
GRUB's 1024-byte environment block, byte for byte what `bko-holt stick
--boot-default advanced>bko-rescue` writes, which can't run from the
installed system (it writes only the stick it was started from).  It writes
it as `boot.env.new`, syncs, renames, and reads it back from a read-only
mount (where a desktop has BACKOTTER mounted, there); a stick that has it
already isn't written.  If that fails it stops, BootNext untouched.  The file
stays on the stick, so it boots the menu by itself after 10 s from then on,
as the old image did; `bko-holt stick --boot-default none`, run on the
booted stick, removes it.  The FreeBSD stick has its own loader: nothing is
written there.

If that doesn't work, the laptop comes back up as it was, and the person boots the
stick by hand (on g3 with Esc: "g3's switch"), then runs `find-rescue`.  It
needs a UEFI system.  Where there's no `efibootmgr` (AerynOS packages none), `bs1-efi` writes the same
entry, byte for byte, and BootNext through efivarfs; `BS1_EFI=efivarfs`
takes that way where `efibootmgr` is there too.

### The drive's check

On g3, 2026-12-20, the drive's staged `bs1-to-stick` had bit flips (`fi`
read `bi`), found only because bash stopped on them at `to-stick`, after
BootNext was set (docs/design/nobara.md, "Worth watching"); a flipped
`bs1-restore` could wipe the wrong way.  So:

- `stage` (each of its ways: over SSH, `--rescue`, the FreeBSD lane) writes
  `backshot1/SHA256SUMS` on the drive, `sha256sum -c`'s format: the
  controller's hashes, from the sources here, of every file it sent there
  but `keys/` (no hash of a secret is kept), `runs/` and media: the
  scripts, `bs1.conf`, `bin/`.  Then it reads them back on the machine,
  after `sync` and with the page cache dropped (`drop_caches`, as root;
  FreeBSD can't, and says so), and fails, naming the files, unless each is
  what it sent.
- `to-stick` (before `bs1-to-stick` runs, so before any boot variable
  changes) and `phase2` (before `bs1-list` and `bs1-restore`), so each
  `cycle` round, check the drive the same way, and `backshot1 drive-check`
  does so on its own (it changes nothing).  A script must be this
  checkout's; `bin/` and `bs1.conf` what `stage` sent (`bs1.conf` may be
  another conf's: mybig512's, after `drive-label mybig512`, which keeps the
  staged one as `bs1.conf.own`).  Only the files `SHA256SUMS` lists are
  checked, so the FreeBSD lane's `bs1-lane`, which the Linux `stage` doesn't
  send, isn't.  Otherwise they stop, nothing changed, and name each file:
  changed on the drive (neither stage's nor the checkout's: a flip), as
  staged but the checkout has changed since, missing, or not a file any
  stage sends.  Then stage again (`stage --rescue` from the stick); a
  drive staged before this check has no `SHA256SUMS` and must be staged
  again too.

### Pulling the drive

Before any step that says to unplug the backup drive, run

    backshot1 --on x13 release-drive         unmounts every mount of the drive on the
                                             machine, and says SAFE TO PULL, or why not

and pull it only once it says `SAFE TO PULL`.  On 2026-12-07 the drive was
pulled while phase 1's mount at `/mnt/bs1-backup` was still there, and XFS
shut down.  It works on the installed system, else on the stick (after
`find-rescue`), as root; `bs1-release` goes over SSH on stdin, never from
the drive, which it would hold.  Every mount of the drive's label goes,
the deepest first: plain `umount`, three tries 2 s apart, naming the
processes that hold it (`fuser -vm`, else from `/proc`); only then `umount
-l` (FreeBSD: `umount -f`), as the last resort.  It then waits up to
`BS1_RELEASE_WAIT` seconds (default 60) until the kernel has let go of the
file system (no `/sys/fs/xfs/NAME`, and the partition opens with
`O_EXCL`), since a lazy unmount only hides a file system something still
holds.

On Linux the disk's other partitions go next, since a desktop mounts every
partition of a stick (deepin: the ESP and BACKOTTER, under `/media/bko`):
every mount of them under `/media`, `/run/media` or `/mnt`, by plain
`umount` only, never `-l`.  A mount anywhere else is the running system's
own and stays: a drive may be a rescue disk
too (mybig512 was, 2026-12-06 to 2026-12-13), and a stick booted from it
(not from RAM) has `/cdrom` there.  It says `NOT SAFE TO PULL` and exits 1
when the time runs out, or when anything on the drive's disk is still
mounted, swap, mapped, or held by the kernel (a mount in another mount
namespace).  With no drive there it says so, and that it is safe.

With the drive unplugged (a run from RAM, say), the drive's `bs1-to-stick`
can't run, so:

    backshot1 --on x13 to-stick --no-drive   reboots into the stick, once, by BootNext,
                                             as to-stick does, the drive not needed

It copies this checkout's `bs1-to-stick`, `bs1-common`, `bs1-efi` (for g3
`bs1-stick-switch` too), the conf
and the controller's two public keys (what `stage` puts in
`backshot1/keys/`) into a new directory under `/run` on the installed
system, runs it as root and removes it.  So the same checks hold: one
BackOtter stick (or `STICK_SERIAL`'s), its own BACKOTTER partition's keys
against the controller's, `backotter/boot.env`, a "BKO rescue" entry out
of BootOrder, and BootNext.  Then it waits for the stick and runs `find-rescue`, as
`to-stick` does.  Linux only (the FreeBSD lane's guard needs the drive).
This is what was done by hand on 2026-12-07.

    backshot1 --on x13 find-rescue           by the testbed's MAC addresses; hostname is backotter
    backshot1 --on x13 plan NAME             reads the whole backup, plans; erases nothing
    backshot1 --on x13 phase2 NAME           wipes, restores, compares, redoes the boot loader
    backshot1 --on x13 reboot                BootNext is the restored system; the stick's
                                             "BKO rescue" entry deleted first (g3: the
                                             stick's switch first, which deletes it)
    backshot1 --on x13 wait-host             until `x13.local` answers (10 min); its
                                             hostname and PRETTY_NAME

`reboot` leaves no "BKO rescue" entry in the firmware, on any testbed (the
user, 2026-12-16).  By then that entry has done its one job: BootNext named
it once, the firmware used that up starting the stick, and the restore has
pointed BootNext at the restored system since, so the next boots are the
internal disk's either way.  On the X13 and the A100 it deletes it from the
stick, before the restart: `bs1-rescue-entry` (this checkout's, over SSH, as
the switch's script goes) finds the stick as `bs1-to-stick` does and runs
`bs1-efi delete "BKO rescue" ESP`, which deletes only an entry described
exactly so whose `HD()` node names the stick's ESP (its partition number, GPT
GUID or MBR signature), and its number in BootOrder or BootNext should either
have it.  Another entry of that description is kept, and said.  The FreeBSD
lane's stick has neither bash nor python3 without the drive, so there it is
`bs1-lane rescue-entry`: base `efibootmgr -B` for each such entry whose
`HD()` matches gpart's `efimedia` for the stick's slice 1.  g3's switch
deletes it as it always has (above, "g3's switch").  If the deletion fails,
`reboot` warns and restarts anyway: the entry is out of BootOrder, and the
next `to-stick` deletes every "BKO rescue" entry before it makes its own.

Once `x13.local` answers again:

    backshot1 --on x13 verify NAME           the checks; exit 0 and RESULT say PASS

A check that can't look is `n/a`, counted in RESULT and not as passed.  So are
"the boot finished" and "no unit fails" under OpenRC, runit, s6 and sysvinit;
Slackware, PCLinuxOS, Puppy, EasyOS and MX Linux's sysvinit have the first
alone, Shepherd the second alone, systemd, dinit and FreeBSD both.

Under systemd, "no unit fails" prints the end of the journal of each unit that
failed and hadn't before the backup.  It allows one such failure: elementary OS
8's `io.elementary.settings-daemon.check-for-firmware-updates.service`, if this
boot's journal has busctl's "Failed to set bus address" for it.  It is a system
service that asks for a user's bus, so it fails each time its daily timer
starts it, restored or not; a restore booted a day or more after the backup
starts it at once.  The same unit failing with any other words, and any other
unit, still fails the check.

On an ostree system, then the rollback, as below:

    backshot1 --on x13 check-boot NAME       the deployment this boot started, against the baseline

The tree is mounted at `/run/bs1-src` and backed up as `/mnt/bs1-src`
(`--as-path`), so every snapshot is `latest:/mnt/bs1-src`, older backups' too.

`find-rescue` tries every address the controller's ARP cache has for each of
the laptop's MACs (the two USB Ethernet adapters and the testbed's onboard port), since
stale entries for the same MAC stay there, and macOS's `arp` writes
`00:e0:...` as `0:e0:...` (on Linux, net-tools' `arp -an`, else `ip neigh`).
Its ping waits 700 ms an address on macOS (`-W 700 -t 1`) and a second on
Linux (`-W 1 -w 1`: there -W is seconds and -t the TTL).  Only the address
that is an unlocked rescue stick with the internal disk's serial wins, and
only that one is saved for `plan` and `phase2`.  It pings the network of the installed system's wired adapter
(the one with one of those MACs), as `to-stick` saw it: the whole subnet down
to a /22 (a TP-Link Deco's 192.168.68.0/22), only the address's own /24 on a
wider one.  `BS1_PREFIX=192.168.1` says which /24 instead.

The stick's sshd takes `backotter` alone.  After a few tries as root (the
driver looking for the installed system under its names) it drops every
connection from the controller for 15 to 20 s: "Connection reset by peer" or
"Connection closed by ADDRESS port 22", ssh exit 255 (g3, 2026-12-13 and
2026-12-27).  The driver does three things about it:

- **It asks the stick first.**  Once `find-rescue` has saved the stick's
  address, each step first asks that address as `backotter`, until `reboot`
  restarts the stick or a step finds the installed system up.  If the stick
  answers, with its marker and the testbed's internal disk, the step doesn't
  try root.  If not, it looks for the installed system as before.  A stick
  booted by hand later is still found: `find-rescue`, or the first step that
  reaches it, puts it first again.  Two files in the state folder keep this:
  `stick-last` (don't ask the stick first) and `rescue-gone` (the stick was
  restarted, so the installed system may have its address by now, and is
  looked for there too).  Only a stick that `find-rescue` or `wait-install`
  finds clears `rescue-gone`: a step may have reached one that was still
  shutting down.  `find-rescue` doesn't try root once the network is known.
- **It asks a stick that refuses again**, every 20 s, three times, and says
  so.  That goes for every command that reads, copies files or tidies up on
  the stick.  It only does so when ssh's own log (`LogLevel=DEBUG1`) proves
  that the connection was dropped before the login, so nothing had run.  With
  a login in the log, or no proof either way, the step stops as it would have.
  You see ssh's errors, but not the rest of that log.
  A command's input is made afresh for each try, and the internal disk is
  checked again after each wait.  The check before each step
  (`machine_check`) and `reboot` also ask again when nothing answers at all.
- **It sends some commands once only**, whatever ssh says: phase 2's restore,
  the start of a bootstrap, `format-lane`, the ZimaOS backup and the stick's
  reboot.

`reboot` asks root once, and only when the stick isn't what answers at its
address: it restarts whichever of the two systems is up, by what it is (the
stick's marker and the internal disk), the installed system as `restart`
does; with neither it restarts nothing (FreeBSD lane: "Known gaps").

## The hands-free cycle

Repeated restores of one backup need nobody at the laptop, once the firmware
is set up:

- The stick must be in one of the laptop's own USB ports, not on a hub.  On
  the X13, behind an external hub, a boot aimed at the stick by BootNext
  reached it 1 time in 5 and otherwise fell through to the internal disk; in
  a laptop port it reached it 5 times in 5.
- On the X13, the firmware's `BootMode` was `Diagnostics`; those 5 boots
  were all in that mode, and `Quick` wasn't tried with the stick in a laptop
  port.  It can be set over SSH, as root, with no visit to the firmware's
  setup (where the firmware has `thinklmi`):

      echo Diagnostics > /sys/class/firmware-attributes/thinklmi/attributes/BootMode/current_value

  On the A100, BootNext reached the stick on its first try (2026-11-17).

- The stick and the backup drive stay plugged in, and the installed system
  (the one to start from) answers SSH.

Then:

    backshot1 --on x13 cycle NAME COUNT --erase-serial SERIAL [--reformat MOUNT=TYPE]...

does COUNT rounds of `to-stick`, `plan`, `phase2`, `reboot`, `wait-host` and
`verify`, and stops at the first failure.  After each `verify`, passed or
failed, and after a `phase2` that failed, it does `save-run` ("A run's copy on
the controller"): a copy that
fails is a warning, and the round's result stands.  `--phase1` in place of
NAME takes a new backup first, with `phase1 --detach`, and the rounds restore
that run (the refusals below then read its baseline).  `--erase-serial`, the
internal disk's serial number from the conf, is the authorization that
clicking Done gives by hand: this erases that disk, COUNT times.  The boot
entry is `bs1-to-stick`'s "BKO rescue", made again each round (it deletes
any left over) and deleted again by each round's `reboot`, and the restore
leaves BootNext on the restored system.  But
the restore's boot stage makes the source's own entries again (`efibootmgr
--create`, at the front of `BootOrder`), first deleting any entry for the
same partition and loader, so the count stays the same from round to round.

A system that makes no entry of its own (AerynOS: `bootctl install
--no-variables`) boots the ESP's removable-media loader, and left to choose,
a firmware that prefers a plugged-in stick would boot the stick again.  So
when no entry names a restored ESP, the restore makes a one-shot "BKO
restored" entry for that ESP's `EFI/BOOT/BOOTX64.EFI` (`bs1-efi oneshot`:
out of `BootOrder`, as "BKO rescue" is) and points BootNext at it.  Each
restore deletes the last round's first, so it stays one entry.

As a safety net the cycle still counts the entries after every round, in
efivarfs (the `Boot####` variables, so AerynOS's too), and stops once there
are more than `BS1_ENTRY_GROWTH` (8) more than after round 1; then delete the
copies (`efibootmgr -b XXXX -B`, or without it `bs1-efi delete LABEL`,
which `bs1-efi delete LABEL PARTITION` narrows to the entries that name
PARTITION) before the next cycle.

Before anything changes, the cycle refuses a run that needs a person each
round: one whose baseline's `unlock.txt` says `attended`, or that has no
`unlock.txt` (made before unlocking from the drive: restore it by hand, or
take a new backup); an ostree run (its rollback visit is at the console);
and a backup of a system not booted by UEFI.

Still needs a person:

- a restored system that doesn't come up: `wait-host` gives up after 10 min,
  and the cycle with it.  The next boot goes to the internal disk again, so
  getting back to the stick takes F12 (on g3 Esc, "g3's
  switch"), and a hang takes the power button (a
  battery defeats a smart plug);
- a reboot into the stick that falls through to the installed system
  (`to-stick` gives up after 7 min, and says why the last `find-rescue`
  failed): boot the stick by hand, then carry on from `find-rescue`;
- a stick that reboots during the restore: `phase2` stops as soon as the
  stick answers with another boot id (the restore ended with the old boot);
- a stick that hangs or loses its network during the restore: `phase2` gives
  up once the stick hasn't answered for 10 min, or once the restore has run
  for `BS1_RESTORE_LIMIT` minutes (300);
- the firmware's boot entries, once the cycle stops for them (above);
- an attended run's passphrase, and an ostree or deepin run's rollback visit.

## ostree: Bazzite, Silverblue, Kinoite

An image-mode system (`/run/ostree-booted`; docs/design/bazzite.md) has a
composefs overlay for `/`, so what BackShot1 backs up is fstab's tree, from
`bko-holt dump`'s `storage.backup_sources`: the physical root (`/sysroot`, the
btrfs subvolume holding `ostree/repo` and the deployments) at `/`, `/boot`,
the ESP, `/var/home` at `/home`, and `/var`.  The `/etc` and stateroot binds
are left out: their files are in the physical root already.

- **Hold the updates off** for as long as the run takes, from the backup to
  the last check: `systemctl disable --now uupd.timer` on Bazzite, and turn it
  back on (`systemctl enable --now uupd.timer`) on the restored system once
  it has passed.  Phase 1 and `verify` stop the updaters (uupd,
  rpm-ostreed-automatic, bootc-fetch-apply-updates) for their own boot
  anyway, and `verify` fails if one ran since the boot.
- **bs1-adopt installs nothing** there (`/usr` is the image's, read-only).
  If a tool BackShot1 needs is missing, it stops and names it: layer it with
  `rpm-ostree install`, reboot, and run bs1-adopt again.  Kinoite 44 has
  them all.  What it writes lands in the booted deployment's `/etc` only, so
  the rollback keeps its old hostname and host key.
- **Preflight refuses** (and so does phase 1) when the OS isn't one
  `bko-holt dump` supports (a Bazzite that moved to 46 stops here); a
  deployment is staged, or pending (the next boot would start another one
  than the booted: reboot first, or `rpm-ostree cleanup -p`); an rpm-ostree
  transaction or an updater is running; or a btrfs subvolume that `btrfs
  subvolume list` shows is neither mounted nor inside one that is.
- **Phase 1 fails** if `ostree admin status` or `/boot/loader`'s target
  moved while it ran: the backup would hold /boot and the root on either
  side of a deploy.  Its baseline gains `deployments.txt` (the deployments
  and their hostnames, which one booted, the BLS entries' `options`, the
  command line but `BOOT_IMAGE=` (GRUB's count of the disks), SELinux, rpm-ostree's list, the image, bootupd, grubenv,
  `lsattr -d` of each deployment root, `ostree admin status`), `links.txt`
  (per filesystem, the regular files with more than one link, and how many
  paths have each link count) and `space.txt` (each btrfs filesystem's bytes
  in use).  The manifest compares each regular file's link count and inode
  flags under `ostree/`.
- **What verify adds,** after holding the updaters off and checking that
  rpm-ostree shows no staged or new deployment, then the manifest:
  - the booted deployment is the baseline's, checksum *and* serial (the
    two deployments may be one commit, told apart only by serial, kargs and
    `/etc`);
  - `/` is a composefs overlay, `/sysroot` is on the restored disk;
  - SELinux, `ostree admin status`, the deployments and their hostnames,
    each BLS entry's `options`, `/boot/loader` and the command line are the
    baseline's;
  - the link counts and the deployment roots' flags are the baseline's;
  - each btrfs filesystem uses at most 5% more than before (restored onto
    `compress=zstd:1`, it is usually smaller; broken hard links would make
    the repository about three times as big);
  - `ostree fsck` passes (every object's checksum, which covers its
    content, mode, owner and SELinux label), `rpm-ostree status` works,
    `bootupctl status` says "At latest version", `bootupd-state.json` is
    unchanged (so a first-boot ESP rewrite shows), and grubenv has no
    `boot_counter`.

  A gained `FS_NOCOMP_FL` on a repository object is not a difference: btrfs
  sets it as the restore writes data that won't compress.  Hardlinked
  symlinks come back as separate symlinks, which ostree doesn't mind.
- **The rollback boots too.**  After `verify` passes, boot the restored
  rollback once from the GRUB menu at the laptop's console (the second
  entry, its title ending `(ostree:1)`; if no menu shows, hold Esc as GRUB
  starts), then `backshot1 check-boot NAME`:
  the booted deployment must be the baseline's rollback, with that entry's
  kargs, its own hostname and SELinux as before, and the deployments
  unmoved.  If the rollback lacks bs1-adopt's host key (adopt ran in the
  default deployment only), the controller refuses it, and the console is
  the only way: check by eye that `rpm-ostree status` marks the rollback
  (`.0`) as booted and `cat /proc/cmdline` lacks the default's own kargs.
  Then reboot: GRUB starts the default again by itself, and `backshot1
  check-boot NAME` must say so.  Each check adds a line to the restore's
  `BOOTS`.  Nothing on the laptop is written for this but by GRUB itself.

### openKylin 3.0 SP1: ostree without rpm-ostree

openKylin (os-release `ID=openkylin` with `/run/ostree-booted`;
docs/design/openkylin.md, docs/design/openkylin-custom.md) is an ostree
system with none of Fedora's tools: no rpm-ostree, composefs, SELinux or
bootupd, and Debian's GRUB.  Its `/` is the booted deployment's directory
bound from the physical root, its stateroot `openkylin`, `/boot/loader` ->
`loader.0`.  bs1-ostree and bs1-verify have an openKylin arm (`is_openkylin`
in each; section 8.2 of openkylin-custom.md):

- **Preflight** reads `ostree admin status`: no `(staged)` deployment, and
  the first one listed (the next boot's) is the booted `*` one; then the
  btrfs subvolumes as above.  Output it can't read is a refusal.
- **The record** (`deployments.txt`) has `selinux -` and no `rpm-ostree`
  lines (rpm-ostree, getenforce and grub2-editenv are optional there), its
  grubenv from `grub-editenv /boot/grub/grubenv list`, and one more line,
  `rootfs TYPE`, the physical root's file system type.
- **verify** checks, instead of the composefs overlay, that `/` is the
  booted deployment (findmnt's FSROOT `/ostree/deploy/openkylin/deploy/C.N`)
  on a file system of the baseline's `rootfs` type; it leaves out
  rpm-ostree's list, `rpm-ostree status`, `bootupctl` and `bootupd-state`.
  The rest stays: `ostree fsck`, `ostree admin status`, the deployments, BLS
  entries, loader, command line, link counts, the deployments' `lsattr -d`
  (their immutable flag, which the restore puts back after filling them),
  btrfs space and grubenv's `boot_counter`.
- **check-boot** wants that same `/`, and `ostree admin status`'s
  deployments (stateroot, checksum and serial, in order) to be the
  baseline's, none staged, with the booted one (from the kernel's
  `ostree=`) marked `*`.  The command line is the booted BLS entry's
  `options` followed by the words GRUB adds after them (kylin's
  `15_ostree` writes `/etc/default/grub`'s `GRUB_CMDLINE_LINUX` and
  `_DEFAULT` there: `quiet splash loglevel=0 ... resume=UUID=...` on the
  A100), the same words as at the baseline's boot (its `cmdline` less its
  entry's options; a baseline whose command line doesn't start with them is
  compared exactly, as elsewhere).  And `/boot/grub` must hold nothing of
  `reboot-other`'s (below): no `custom.cfg` whose first line is
  `# bko-bs1: `, no `next_entry` in grubenv the baseline's record lacks.
- **The rollback boots too**, unattended (`bs1-kylin-other`, sent over SSH
  on stdin as `bs1-release` is; the design is ht1.sh's for the HoltTest
  guests, docs/design/openkylin.md, "How openKylin's GRUB picks the entry").
  openKylin has no tool that boots the other deployment once, and its
  grub.cfg has no plain entry for the rollback (only "Factory Restore", whose
  `factory-restore` would wipe the system back to the factory state after a
  y/n on Plymouth), so after `verify` passes:

      backshot1 --on a100 reboot-other          the rollback, once
      backshot1 --on a100 check-boot NAME       BOOT: rollback: PASS
      backshot1 --on a100 restart               the default again
      backshot1 --on a100 check-boot NAME       BOOT: default: PASS

  `reboot-other` checks it is openKylin, then (`set`) writes
  `/boot/grub/custom.cfg`, first line `# bko-bs1: one boot of DEPLOYMENT`,
  with one entry, `--id bko-bs1-rollback`: the body of grub.cfg's entry
  for the rollback, less kybackup's mode words (refused if `backup` or
  `restore` is still on its `linux` line); then `grub-editenv
  /boot/grub/grubenv set next_entry=bko-bs1-rollback`.  It refuses, and
  changes nothing, unless this boot is the default (`ostree admin
  status`'s first, booted), the entry leads to the deployment listed second
  (the rollback) and to no third, grubenv is there and not empty, and there
  is no `custom.cfg` and no `next_entry` yet, and unless the rollback would
  answer over SSH: kylin keeps an /etc (and /usr) overlay per deployment
  (`ostree/pkgs/ovl-CSUM.N/etc-ovl`, its live upper by `system-ovl.conf`'s
  Mode, as bs1-manifest reads it), and openkylin-bootstrap.sh's SSH is only
  in the default's, so the rollback's /etc must have the default's fixed
  host key (byte for byte: the driver pins it), `sshd_config`, every
  `sshd_config.d` file, the ssh units the default enables and fstab's
  `/root` and `/data` lines (root's `authorized_keys`), and its /usr
  `sbin/sshd`.  Else `set` says the rollback has no SSH from this driver:
  booted, it couldn't answer, and `check-boot NAME` couldn't reach it
  either, so boot it at the console (the GRUB menu at the machine) and
  look, or skip it.  The rollback is never given SSH (it is the restored
  system as the source had it).  On the A100 (2026-12-21) the rollback
  (.0) of a bootstrap install, armed before this check, booted to the
  desktop but never answered SSH (the driver timed out after 600 s; the
  user rebooted it at the console); `reboot-other --undo` cleaned up and
  `check-boot` on the default said `BOOT: default: PASS`.  So on such an
  install the four lines above stop at `reboot-other`'s refusal.  When `set`
  passes, the drive is let go and the next boot waited for, as `restart`
  does.  GRUB boots the entry once
  and empties `next_entry`; in that boot `reboot-other` deletes its
  `custom.cfg` and unsets `next_entry` (`undo`: `/boot/grub` byte for byte
  as before, the install's empty 1024-byte grubenv), and fails unless the
  deployment booted is the one it set.  So the way back needs nothing of
  its own: `next_entry` is one-shot, and a plain `restart` (or any reboot,
  by hand too) starts the default.  Only the restored system's
  `/boot/grub/custom.cfg` and grubenv are written, for one boot, after
  `verify` passed.

  Should `reboot-other` stop before the rollback boot is up (the drive not
  let go, the boot not answering, its SSH refused: then the console, and a
  reboot by hand starts the default), `backshot1 --on a100 reboot-other
  --undo` takes out what is left, in any boot: `custom.cfg` only if its
  first line is ours, `next_entry` only if it is ours or the empty one GRUB
  leaves (another's is left alone, and `--undo` fails).  Run it before any
  later `verify`: until then the manifest sees `custom.cfg` added and
  grubenv changed, and `check-boot` fails on them.  `stage` again first
  where the drive's `bs1-ostree` is older than this (2026-12-21): the
  command-line and leftover checks are in it.
- `/backup` (KYLIN-BACKUP) is fstab's `noauto`: `bko-holt dump` lists it
  with a read-only mount hint, and the tree mounts it so
  (`kylin_backup_hinted`); before the dump, `check_coverage` names it and
  passes over it.  `/data` isn't in the physical root: the tree makes that
  mount point and takes it away again (`ostree_mount_points`, `drop_tree`).
- **The manifest** (`bs1-manifest`'s `OPENKYLIN_*`, on a baseline with
  `ostree/pkgs/system-ovl.conf` and the default deployment's
  `ostree/pkgs/ovl-C.N`): the initramfs mounts `/etc`, `/usr` and
  `/var/lib` as overlays whose uppers depend on `system-ovl.conf`'s
  `[General] Mode`: in maintain mode (forced while
  `MaintainSub=preinstall`, as on the A100) that directory's
  `etc-ovl/etc-tmpupper`, `usr-ovl/usr-tmpupper` and
  `var-ovl/var-tmpupper/lib`; in user mode (`normal`) `etc-ovl/etc-upper`
  and `var-ovl/var-upper/lib`, `/usr` read-only.  The manifest records the
  mode in a first row (`/openkylin-mode`); a baseline from before that row
  takes the restored side's where `system-ovl.conf` has the baseline's
  bytes.  Only where the mode is known and the same on both sides are
  that mode's `/etc` and `/var/lib` uppers matched as `etc/` and `var/`;
  `data/root` and `data/home` as `root/` and `home/`; the overlays'
  `work/work` scratch (emptied at every mount) is expected.  The other
  mode's uppers (in user mode the tmpupper holds what a failed switch
  didn't save yet), the usr upper, the lower layers and the rollback
  deployment's `ovl-C.N` get no exceptions.  openKylin's own boot writes (each seen
  again at a plain reboot of the restored system): the same bytes again
  for ostree-maintain's `system-ovl.conf`, kaiming's `browsers.conf`,
  package list and repository summary, four `/etc` files and `/invaild
  path`; `kare-copy-config.sh`'s `ln -sfn` cups links in
  `/opt/system/{lib,resource}/cups` with the same target; other bytes
  (same mode and owner) in kaiming's `last_deferred_cleanup_boot_id`, two
  `/etc` files and two logs.  Run `openkylin-3.0-20261220-183353` (custom
  layout, the A100): 227 changed, 48 added and 5 missing paths, all of them
  that boot's or written by the live system during the backup.

Two layouts, two rows of `bs1-all/rows.json`, both by
`openkylin-bootstrap.sh` on the a100 lane, steps mode:

- `bs-openkylin`: the installer's default, LUKS2 (SM4) -> LVM `kylin-vg`
  with an ext4 root, data, backup and swap; family D, typed once at the
  first boot.
- `bs-openkylin-custom` (`--layout custom`): the installer's custom
  partition mode, unencrypted: GPT, ESP, 2G ext4 `/boot`, XFS root with the
  ostree sysroot, ext4 noauto `/backup`, btrfs `/data` (with `/home` and
  `/root` bound from it), an ext4 partition at `/srv` (mounted at
  `/var/srv`), a swap partition.  Nothing typed.

Both wait for os/openkylin's merge.  openKylin's updater units are not in
bs1-common's `UPDATERS` yet (open: the rehearsal names them).

## PikaOS: rEFInd and booster

PikaOS 4 boots by rEFInd (files on the ESP, its options in
`/boot/refind_linux.conf`) with a booster initramfs (docs/design/pikaos.md).
It goes onto the A100 from the stick, without the GUI:

    sudo bash /mnt/bs1-backup/backshot1/pika/pika-bootstrap.sh SERIAL \
        /mnt/bs1-backup/iso/pikaos4/PikaOS-Nest-GNOME-4.0-amd64-v3-26.08.20-4.iso \
        /mnt/bs1-backup/backshot1/pika/install.sh /mnt/bs1-backup/backshot1/keys a100

(`testvm/realworld/pika-bootstrap.sh` and `testvm/pika/install.sh`, copied
to the drive's `backshot1/pika/`).  It erases the disk with that serial
and runs PikaOS's own installer (the GTK installer's automatic XFS layout
and pikainstall) in a chroot of the ISO's live image: rEFInd gets its NVRAM
entry, and the system its host name, the fixed host key and the
controller's key, so `bs1-adopt` can run over SSH at once (it has nothing
to install).  The restore builds booster's image anew in the rescue's
chroot (host-only, for this machine) and installs no boot loader: it only
makes rEFInd's NVRAM entry again.  So `verify` wants every file in
`EFI/refind` back with its content (`bs1-manifest`'s `KEPT`, though the
rest of the ESP may change) and `refind_linux.conf` unchanged, and
`booster-reassert.timer` is held through phase 1 and `verify` as snapper's
timers are.  Passed 2026-11-14, run `pika-4-20261114-134728`.
`testvm/realworld/pika-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR` rehearses the
bootstrap in QEMU: a blank NVMe, the ISO on a USB drive, then the disk alone
by rEFInd's NVRAM entry.  It passed 2026-11-14, as did `bs1-qemu.py --virtio`
on `pikaos4`.

**On LUKS** (family P, 2026-11-27; not yet run on the Thinkpad), the same
command with `--luks` first:

    sudo bash /mnt/bs1-backup/backshot1/pika/pika-bootstrap.sh --luks SERIAL \
        /mnt/bs1-backup/iso/pikaos4/PikaOS-Nest-GNOME-4.0-amd64-v3-26.08.20-4.iso \
        /mnt/bs1-backup/backshot1/pika/install.sh /mnt/bs1-backup/backshot1/keys a100

It is the GTK installer's "Automatic" Btrfs layout with encryption on
(install.sh's `btrfs-luks`, the `pikaos4-luks` guest's, but with rEFInd's
NVRAM entry rather than BOOTX64 mode): the same ESP and ext4 `/boot`
(`PikaOS`), then LUKS2 `crypt_root` (cryptsetup's defaults, argon2id)
holding Btrfs `@` (/) and `@home`.  The passphrase is
`keys/disk-passphrase`'s bytes (no final newline, printable ASCII: it must
be typeable at booster's prompt); the script copies it to its chroot's
`/run` for install.sh's `PIKA_LUKS_KEYFILE`, so `cryptsetup luksFormat` and
`luksOpen` read it with `--key-file`, and removes the copy once the install
is done.  It is never printed, logged or put on a command line (pikainstall
gets no `-c`: it only keys a separate `/home` volume).  Everything it mounts
is under `/run/bko-pika`, so `/mnt/bs1-backup` stays readable throughout.
The first boot asks for the passphrase (booster's prompt, Plymouth's with
`splash`); `bs1-adopt` then sets up family P (below, "Unlocking from the
drive"), and the next boot, with `mybig512` plugged in, must unlock with
nothing typed before the backup (`backshot1 unlock` says `UNLOCK=drive`).
`pika-bootstrap-qemu.sh --luks TEST_IMG ISO WORK_DIR` rehearses all of that
(the install, a typed boot, `bs1-adopt`, a boot with a fake XFS `mybig512`
and nothing typed, a boot without it), typing the passphrase blind through
QEMU's monitor; PASS on Cinqcent 2026-11-27, as did `bs1-qemu.py --virtio
--luks-typed --luks-off` on `pikaos4-luks` (Chopin, a whole backup and
restore with family P).  In QEMU booster asked in text on the screen
("Enter passphrase for crypt_root:"), not through Plymouth's splash, even
on the `quiet splash` line; without the drive it asked about 35 s into the
boot, after the helper's "waiting up to 30 s for the backup drive
mybig512" and "no backup drive mybig512; asking instead".

## AnduinOS: the MOK-signed GRUB and its snapshots

AnduinOS 2 signs its own GRUB with a MOK made on the machine, behind
Ubuntu's shim, and keeps Btrfs snapshots with its Disk Snapshots Manager
(docs/design/anduinos.md).  It goes onto the A100 from the stick,
without the GUI:

    sudo bash /mnt/bs1-backup/backshot1/anduinos/anduinos-bootstrap.sh SERIAL \
        /mnt/bs1-backup/iso/anduinos2/AnduinOS-2.0.5-amd64.iso /mnt/bs1-backup/backshot1/keys a100

(`testvm/realworld/anduinos-bootstrap.sh` and `testvm/anduinos/plan.py`,
copied to the drive's `backshot1/anduinos/`).  It erases the disk with that
serial and runs AnduinOS's own installer backend (its "erase disk, Btrfs"
plan and `anduinos-installer-executor`) in a chroot of the ISO's live root,
with the ISO's files copied once beside it (`.tree`: the installer wants its
live media on a disk, not a loop device).  The installer makes the NVRAM
entry; the script adds the controller's key and the fixed host key and
enables sshd, so `bs1-adopt` has nothing to install.  The restore keeps
shim, MokManager and GRUB as the ESP brings them back (`KEPT`), runs
`grub-install --target=i386-pc` and `update-grub`, and makes the entry
again.  The manager's scheduler is held through phase 1 and `verify`.
Passed 2026-11-14, run `anduinos-2.0.5-20261114-153639`.

## KDE neon: Calamares's layout, from the stick

KDE neon 24.04 User Edition (docs/design/kde-neon.md) installs with
Calamares, a GUI.  `neon-bootstrap.sh` does what neon's Calamares does,
from the stick and without the GUI:

    sudo bash /mnt/bs1-backup/backshot1/neon/neon-bootstrap.sh SERIAL \
        /mnt/bs1-backup/backshot1/neon/neon-user-desk-20261025-1825.iso /mnt/bs1-backup/backshot1/keys a100

(`testvm/realworld/neon-bootstrap.sh`, copied to the drive's
`backshot1/neon/` beside the ISO, whose sha256 the script pins).  It erases the
disk with that serial (never a USB disk) and lays it out as Calamares does:
GPT, a 300 MiB ESP at /boot/efi, ext4 / and a 512 MiB /swapfile.  It copies
the live image, removes the live session's packages, installs the kernel,
openssh-server and shim, and runs `grub-install --bootloader-id=neon
--uefi-secure-boot`, which makes the NVRAM entry.  It also copies grub.cfg to
`EFI/ubuntu`, adds the controller's key and the fixed host key, and keeps
os-prober off with a grub.d drop-in, so the stick and mybig512 stay out of
grub.cfg.  About 5 minutes.  The restore runs `update-initramfs`,
`grub-install --bootloader-id=neon --no-nvram` and `update-grub`, then makes
the entry for `\EFI\neon\shimx64.efi`.  `bs1-adopt` needs nothing new.
Passed 2026-11-14, run `neon-24.04-20261114-141609`, with Secure Boot off in
the firmware.
`testvm/realworld/neon-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR` rehearses the
bootstrap in QEMU under Secure Boot: a blank NVMe, the ISO on a USB drive,
then the disk alone by the NVRAM entry, with grub.cfg checked for other
disks' systems.  Written 2026-11-15, not yet run.

## Slackware (15.0 or pinned -current): installpkg and ELILO, from the stick

Slackware's setup is a dialog-driven ramdisk with no answer file.
`slackware-bootstrap.sh` installs it from the stick the way the
`slackware15-uefi` guest is built (`make-bootstrap.sh slackware-uefi`,
`bootstrap/slackware.sh`; docs/design/slackware.md).  The Thinkpad runs
slackware64-current since 2026-11-22, from one pinned tree:

    sudo bash /mnt/bs1-backup/backshot1/slackware/slackware-bootstrap.sh SERIAL \
        /mnt/bs1-backup/backshot1/keys a100 /mnt/bs1-backup/slackware-cache current-20261121

Leave out the last argument (RELEASE) for 15.0.
(`testvm/realworld/slackware-bootstrap.sh`; the copy on the backup drive
is in `backshot1/slackware/`, with `slackware-pin.sh` and the runs' logs.)

**The pin.**  -current changes daily, so every install and restore test of
the -current Thinkpad uses the tree `slackware-pin.sh` fetched on
2026-11-22: `slackware-cache/current-20261121` on mybig512, the ChangeLog
entry of Sat Nov 21 23:11:21 UTC 2026, CHECKSUMS.md5 SHA-256
`9418aee6...eb9917`, 3049 files (999 packages of a, ap, d, l and n, the
top-level files, `slackware64/`'s FILE_LIST and MANIFEST.bz2), 2.9 GB, from
slackware.osuosl.org.  It is read-only (`chmod -R a-w`) and has a
`PINNED.txt`; `testvm/realworld/slackware-current.pin` documents it in the
repo.  slackware-pin.sh checks CHECKSUMS.md5 with gpgv against Slackware's
key (the tree's GPG-KEY, held to its fingerprint), every file against its
MD5, and every package against its .asc.  To check the pin again, offline:

    bash /mnt/bs1-backup/backshot1/slackware/slackware-pin.sh \
        /mnt/bs1-backup/slackware-cache --check current-20261121

It fetches nothing: the pin's own GPG-KEY (held to the fingerprint), its
CHECKSUMS.md5 against its signature, PINNED.txt and the `PINS` table, every
file, every package's .asc, and that it is still read-only (2026-11-22, on
the -current Thinkpad: PASS, 83 s).  A run without `--check` pins what the
mirror has now, so on any later day it makes a new pin; with a pin in the
cache already it stops and asks for `--new` (or `--check PIN`), and when
the mirror is still at a pin it checks that one instead.
slackware-bootstrap.sh never fetches into a pin: it holds CHECKSUMS.md5 to
the SHA-256 in its `PINS` table, then checks each package as for 15.0, and
stops if one is missing or fails.  A new pin means a new `current-DATE` and
a new row in `PINS` (slackware-bootstrap.sh and slackware-pin.sh) and in
bs1-adopt's `slk_pin_sha`.

For 15.0 it first fetches what the cache lacks of the 15.0 tree from
slackware.osuosl.org: CHECKSUMS.md5, checked with gpgv against Slackware's
key (pinned by fingerprint), then the 809 packages of series a, ap, d, l
and n (all but kernel-huge), each checked against its MD5 and its own .asc.
Only then does it erase the disk with that serial, which must be an NVMe
disk: fstab and root= name the root by device, as setup writes them, and a
SATA disk is sdb beside the stick but sda without it.  It lays the disk out
as GPT: a 512 MiB ESP at /boot/efi and ext4 / for the rest, with no swap.
/ is made with the tree's own mke2fs.conf (15.0's has no orphan_file, which
its e2fsck refuses; -current's e2fsprogs 1.47.4 has it).  Then it installs
every package with Slackware's own `installpkg --root`, running the
doinst.sh scripts under bash.  After that it writes what setup's
configuration steps write: fstab and root= by device name,
`thinkpad.localdomain`, Europe/Paris, and DHCP on eth0-eth2.  The machine's
wired adapters are pinned to those names in `70-persistent-net.rules`,
onboard first.  The initrd is mkinitrd's: for 15.0 from
`mkinitrd_command_generator.sh`'s command, for -current by `geninitrd`
(setup's `setup.01.mkinitrd`, GENERATOR=mkinitrd, which runs the same
generator) into `/boot/initrd-VERSION.img`.  ELILO's four files go in
`EFI/Slackware` (and `EFI/BOOT`).  The NVRAM entry "Slackware" goes first,
and is also set as BootNext.  The disk's old entries are removed.  sshd is
on, root logs in by key only (its password field is `*`), and the fixed
host key is installed.  Slackware's key goes into root's keyring for
slackpkg.  There is a user `m` with no password: set one with `passwd m`.
-current has avahi and nss-mdns (series l and n): avahi-daemon runs
(`rc.avahidaemon`) and nsswitch.conf asks `mdns4_minimal` first, as
shipped, so `thinkpad.local` resolves.  Slackware 15.0 has no avahi: find
its address by the MAC (`arp -an` on the Mac).

-current, kernel-generic 7.3.5 (modules bundled; it has had no kernel-huge
or kernel-modules since 2024): two things differ from setup.
`/etc/default/geninitrd` gets `AUTO_UPDATE_GRUB=false`: ELILO boots the
machine, and update-grub's os-prober mounted the stick's and the backup
drive's partitions on the first run.  And the chroot's gpg (2.4) left
keyboxd and gpg-agent running there, which kept the target busy, so they
are stopped (`gpgconf --kill all`).  The ESP keeps a copy of the kernel and
initrd (ELILO boots `EFI/Slackware`'s, not /boot's), so after a kernel
upgrade run `eliloconfig` (or copy `/boot/vmlinuz-generic` and
`/boot/initrd-generic.img` to `EFI/Slackware/vmlinuz` and `initrd.gz`).
geninitrd makes the initrd itself when the kernel package is installed.
slackpkg's mirror is the pin itself,
`file:///mnt/bs1-backup/slackware-cache/current-20261121/`, never live
-current, so `slackpkg update` and `upgrade-all` keep the machine on its
pin (with mybig512 mounted at /mnt/bs1-backup; without it slackpkg finds no
mirror and stops; since 2026-12-14 the pin is in mybig512's copy on Bigfoot,
`tree/slackware-cache`, and goes onto a testbed's drive by hand).  Only series a, ap, d, l and n are in the pin, so
`slackpkg install` of anything else fails.  (Until 2026-11-22 the bootstrap
wrote osuosl's slackware64-current there; the Thinkpad's
`/etc/slackpkg/mirrors` was changed by hand, and `slackpkg update` against
the pin works.)

15.0: the tree is 15.0 as released (kernel 5.15.19); `slackpkg update &&
slackpkg upgrade-all` brings in patches/.  That includes kernel-generic and
kernel-modules, but the ESP keeps the old `vmlinuz` and `initrd.gz` in
`EFI/Slackware`, and the old /lib/modules is gone: the machine would boot
the old kernel without its modules, so without its network driver.  Before
rebooting, make the new kernel's initrd and copy both to `EFI/Slackware`:
yes at slackpkg's kernel prompts, or by hand, mkinitrd with the command
`/usr/share/mkinitrd/mkinitrd_command_generator.sh -r -k NEW_VERSION`
prints, then `eliloconfig`.  (`EFI/BOOT`, the fallback, keeps the old
pair.)

**bs1-adopt on Slackware** (2026-11-22).  Its PID 1 is sysvinit's, but
the services are rc.d's: adopt makes `/etc/rc.d/rc.NAME` executable (so
rc.M, or rc.inet2 for sshd, starts it at boot) and runs `rc.NAME restart`,
or `start` when that fails (`rc.sshd restart` stops only the listener, so
the controller's session stays; its start makes the RSA and ECDSA host keys
again, which adopt removed: harmless, the controller pins the ed25519 one).
`/etc/HOSTNAME` keeps its fully qualified form, the domain as it was
(`thinkpad.localdomain`), because rc.M gives the kernel that name; bs1-common's
`this_host` reads the kernel's name up to its first dot.  avahi: the avahi
user and group, `rc.messagebus` and `rc.avahidaemon` executable, and
`mdns4_minimal` in nsswitch.conf (all as -current ships them).  The
sleep.conf drop-in goes in `/etc/elogind/sleep.conf.d`, and elogind honours
it (`CanSuspend` said `no` after adopt).  The package list is pkgtools'
(`/var/lib/pkgtools/packages`), not Slackware's rpm.  Packages are never
pulled with slackpkg: a missing one is installed with `installpkg`, by
name, from the tree on mybig512 the system was installed from
(`slackware-cache/current-DATE` or `slackware64-15.0`), the one tree whose
packages are exactly the installed ones.  Only trees checked as
slackware-bootstrap.sh checks them count: `slackware64-15.0`, or a pin
bs1-adopt knows (`slk_pin_sha`, the `PINS` SHA-256, also its PINNED.txt's;
never a `.part` slackware-pin.sh left), with CHECKSUMS.md5 signed by
Slackware's key (the pin's GPG-KEY, or `slackware-key.gpg` for 15.0, held
to the fingerprint); each package is held to its MD5 there and to its own
.asc before installpkg.  A system that took a package from anywhere else
matches no tree, and two trees that both match aren't guessed between:
adopt stops and says to install it by hand.  A full install
(series a, ap, d, l and n, as `slackware-bootstrap.sh` makes it) lacks
nothing.  bs1-verify waits for rc.M to finish (sshd is up before it is).
bs1-manifest's Slackware churn (a reboot of the -current Thinkpad,
2026-11-22): rc.M's cache updates at every boot (all of `usr/share/mime`,
gschemas.compiled, intent.cache, gdk-pixbuf's loaders.cache), rc.udev's
hwdb.bin come back with the same bytes; `etc/adjtime` (rc.6's hwclock) and
`etc/resolv.conf.bak` may differ, and so may `etc/ntp.conf` where dhcpcd's
ntp hook is installed: it writes the lease's NTP servers at every lease, and
a router may hand out another one (the Thinkpad's did, 2026-11-23).

**bko-holt takes the pinned -current** since 24d0f28 (dump and load:
geninitrd's initrd, the kernel at `/boot/vmlinuz-VERSION`, ELILO).  The
Thinkpad's first BackShot1 on it, slackware-16.0-20261123-042127: 379,312
files, the restored system up by itself, no unit failed.

The stick isn't setup's ramdisk, so installpkg runs with Slackware's own
tar, `--numeric-owner`, and bash as `sh`.  The doinst.sh scripts that
chown by name run a second time in the chroot.  Ubuntu's tar 1.35 drops
every `var/log/setup` file (it won't extract through a symlink; -current's
own tar 1.35 does, tried 2026-11-22), and names map to Ubuntu's IDs.  All
four are still needed for -current.  Run on the Thinkpad: 15.0 on
2026-11-22, about 9 minutes with the cache full, root SSH at
192.168.68.67 68 s after the reboot.  -current (pin current-20261121) the
same day, about 11 minutes: it booted kernel 7.3.5 by the NVRAM entry, and
`ssh root@thinkpad.local` answered 72 s after the reboot (by address too,
192.168.68.65); mybig512 mounts there (`mount -L mybig512 /mnt/bs1-backup`).

## Guix System from the stick, plain or on LUKS (family G)

Guix System 1.5.0 goes onto the A100 from the stick the way Guix's
manual installs from another distro (docs/design/guix.md, "What GX8 found"):
`testvm/realworld/guix-bootstrap.sh`, which reads Guix's binary tarball and
the drive's `keys/`.  The drive's `backshot1/guix/` holds the script,
`guix-binary-1.5.0.x86_64-linux.tar.xz` (SHA-256 `aa410254...f47817`), its
`.sig` and GNU's `gnu-keyring.gpg`.  This checks it there, and must say "Good
signature" (Efraim Flashner's key `A28BF40C...8351`):

    cd /mnt/bs1-backup/backshot1/guix && gpgv --keyring ./gnu-keyring.gpg \
        guix-binary-1.5.0.x86_64-linux.tar.xz.sig guix-binary-1.5.0.x86_64-linux.tar.xz

Then `backshot1 to-stick`, and on the stick (`ssh -t` as `backotter`, at
the address `find-rescue` saved, with the drive mounted at `/mnt/bs1-backup`).
Without encryption (the layout in the script's header):

    sudo bash /mnt/bs1-backup/backshot1/guix/guix-bootstrap.sh SERIAL \
        /mnt/bs1-backup/backshot1/guix/guix-binary-1.5.0.x86_64-linux.tar.xz /mnt/bs1-backup/backshot1/keys a100

With the root on LUKS1 (`--luks`: `guix15-luks`'s layout, the ESP and swap
plain), in three steps.  The passphrase is typed by the person, never read
from a file, so the middle step is theirs:

    sudo bash /mnt/bs1-backup/backshot1/guix/guix-bootstrap.sh --luks prepare SERIAL
    sudo cryptsetup luksFormat --type luks1 ... /dev/nvme0n1p3 && sudo cryptsetup open /dev/nvme0n1p3 cryptroot
    sudo bash /mnt/bs1-backup/backshot1/guix/guix-bootstrap.sh --luks install SERIAL \
        /mnt/bs1-backup/backshot1/guix/guix-binary-1.5.0.x86_64-linux.tar.xz /mnt/bs1-backup/backshot1/keys a100

`prepare` wipes and partitions the disk and prints the exact `cryptsetup`
line.  Type the passphrase in `keys/disk-passphrase`, or adopt's LUKS step
stops: the drive's key must open the volume.  LUKS1, since Guix's GRUB 2.12
has no Argon2.  `install` refuses unless `cryptroot` is open on that disk's
third partition, LUKS1.  It writes a `config.scm` with the volume as a
`luks-device-mapping` mapped device by its LUKS UUID and the file systems on
`/dev/mapper/cryptroot`, as Guix's installer does.  It checks that GRUB's
image reads `/boot/grub` from the volume, and closes `cryptroot` at the end.
A failed `install` unmounts everything but leaves `cryptroot` open: run it
again.  `guix system init` takes ~13 min either way.  Each run prints
`BKO-GUIX-INSTALL-OK` last.  `grub-install` leaves "Guix" first in BootOrder.

On the LUKS install, each boot asks twice at the laptop's console until
adopt: first GRUB's `Enter passphrase for hd0,gpt3 (...)`, then the
initrd's.  Both read the US layout, so on the A100's French keyboard type
where the US keys would be.  Then `backshot1 wait-host` and `adopt`.
Adopt's Guix arm does its first reconfigure (~17 min); on LUKS its family G
then makes GRUB and the initrd unlock from the drive ("Unlocking from the
drive").  Reboot with the drive plugged in and nothing typed, then
`unlock` (it must say `drive`), `preflight`, `phase1` and `cycle NAME 1
--erase-serial SERIAL`.  `testvm/realworld/guix-bootstrap-qemu.sh [--luks]
TEST_IMG TARBALL WORK_DIR` rehearses either mode in QEMU.

## Void musl on encrypted ZFS, ZFSBootMenu (family Z)

Void Linux (musl) with its root on a natively encrypted ZFS pool, booted by
ZFSBootMenu's v3.1.0 release EFI image: the `void-zbm-enc` guest's layout
(ZFSBootMenu's own Void guide) on real hardware, with Xfce and LightDM.
Pool `zroot`, boot environments `zroot/ROOT/void` (Void's default kernel and
a newer series, linux7.2 on 2026-11-19) and its clone `zroot/ROOT/void-6.18`
(the default kernel only), `zroot/home` and `zroot/var/log` shared.
`testvm/realworld/void-zbm-bootstrap.sh` installs it from the stick; its
header has the layout and the two musl gotchas.

The inputs are pinned by SHA-256 in the script; their signatures are checked
on a farm host, as make-void-zfs.sh and make-bootstrap.sh check them.  The
rootfs check needs `minisign` (Void's key), the ZFSBootMenu check
`signify-openbsd`: every build host (Chopin, Cinqcent, Copland, Cage,
Czerny) has both, and Choubox has no minisign (2026-11-27).  Each check
runs where its inputs are: `void-musl-rootfs/` is in Cinqcent's
rebuild-inputs only and `void-zbm/` in Chopin's only, until rebuild-inputs
are copied to every build host (docs/design/img-speed.md F12).  On a host
that has both directories the two commands can go in one ssh.  Each line
must print OK:

    ssh m@cinqcent.local 'cd /bkoscratch/rebuild-inputs/void-musl-rootfs &&
      minisign -q -V -P RWT5+SoQD+dWTeOdNuc4Q/jq2+3+jpql7+JJp4WukkxTdpsZlk2EGuPj -m sha256sum.txt -x sha256sum.sig &&
      sha256sum -c --ignore-missing --quiet sha256sum.txt && echo VOID-SIG-OK'
    ssh m@chopin.local 'cd /bkoscratch/rebuild-inputs/void-zbm &&
      grep -qxF RWSUawlGznCLF8NxEb1EyrGpP2eIR9l7JIZgLzCdv+64uBDvfXNJm+cF zfsbootmenu.pub &&
      signify-openbsd -V -q -p zfsbootmenu.pub -x sha256.sig -m sha256.txt &&
      sha256sum -c --ignore-missing --quiet sha256.txt && echo ZBM-SIG-OK'

`void-x86_64-musl-ROOTFS-20250202.tar.xz` (from `void-musl-rootfs/`),
`zfsbootmenu-release-x86_64-v3.1.0-linux6.12.EFI` (from `void-zbm/`) and the
script go onto the drive's `backshot1/void-zbm/`, while the installed system
(or a Void live ISO) has the drive mounted; `sha256sum` them there.  The
script keeps xbps's package cache and every run's log
(`install-DATE-exitRC.log`) in that directory too.  The release image goes
on the ESP as released (no `zbm-kcl`): `bs1-adopt` rewrites its `.cmdline`.

Then `backshot1 to-stick` (it works from Void's live ISO as well: plain
`reboot`, the live system's efibootmgr), and on the stick, detached, since
it takes a while (two DKMS builds of zfs, ~1.5 GB of packages):

    sudo env BACKUP_LABEL=bs1-a100 BACKUP_FSTYPE=ext4 \
        bash /mnt/bs1-backup/backshot1/void-zbm/void-zbm-bootstrap.sh --detach SERIAL a100

(or from a copy in the stick's `/tmp`: it finds that drive, by default LABEL=mybig512, gone since
2026-12-14, so name the drive as above, and mounts it at `/mnt/bs1-backup` itself).  It refuses a SERIAL that isn't exactly one
NVMe disk with a `/dev/disk/by-id/nvme-*_SERIAL` link, or the disk the
drive is on.  Wait for `/run/bko-void-zbm/exit` (a dropped SSH connection
doesn't stop the run; the log is `/run/bko-void-zbm/install.log`): success
is `0` and the last line `BKO-VOID-ZBM-INSTALL-OK`.  A failed run can just
be run again: every run starts from the wipe.  The script leaves
`ZFSBootMenu` first in BootOrder and its number in
`/run/bko-void-zbm/zbm-entry` (`ZBM_ENTRY=NNNN`), for `efibootmgr -n` before
the reboot.

**The person types the passphrase once**, at the first boot: ZFSBootMenu
asks `Enter passphrase for 'zroot':`, the passphrase in
`keys/disk-passphrase`, on the US layout whatever the keys say (the release
image sets no keymap; on the A100's French keyboard, type where the US keys
would be).  Its menu then counts down and boots `zroot/ROOT/void`; the boot
environment's initramfs opens the pool with `/etc/zfs/zroot.key`.  Start
`backshot1 wait-host` once the passphrase is typed (it gives up after
10 min, and ZFSBootMenu waits for as long as nobody types).  Unplug a Void
live stick while there: preflight refuses extra USB disks.  Root and `m`
have no password (`*`): the way in is SSH, and `ssh -t ... root@a100.local
passwd m` lets LightDM log `m` in.  `hostid` prints `00000000` on musl;
`/etc/hostid` (` 0c b1 ba 00`) and `spl_hostid` are what ZFS reads.  The
other boot environment boots from ZFSBootMenu's menu (`/etc/bko-be` names
it).

Then `backshot1 adopt` (family Z, below in "Unlocking from the drive"),
reboot, `wait-host` (nobody types now), `unlock` (it must say `drive`;
`typed` means the firmware booted `ZFSBootMenu (Backup)` or the removable
path `EFI/BOOT/BOOTX64.EFI`, neither of which adopt changes), `preflight`,
then `phase1` (it prints `RUN=NAME`) and
`cycle NAME 1 --erase-serial SERIAL`.  Passed 2026-11-19, run
`void-20261119-133257`: unattended (`UNLOCK=drive`), the round in 7 min,
115,399 files compared, 0 unexpected.

## Gentoo on the A100: systemd, LVM on LUKS2 (family S)

Gentoo on the A100 has the `gentoo-systemd` guest's shape, at real sizes:
UEFI, GPT, a 1 GiB ESP that is `/boot` (the kernels, dracut's initramfs,
GRUB in `EFI/gentoo` with an NVRAM entry `gentoo`, and `EFI/BOOT/BOOTX64.EFI`),
then LUKS2 (`cryptroot`, cryptsetup's defaults) holding LVM `vg0`: `root`
64 GiB ext4, `swap` 4 GiB, the rest free.  systemd, dracut's
`systemd-cryptsetup` opening the volume (crypttab's key field `none`,
`rd.luks.uuid` on GRUB's command line), `gentoo-kernel-bin` by
`installkernel[dracut,grub]`, binary packages from the 23.0 binhost.  So
`bs1-adopt` sets up family S (below, "Unlocking from the drive") with no
Gentoo code of its own.  The first Thinkpad's Gentoo (OpenRC, no LUKS,
2026-11-12) is the `gentoo` guest's shape; this one had never run on the
A100.  `testvm/realworld/gentoo-bootstrap.sh` installs it from the stick by
running the guest's own build script, `testvm/bootstrap/gentoo.sh`, with
`GENTOO_METAL=yes` (docs/design/gentoo.md, "Gentoo on the A100"): the stage3
from the drive, `linux-firmware` (r8169's `rtl_nic`, i915's), dbus and
avahi besides, and no key file anywhere: the volume asks for its passphrase
until adopt.

**The drive's `backshot1/gentoo/`** holds five files: the script, the
guest's build script beside it as `gentoo.sh`, and the systemd stage3 the
guest is built from with its signature and Gentoo's Release Engineering
key, which the script pins by SHA-256 and checks with `gpgv`.  Gentoo
prunes autobuilds after about two months; the three are in Chopin's
`/bkoscratch/rebuild-inputs/gentoo-systemd` (280,639,788, 525 and 10,155
bytes):

    8007e84c9190485a25f79f93d0c9438edbdc63d7b76d4462cb80ab9672af72ef  stage3-amd64-systemd-20261108T170107Z.tar.xz
    c77d8b28093f8bb05bb8ab9ce9cdf584828b5fe57511b16c5b433aff098edcb4  stage3-amd64-systemd-20261108T170107Z.tar.xz.asc
    af00969b4ed25c80615c023d6228721a02cf630383a4f959d3950a1815db333e  gentoo-release-key.gpg

With the drive mounted at `/mnt/bs1-backup` on the stick (`STICK` the
address `find-rescue` saved), from the Mac's checkout:

    ssh m@chopin.local 'tar -C /bkoscratch/rebuild-inputs/gentoo-systemd -cf - stage3-amd64-systemd-20261108T170107Z.tar.xz{,.asc} gentoo-release-key.gpg' |
      ssh backotter@STICK 'sudo mkdir -p /mnt/bs1-backup/backshot1/gentoo && sudo tar --no-same-owner -C /mnt/bs1-backup/backshot1/gentoo -xf -'
    COPYFILE_DISABLE=1 tar -cf - -C testvm/realworld gentoo-bootstrap.sh -C ../bootstrap gentoo.sh |
      ssh backotter@STICK 'sudo tar --no-same-owner -C /mnt/bs1-backup/backshot1/gentoo -xf - && cd /mnt/bs1-backup/backshot1/gentoo && sha256sum * && sync'

(`gentoo.sh` must be the same commit's as the script: the script refuses
one that doesn't know `GENTOO_METAL`.)  The keys are BackShot1's own
`backshot1/keys/` (`disk-passphrase`, `authorized_keys`, the fixed host
key).  Then on the stick, detached, since it takes a while (a source
build of systemd for `USE=cryptsetup`, and the binhost's packages over the
wired network: the tree, the binary packages and the few source builds'
distfiles are Gentoo's live ones, as the guest's are, since the binhost
follows the live tree):

    sudo env BACKUP_LABEL=bs1-a100 BACKUP_FSTYPE=ext4 \
        bash /mnt/bs1-backup/backshot1/gentoo/gentoo-bootstrap.sh --detach S7XMNF0Y787118 a100

It refuses a SERIAL that isn't exactly one whole disk, a USB disk, the
drive's or the stick's disk; a stick booted without UEFI or with Secure
Boot on (its GRUB is unsigned); a passphrase file that isn't 8 to 512
printable ASCII bytes with no newline; inputs whose SHA-256 or signature
don't match; and no DNS for `distfiles.gentoo.org`.  Everything it mounts
is under `/run/bko-gentoo/mnt` (a private tmpfs), never `/mnt`.  The
passphrase is read only by `cryptsetup --key-file` from the drive.  Wait
for `/run/bko-gentoo/exit` (a dropped SSH connection doesn't stop the
run): success is `0` and the last line of `/run/bko-gentoo/install.log`
`BKO-GENTOO-INSTALL-OK`; the log is also copied to
`backshot1/gentoo/install-DATE-exitRC.log` (before the exit file is
written: once it is there, the drive can come out).  One run at a time:
a second one is refused while the first holds `/run/bko-gentoo/lock`.  A
failed run can just be run again: every run starts from the wipe.  It
deletes NVRAM entries labelled `gentoo` or naming the wiped disk's old
partitions, and leaves `gentoo` first in BootOrder.  Those partitions'
GUIDs are kept in `backshot1/gentoo/old-partuuids` from before the wipe
until a run gets that far, so a run that wiped the disk and then failed
still leaves the earlier system's entries to the next run to delete.

**The person types the passphrase once**, at the first boot: systemd asks
`Please enter passphrase for disk cryptroot` on the screen, the passphrase
in `keys/disk-passphrase`, on the US layout (no keymap is set: on the
A100's French keyboard, type where the US keys would be).  Then `backshot1
wait-host`, `adopt` (family S: crypttab's key field the drive's key, a
dracut drop-in, the initramfs remade), reboot with the drive plugged in
and nothing typed, `unlock` (it must say `drive`), `preflight`, `phase1`
(it prints `RUN=NAME`) and `cycle NAME 1 --erase-serial S7XMNF0Y787118`.
Root's password is locked (`*`): the way in is SSH by key.

`testvm/realworld/gentoo-bootstrap-qemu.sh TEST_IMG INPUTS_DIR WORK_DIR`
rehearses all of it in QEMU: the drive (a fake XFS `mybig512`) staged over
SSH as above, the same command line with the rehearsal's serial, a watcher
for the passphrase in any process's command line or environment, the
teardown, then a typed boot (`bs1-adopt` twice), a boot with the drive and
nothing typed (`UNLOCK=drive`) and one without it (asked after the 30 s
wait).  PASS on Chopin 2026-11-27 (rescue image `20261126.d66770a`'s test
build): the install took 1105 s with 4 CPUs (gentoo.sh 1073 s, the
systemd build most of it; the tree of 2026-11-27, gentoo-kernel-bin
6.18.65), the typed boot answered SSH 41 s after power-on, the drive boot
20 s with nothing typed (`UNLOCK=drive`), the boot without the drive 71 s
(asked after the wait).  Again PASS after the review's fixes, the same
day on Chopin, with the new checks: a second `--detach` refused while
the first ran and the log left whole, a seeded `oldos` entry (its GUID
only in `old-partuuids`) deleted and the file dropped, no scratch left in
`/run/bko-gentoo` or `/tmp` (install 1162 s).  PASS a third time at
94a1522 on Cinqcent (placed by `pick-host`; the disk in `DISK_DIR` on
`/bkoscratch`, the rest under `cmp-run.sh --reserve 4 10`), 59 checks: the
install 1071 s (gentoo.sh 1038 s, tree 2026-11-26, gentoo-kernel-bin
6.18.65, nothing source-built outside the allowlist), the same 41 s, 20 s
and 71 s boots.  Then a whole BackShot1 round on that same rehearsed disk:
booted once with the drive to run `bs1-adopt --luks-off` (crypttab back
to `none`, the initramfs's too), then given to `bs1-qemu.py --luks-typed
--luks-monitor` as a GUEST_DIR (the disk, the rehearsal's client key as
`id_ed25519`, its passphrase as `luks-passphrase`, its `vars.fd` as
`uefi-vars.fd` with `--no-secure-boot` in `vm-run-options`, so the source
boots by the `gentoo` entry as the A100 will): run
`gentoo-2.18-20261127-200627`, 36 checks ok, the backup 4.3 GiB of 236,219
files, `bs1-verify` PASS (273,211 files compared, nothing unexpected),
the restored system booted from NVRAM and unlocked by the drive
(`UNLOCK=drive`), and asked without it.

On the A100, 2026-11-27: run `gentoo-2.18-20261127-203852` PASS, family S
(docs/design/gentoo-finish.md, which names it; its numbers were kept on
the Mac, not here).  Its backup is on mybig512, for the Gentoo row that
gentoo-finish.md's GF9 brings back into BackShot1All.

### OpenRC on btrfs (`--init openrc --layout btrfs`)

The same script installs the `gentoo` guest's system instead, with btrfs
in place of its LVM (docs/design/gentoo.md, "OpenRC on btrfs on the A100"):
UEFI, GPT, `p1` a 1 GiB ESP at `/efi` (GRUB in `EFI/gentoo`, the NVRAM
entry `gentoo` first in BootOrder, and `EFI/BOOT/BOOTX64.EFI`), `p2` 4 GiB
swap, `p3` the rest one btrfs whose subvolume `@` is `/` (`/boot` with the
kernels and dracut's initramfs in it) and `@home` is `/home`, both
`defaults,noatime` (no compression: Gentoo's handbook sets none, and
gentoo.sh's other layouts say `defaults,noatime`).  OpenRC, glibc,
profile `default/linux/amd64/23.0`, `gentoo-kernel-bin` by
`installkernel[dracut,grub]`; GRUB's linux line is `/@/boot/vmlinuz-K
... rootflags=subvol=@`.  No LUKS, no LVM: nothing is typed at boot,
`keys/disk-passphrase` isn't read, and adopt has no LUKS step to take.
sshd, dhcpcd, dbus and avahi-daemon are in OpenRC's default runlevel; no
getty on ttyS0 (the A100 has no serial port).

The drive's `backshot1/gentoo/` needs the OpenRC stage3 of the same date
beside the systemd one, from Chopin's `/bkoscratch/rebuild-inputs/gentoo`
(266,535,188 and 525 bytes; the key is the same file):

    fe50987651f7c116c2403571d4ba364b81c6dd9552c3a9a1d1380ba62f408b2c  stage3-amd64-openrc-20261108T170107Z.tar.xz
    6dfe4645fa1284c53b2bf2c3ccb921c73615e63a717a97cba30a02c4ca6799ab  stage3-amd64-openrc-20261108T170107Z.tar.xz.asc
    af00969b4ed25c80615c023d6228721a02cf630383a4f959d3950a1815db333e  gentoo-release-key.gpg

Staged as above, from the Mac's checkout:

    ssh m@chopin.local 'tar -C /bkoscratch/rebuild-inputs/gentoo -cf - stage3-amd64-openrc-20261108T170107Z.tar.xz{,.asc} gentoo-release-key.gpg' |
      ssh backotter@STICK 'sudo mkdir -p /mnt/bs1-backup/backshot1/gentoo && sudo tar --no-same-owner -C /mnt/bs1-backup/backshot1/gentoo -xf -'
    COPYFILE_DISABLE=1 tar -cf - -C testvm/realworld gentoo-bootstrap.sh -C ../bootstrap gentoo.sh |
      ssh backotter@STICK 'sudo tar --no-same-owner -C /mnt/bs1-backup/backshot1/gentoo -xf - && cd /mnt/bs1-backup/backshot1/gentoo && sha256sum * && sync'

Then on the stick:

    sudo env BACKUP_LABEL=bs1-a100 BACKUP_FSTYPE=ext4 \
        bash /mnt/bs1-backup/backshot1/gentoo/gentoo-bootstrap.sh --detach --init openrc --layout btrfs S7XMNF0Y787118 a100

Wait for `/run/bko-gentoo/exit` as above.  Then reboot (the `gentoo`
entry is first), `backshot1 wait-host`, `stage`, `adopt`, `preflight`,
`phase1` and `cycle NAME 1 --erase-serial S7XMNF0Y787118`: there is no
LUKS reboot to make.

`gentoo-bootstrap-qemu.sh --openrc TEST_IMG INPUTS_DIR WORK_DIR` rehearses
it: the same rescue part (a second `--detach` refused, the seeded `oldos`
entry deleted, nothing left mounted), fstab's and GRUB's btrfs lines and
both subvolumes, then one boot with the drive and nothing typed (OpenRC's
default runlevel with nothing crashed or failed; `/` on `@`, `/home` on
`@home`, swap on `p2`, `/efi` the ESP, `rootflags=subvol=@`, dracut's
`btrfs` module, the `gentoo` entry booted), adopt twice (nothing changed),
and a GUEST_DIR for `bs1-qemu.py` in `WORK_DIR/guest`.  PASS on Cinqcent
2026-12-01 (placed by `pick-host`; rescue image
`20261201.bf65165`'s test build; under `cmp-run.sh --reserve 1 10`, the disk
on `/bkoscratch`): the install 705 s with 4 CPUs (gentoo.sh 681 s; tree
2026-12-01, gentoo-kernel-bin 6.18.65; source builds only the allowlist's:
avahi, grub 2.16-r2, lvm2 (grub's `device-mapper` pulls it in; no lvm
service), installkernel, the kernel and `virtual/dist-kernel`,
linux-firmware), SSH 27 s after power-on, 39 checks.  Then `bs1-qemu.py`
on that GUEST_DIR (`holt-bin`'s bko-holt 0.2.6 at bf65165, `bko-bin`'s
rustic-bko rel16, under `cmp-run.sh --reserve 14 6`): run
`gentoo-2.18-20261201-094538`, 25 checks ok, the backup 4.2 GiB of 231,402
files, bko-holt's boot stage `dracut --force`, `grub-install
--efi-directory=/efi` and `grub-mkconfig`, the restored system booted by its
`gentoo` NVRAM entry, `bs1-verify` PASS (268,180 files compared, nothing
unexpected).  The systemd rehearsal (no `--openrc`) passed again the same
day on the same host, its 59 checks.

On the A100, 2026-12-01: installed in about 13 min from the stick
(BKO-GENTOO-INSTALL-OK 13:58), booted with nothing typed, adopt and
preflight ok; run `gentoo-2.18-20261201-140722` PASS hands-free (268,178
files compared, nothing unexpected; the round 5 min).  The run before it,
`gentoo-2.18-20261201-135939`, failed only on `root/bs1-phase1.log`, a log
the controller had the detached backup write into `/` while it was backed
up: keep such a log in `/run`.  `phase1 --detach` (GF3, above) now does
that.  Its backup is on mybig512, for GF9's other Gentoo row.

## Mageia: DrakX, msec and shorewall

Mageia 10 (docs/design/mageia.md) installs with DrakX: GPT, a 300 MiB ESP
at `/boot/EFI` (not `/boot/efi`; `/boot/efi` is a symlink to it), ext4 `/`,
swap, GRUB at `EFI/mageia/grubx64.efi` with its NVRAM entry `mageia` and no
`EFI/BOOT` fallback, its prefix by partition number (`(,gpt2)/boot/grub2`),
dracut's `/boot/initrd-K.img`.  Secure Boot must be off.  `bs1-adopt`
knows it by os-release (`ID=mageia`):

- **Packages by urpmi** (`pkg_install`'s 12th column, `urpmi_add`;
  efibootmgr by its own `mageia)` arm), never dnf (dnf5 is installed with
  no repos of its own).  First it wants an online medium: a DVD install
  made offline has only its `(Installer)` media, and adopt stops and says
  `urpmi.addmedia --distrib --mirrorlist '$MIRRORLIST'`.  A failed install
  is tried once more after `urpmi.update -a`.
- **Root's login:** msec (security level standard) appends `PermitRootLogin
  without-password` to the main `sshd_config` when no line there has a
  value it knows, and `prohibit-password` isn't one.  So on Mageia adopt
  writes msec's own value, `without-password`, at the top of the main file
  (above its `Include`, marked `# BackShot1`), which msec leaves alone and
  OpenSSH 10 still takes.
- **shorewall:** drakx-net turns it on with `net all DROP` and opens only
  the ports drakfirewall was given (`rules.drakx`).  When shorewall (or
  shorewall6) runs, adopt writes `/etc/shorewall/rules.backshot1`
  (`ACCEPT ZONE FW tcp 22` and `udp 5353`, for each zone of `interfaces`,
  the firewall zone read from `zones`), `INCLUDE`s it from `rules`, then
  `shorewall check` and `restart`, only when that changed anything.
  drakx-net rewrites `rules.drakx` but keeps every other line of `rules`,
  so the INCLUDE survives drakfirewall; adopt never touches `rules.drakx`.
- **Host name:** `hostnamectl`, and an old `/etc/sysconfig/network`
  `HOSTNAME=` line, if there is one, gets the same name.
- **LUKS:** Mageia's own dracut leaves systemd out of the initramfs
  (`omit_dracutmodules+=" network systemd "`), so a DrakX LUKS install is
  family A (attended).  `mageia-bootstrap.sh --luks` (below) puts systemd
  back with a dracut drop-in, and then it is family S: `bs1-luks` finds
  `/boot/initrd-K.img`, which `lk_current_image` now knows.

**The install, from the stick.**  `testvm/realworld/mageia-bootstrap.sh
[--luks] [--detach] SERIAL INPUTS_DIR KEYS_DIR HOSTNAME` lays out the disk
as DrakX does and installs with Mageia's own urpmi, run from the Live Xfce
ISO's root (`loopbacks/distrib.sqfs`, chrooted into under a tmpfs overlay):
`urpmi --urpmi-root` from Mageia's online media (GPG checks on), so the
stick needs its wired network.  Its header says all it does.  INPUTS_DIR
(on the drive, `backshot1/mageia/`) holds the ISO, which it pins by
SHA-512; urpmi's downloads are kept in `backshot1/mageia/urpmi-cache` for
a rerun, each run's log in `install-DATE-exitRC.log`.  The ISO and its
signed sum are in Chopin's `/bkoscratch/rebuild-inputs/mageia10`
(4,584,060,928 bytes), and on the Mac in `~/Downloads` (its signed
`.sha512.gpg` checked there 2026-12-01 with Mageia's release key, B210 76A0
CBE4 D93D 66A9 D08D 835E 41F4 EDCA 7A90):

    11ffc1b21ca684fbd0ab42b6da69aee92c1fff65f89f317d9202d7d0f590aabd2b48e65ae6551f0e8009261e8152b3d797b47db07bbe0e865b3af58a10ca24d1  Mageia-10-Live-Xfce-x86_64.iso

With the drive mounted at `/mnt/bs1-backup` on the stick (`STICK` the
address `find-rescue` saved), from the Mac's checkout:

    # or: cat ~/Downloads/Mageia-10-Live-Xfce-x86_64.iso | ssh backotter@STICK ... (the same sh -c "cat >...")
    ssh m@chopin.local 'cat /bkoscratch/rebuild-inputs/mageia10/Mageia-10-Live-Xfce-x86_64.iso' |
      ssh backotter@STICK 'sudo mkdir -p /mnt/bs1-backup/backshot1/mageia && sudo sh -c "cat >/mnt/bs1-backup/backshot1/mageia/Mageia-10-Live-Xfce-x86_64.iso"'
    ssh backotter@STICK 'sudo tee /mnt/bs1-backup/backshot1/mageia/mageia-bootstrap.sh >/dev/null' <testvm/realworld/mageia-bootstrap.sh

Then on the stick, detached:

    sudo bash /mnt/bs1-backup/backshot1/mageia/mageia-bootstrap.sh --luks --detach SERIAL \
      /mnt/bs1-backup/backshot1/mageia /mnt/bs1-backup/backshot1/keys a100

It refuses a SERIAL that isn't exactly one whole disk, a USB disk, the
stick's or the one INPUTS_DIR or KEYS_DIR is on; a stick booted without
UEFI or with Secure Boot on; an ISO that isn't the pinned one; a stick with
no wired interface or no DNS for the mirror; with `--luks`, a passphrase
file that isn't 8 to 512 printable ASCII bytes with no newline.
Everything it mounts is under `/run/bko-mageia/mnt` (a private tmpfs),
never `/mnt`.  The passphrase is read only by the stick's `cryptsetup
--key-file`, by its path on the drive.  Wait for `/run/bko-mageia/exit`:
`0`, and `BKO-MAGEIA-INSTALL-OK` last in `/run/bko-mageia/install.log`.
One run at a time (`/run/bko-mageia/lock`); a failed run can just be run
again, from the wipe.  It deletes NVRAM entries labelled `mageia` or
naming the wiped disk's old partitions (kept in
`backshot1/mageia/old-partuuids` until a run gets that far), and leaves
`mageia` first in BootOrder.

What it sets for adopt: the host name, root's `authorized_keys` (root's
password locked, `*`), the fixed host key, sshd and avahi-daemon enabled,
`# BackShot1` / `PermitRootLogin without-password` at the top of
`sshd_config`, shorewall as drakx-net writes it (each wired interface the
stick sees in `net`, `rules.drakx` opening 22/tcp and 5353/udp), DrakX's
`ifcfg-NAME` (DHCP) for those interfaces, the time zone UTC, the US
keymap.  With `--luks`: a 1 GiB plain ext4 `/boot`, `/` ext4 on LUKS2
(`crypt_root`, crypttab's key field `none`, `rd.luks.uuid` on GRUB's
line), the swap plain, and `/etc/dracut.conf.d/99-bko-mageia-systemd.conf`
(systemd and crypt in the initramfs).  **The person types the passphrase
once**, at the first boot (systemd's `Please enter passphrase for disk`,
US layout); then `backshot1 wait-host`, `adopt` (family S), reboot with
`mybig512` and nothing typed, `unlock` (it must say `drive`), and the run.

`testvm/realworld/mageia-bootstrap-qemu.sh [--luks] TEST_IMG INPUTS_DIR
WORK_DIR` rehearses it in QEMU: the drive (a fake XFS `mybig512`) staged
over SSH as above, the same command line with the rehearsal's serial
(`BKOMGATEST`) and host name, a seeded stale NVRAM entry, the teardown,
then the disk from NVRAM: plain, one boot with `bs1-adopt` twice; `--luks`,
a typed boot with adopt twice, a boot with the drive and nothing typed
(`UNLOCK=drive`) and one without it.  urpmi's downloads are kept between
rehearsals in `URPMI_CACHE`.  Rehearsed 2026-12-01, both PASS (plain on
Chopin, `--luks` on Cinqcent; an install takes about 4 min with urpmi's
cache, 13 without).  On the A100, plain mode hasn't been run (its install
was by hand: below), and `--luks` passed on
2026-12-26 (below).  At its first boot the screen fills with i915 WARNING
traces around the passphrase prompt, then nothing much happens for about two
minutes: neither is a panic; type the passphrase and wait
(docs/design/mageia.md, "What F21 found").  The rehearsals added
`ssh-keygen -A` to the install (sshd-keygen's instances race at the first
boot) and crypttab to the initrd by `install_items` (Mageia's dracut isn't
host-only; without it `/` opens as `luks-UUID`).  The rehearsal's typer
stops once the console shows crypt_root open, since later rounds land in
lightdm's greeter, which logs them.

`bs1-qemu.py --nic-slot2` on the `mageia10` guest: PASS 2026-12-01 on Cage
(`--reserve 12 6`), and a plain reboot of the restored guest after it
changed nothing unexpected.  `--nic-slot2` puts the card where vm-run has it
(`enp0s2`): the guest's shorewall names its card, and as `enp0s4` it is in no
zone and SSH is refused.  bs1-manifest knows Mageia's boot churn (a baseline
with `etc/mageia-release`): `etc/issue`, `etc/issue.net`,
`harddrake2/kernel` and `harddrake2/xorg`, and msec's
`etc/security/msec/perms.conf` and `security.conf` (seen on the A100 only),
written again with the same bytes, `harddrake2/previous_hw` with other
bytes.

**On the A100:** PASS 2026-12-01 (`mageia-10-20261201-102000`, 184,092
files, 0 unexpected), on the re-verify after the msec rule (0a4c39b4).  The
user installed it by hand from the Live Xfce ISO (draklive-install: ext4
`/` and `/home`, swap, no LUKS).  The drive's `bs1-adopt` was older than
Mageia's arms, so shorewall blocked SSH and mDNS until the new one was run
at the console: stage the drive's scripts from main first.  Its
plain reboot is confirmed by the run's records; Secure Boot has stayed off.

With `--luks` (family S): PASS 2026-12-26 (`mageia-10-20261226-202611`,
99,748 files, 0 unexpected, the drive's key at every boot after adopt, and a
plain reboot after the verify).

## PCLinuxOS: mkinitrd and grub2, from the stick

PCLinuxOS 2026.11 (docs/design/pclinuxos.md) has sysvinit with chkconfig,
Red Hat's mkinitrd (nash) and GRUB 2 in `/boot/grub2` with no shim; its ESP
is at `/boot/EFI`.  Secure Boot must be off.  Its installer
(mylive-install) is a GUI, so `pclinuxos-bootstrap.sh` replays it from the
stick, by the same `testvm/pclinuxos/install.sh` as the test guests:

    sudo bash /mnt/bs1-backup/backshot1/pclinuxos/pclinuxos-bootstrap.sh --detach SERIAL \
        /mnt/bs1-backup/backshot1/pclinuxos/pclinuxos64-kde-2026.11.iso \
        /mnt/bs1-backup/backshot1/keys a100

It fetches nothing.  The drive needs, in `backshot1/pclinuxos/`, the script,
`install.sh`, the ISO (4.0 GiB) and `rpms/` with the pinned openssh-server
RPM (the ISO has no sshd); both are in `/bkoscratch/rebuild-inputs/pclinuxos`
on Chopin and Cinqcent, pinned by SHA-256 in the script.  With the drive
mounted at `/mnt/bs1-backup` on the stick (`STICK` the address `find-rescue`
saved), from the Mac's checkout:

    D=/mnt/bs1-backup/backshot1/pclinuxos I=/bkoscratch/rebuild-inputs/pclinuxos
    ssh backotter@STICK "sudo mkdir -p $D/rpms"
    for f in pclinuxos64-kde-2026.11.iso openssh-server-9.8p1-2pclos2024.x86_64.rpm; do
      case $f in *.rpm) t=rpms/$f ;; *) t=$f ;; esac
      ssh m@chopin.local "cat $I/$f" | ssh backotter@STICK "sudo sh -c 'cat >$D/$t'"
    done
    ssh backotter@STICK "sudo tee $D/pclinuxos-bootstrap.sh >/dev/null" <testvm/realworld/pclinuxos-bootstrap.sh
    ssh backotter@STICK "sudo tee $D/install.sh >/dev/null" <testvm/pclinuxos/install.sh

Wait for `/run/bko-pclinuxos/exit`: `0`, and `BKO-PCLINUXOS-INSTALL-OK` last
in `/run/bko-pclinuxos/install.log` (also kept beside the ISO as
`install-DATE-exitRC.log`).  Under 3 minutes in QEMU.  It refuses a SERIAL that
isn't exactly one whole disk, a USB disk, the stick's or the one the ISO or
the keys are on; a stick booted without UEFI or with Secure Boot on; an ISO
or RPM that isn't the pinned one.  It runs in a mount namespace of its own,
one run at a time (`/run/bko-pclinuxos/lock`); a failed run can just be run
again, from the wipe (until a run has gone as far as the firmware's entries,
`old-partuuids` beside the ISO keeps the GUIDs of the partitions wiped).  To
stop one, `sudo kill $(cat /run/bko-pclinuxos/pid)`: it ends install.sh and
cleans up, and only then says 143 in `exit`.

It erases the disk, lays it out as the installer's Automated mode does (a
300 MB ESP, 1 GB swap, ext4 `/` of 30 GB and, from 100 GB, ext4 `/home` on
the rest; no LUKS: the installer offers none), keeps os-prober off for its
own `grub2-mkconfig` runs, deletes firmware entries for the old partitions,
and checks the NVRAM entry (`pclinuxos`, first in BootOrder, its loader on
this disk's ESP; there is no `EFI/BOOT` fallback), each initrd's root
device, `nvme` and `nvme-core` (built into the kernel), `grub.cfg` and the
host key.  On top of the installer's: the host name, sshd, root by key only
(`*` in shadow), the fixed host key in place of the image's own SSH host
keys (one set, from 2012 and 2016, for every PCLinuxOS there is), `tester`
with a random password in `/root/tester-password`.  Runlevel 5 and SDDM stay
on; nobody logs in during the cycle.

What `bs1-adopt` and the rest know of it (`ID=pclinuxos`):

- **Packages by dnf,** with Fedora's names; an install has them all but
  openssh-server, which the bootstrap put there.
- **Services by chkconfig** (`sysv_enable`), only where the runlevel has no
  start link yet: chkconfig moves other links of a service that is on
  already, and reads `S-1avahi-daemon` as off.
- **The host name** also in `/etc/sysconfig/network`.
- **mDNS, firewall, sleep:** nothing to do.  nsswitch.conf has
  `mdns4_minimal`, ufw is inactive, and with no logind and nobody logged in
  nothing suspends (PowerDevil runs only in a session; upowerd acts only on
  a battery).  Don't log in to the desktop during a run: PowerDevil would
  then run, and nothing of BackShot1's holds it off.
- **The boot is finished** when no process has `/etc/rc.d/rc` as an argument
  (`system_settled`'s `rc.d-finished`); rc.local's lock says only that
  rc.local has started.
- **Boot churn** (`PCLINUXOS_REMADE`, `PCLINUXOS_EXPECTED` in bs1-manifest, a
  baseline with `etc/pclinuxos-release`): `etc/issue`, `issue.net`,
  `boot/config`, `.autofsck` and the greeter's `.cache/dconf/user` written
  again with the same bytes; `etc/adjtime`, `.dbus/session-bus/*` and
  `/var/run`, which is a directory on `/`, with others; `/var/run`'s own
  directories are held (`pclos_run_ok`).

`testvm/realworld/pclinuxos-bootstrap-qemu.sh TEST_IMG INPUTS_DIR WORK_DIR`
rehearses it in QEMU: a blank 120 GiB NVMe, the drive (a fake XFS `mybig512`)
staged over SSH as above, the same command line with the rehearsal's serial
and host name, the disk alone from its NVRAM entry, once more with the drive
and `bs1-adopt` twice, then `bs1-to-stick`.  `WORK_DIR/guest` is then a
GUEST_DIR for `bs1-qemu.py`.  Rehearsed 2026-12-03, PASS on Chopin
(`--reserve 23 9`), with 30 idle minutes at the greeter; `bs1-qemu.py` on the
`pclinuxos` guest on Cinqcent and Cage (peak 17 GiB), and on the rehearsal's
own disk, all PASS with 0 unexpected.  Not yet run on the A100.

On the A100, with `install.log` ending in `BKO-PCLINUXOS-INSTALL-OK`: reboot
the stick (`pclinuxos` is first in BootOrder), then from the Mac `backshot1
wait-host`, `backshot1 stage TOOLS_DIR` (the drive's own scripts are older
than PCLinuxOS's arms, and its bko-holt must be 04bedc01 or later),
`backshot1 adopt`, and a reboot (by SSH), before the run.

## BigLinux: Timeshift's snapshots and systemd-swap

BigLinux (Manjaro stable underneath; docs/design/biglinux.md) installs with
Calamares's defaults: btrfs `@` and `@home` with `compress-force=zstd`,
GRUB at `EFI/BigLinux` and the fallback loader, a busybox mkinitcpio, and
no swap partition: systemd-swap makes a top-level `@swapfile` at
`/swapfile`.  Timeshift keeps btrfs snapshots at the top of the file
system (`timeshift-btrfs/snapshots`), outside every mount, so they are not
in the backup: the restore leaves them out with a note, and Timeshift's
hourly check takes a new one afterwards.  `bs1-manifest`'s `EXPECTED` has
`swapfile/*`, systemd-swap's files, written anew at every boot.  `bs1-adopt`
needs nothing new (BigLinux has sshd and avahi), and the run is unattended.
Rehearsed 2026-11-14 with `bs1-qemu.py --virtio` on `biglinux`, PASS on
Chopin and Cinqcent.  The Thinkpad run isn't done yet: its install and
staging steps are in docs/design/biglinux.md ("What BL6's rehearsals
found", "For the real run on the Thinkpad").

## Solus: clr-boot-manager's ESP at /boot, out of fstab

Solus 4.9 (docs/design/solus.md) boots shim and systemd-boot under
non-standard names in `EFI/com.solus-project`, all of them, with the
kernels and initrds, put on the ESP by clr-boot-manager.  The ESP is
`/boot` itself and isn't in fstab: clr-boot-manager mounts it only while it
updates, and `bko-holt dump` refuses while it isn't mounted.  So
`bs1-backup` (the preflight and phase 1) and `verify` first run
`clr-boot-manager mount-boot`, the step a Solus user takes, and stop if
`/boot` isn't then on the internal disk.  The restore makes only the NVRAM
entry ("Solus Linux Bootloader"): no bootctl, no clr-boot-manager, no
initramfs.  So `verify` holds the whole ESP to the baseline's bytes
(`bs1-manifest`'s `SOLUS_KEPT`, as HoltTest1's judge.py does), all but
`loader/random-seed`, which systemd-boot refreshes at every boot: it only has
to be there, a regular file (`SOLUS_PRESENT`).  It fails if
the baseline lacks the ESP's loaders, a kernel, an initrd or an entry.  The
package list is eopkg's database, `/var/lib/eopkg/package/NAME-VER-REL`.
It goes on the A100 from Solus's own GUI installer (ext4 or F2FS, no LUKS:
`bs1-luks` has no arm for Solus's prebuilt initrd, which nothing on the
machine rebuilds).
`bs1-adopt` installs `openssh-server` and `avahi` with `eopkg it` (after
`eopkg ur` and a whole-system `eopkg up` if that fails: Solus takes no
partial update), and first writes `/etc/systemd/system-preset/50-backshot1.preset`
enabling sshd and avahi-daemon, since Solus's presets end with `disable *`
and usysconf applies them again after every eopkg transaction.  Plumbed
2026-11-15.  The first Thinkpad run (solus-4.9-20261117-202222, F2FS root)
restored and booted, and its verify failed three checks, all the harness's:
- Solus 4.9 ships without diffutils, so `verify`'s swap and package checks
  had no `cmp`: they compare with `same_as` (Python) now, and `bs1-adopt`
  installs `diffutils` when `cmp` is missing.
- `eopkg up` leaves `/var/lib/qol-assist/trigger`, and
  qol-assist-migration.service ran `qol-assist migrate` at the restored
  system's first boot (`usermod`, `groupmod`), changing `etc/group`,
  `etc/gshadow` and their `-` backups: `bs1-adopt` now runs the migration
  itself after its last eopkg transaction and removes the trigger, and
  `bs1-manifest` expects those four files changed, and the trigger gone,
  when the baseline lists the trigger (`QOL_EXPECTED`).
- The baseline had no `loader/random-seed`, and the restored boot wrote
  one: a `SOLUS_PRESENT` path added as a regular file is expected; one
  missing after, or not a regular file, still fails.

With those fixes the same restore's re-verify passed on 2026-11-17
(341,494 files compared, none unexpected), unattended, no LUKS.

The `bs1-qemu.py --virtio` rehearsal on `solus49` hasn't been done.  Its
firmware has no Secure Boot (OVMF_CODE_4M), so `solus49`'s `--mok` isn't
used there: the restored ESP's boot under Secure Boot is HoltTest1's check
(S5).

## ABRoot: Vanilla OS's two roots

Vanilla OS 3 (docs/design/vanillaos.md) keeps two btrfs roots on LVM thin
volumes (`vos-a`, `vos-b`), both roots' kernels in an `init` LV, and a static
master `grub.cfg` on `/boot` whose literal `set default=N` picks the root.
`/` is the present root, read-only, with an overlay on `/etc` whose upper is
in `/var/lib/abroot/etc/LABEL`; the other root and the `init` LV are mounted
by nothing.  BackShot1 knows it by `/usr/share/abroot/abroot.json`
(`is_abroot` in bs1-common).  Plumbed on 2026-11-15 (V11).  **Thinkpad
BackShot1 PASS 2026-11-17** (run vanilla-3.0-20261117-132713: LUKS `/var`,
attended; 563,666 files; 0 unexpected).  That run's fixes: verify drops its
tree before `abroot status` (a second mount of `/` makes abroot report no
present root), counts a boot's `vso upgrade` that found no updates as quiet,
and expects `/var/vlogs`, first-setup's command list and abroot's empty
package lists.  No `bs1-qemu.py` rehearsal on `vanilla3` yet.

- **The tree is the layout's six paths** (`storage.backup_sources`): `/`
  (a bind of the present root, so its raw `/etc`, the image's), `/boot`,
  `/boot/efi`, `/var`, and `/boot/init` and `/part-future`, which phase 1
  mounts read-only under `/run/bs1-ro` as their mount hints say (`ro,noload`
  for the ext4 `init` LV, `ro,rescue=nologreplay` for the btrfs root: no
  journal replayed) and binds in; `drop_tree` unmounts them.  The coverage
  check counts those two as mounted.
- **Preflight refuses** (and so does phase 1, `bs1-abroot preflight`) when an
  ABRoot operation is running (`/run/abroot/operation.lock`), when the
  master grub.cfg boots another root than the running one (an upgrade waits
  for a reboot, or the other entry was picked by hand: reboot into the
  default first), when the layout isn't the two-root thin one `bko-holt
  load` restores, or when a root or the `init` LV is missing from
  `backup_sources`.  Phase 1 and `verify` hold `vanilla-updates.timer` (vso
  upgrade, then `abroot upgrade` into the other root) for their boot, as
  ostree's updaters; disable it for the whole run (`systemctl disable --now
  vanilla-updates.timer`) and turn it back on once `verify` has passed.
  Phase 1 fails if the master grub.cfg, `grub.cfg.future` or the lock moved
  while it ran.
- **The baseline gains `abroot.txt`** (`bs1-abroot record`): the present
  and other root, the master grub.cfg's default and entries, each root's
  filesystem UUID, LV and ABImage digest, its `abroot.cfg`'s kernel, initrd
  and `root=`, each file in `init/LABEL/` by sha256, the master grub.cfg
  and `grub.cfg.future` by sha256, abroot.json (merged, and each root's
  own), the kargs, each root's hostname and `/etc/bko-root` (the test
  guest's mark, if any), and the command line.
- **What verify adds:** the manifest maps only the present root's upper to
  `/etc` (so a boot's `/etc` changes there are judged as anywhere else, and
  mount-sys's rewrite of its `fstab` must keep the content); the other
  root, its upper and work dir, and the `init` LV get no exceptions; the
  master grub.cfg, `grub.cfg.future`, `EFI/vanilla` and `EFI/BOOT` must
  come back byte for byte (`ABROOT_KEPT`: load regenerates nothing on
  ABRoot), though grubenv may change; `/home`, `/root` and `/mnt`, links
  into `/var`, are judged by those names.  Then every line of `abroot.txt`
  against the baseline's, and `bs1-abroot boot-check`: this boot is the
  default root, `abroot status` calls it present, its kernel and `root=` are
  its `abroot.cfg`'s, its hostname, mark and `/abimage.abr` are its own, `/`
  is btrfs read-only and `/etc` its overlay.
- **The other root boots too.**  After `verify` passes, pick the master
  grub.cfg's other entry ("Previous State (A)" after an upgrade into B) in
  GRUB's menu at the laptop's console, then `backshot1 check-boot NAME`:
  `bs1-abroot boot-check` against that root's record (`BOOT: other`).
  Then reboot: GRUB starts the default again, and `check-boot` must say
  `BOOT: default`.  `bs1-qemu.py` does both on a guest, the entry typed on
  GRUB's serial menu by `testvm/vanilla/console-keys.py`.  A fresh install's
  other root is empty until its first `abroot upgrade`: then there's no other
  root to boot (`bs1-qemu.py` skips it).  `backshot1 cycle` refuses an
  ABRoot run, as an ostree one: that visit needs the console.

What an A100 run still lacks (not built):

- **An unattended install.**  Vanilla OS installs from its live ISO's GUI
  (vanilla-installer handing a recipe to Albius); there's no
  `vanilla-bootstrap.sh` like PikaOS's or neon's.  `testvm/make-vanilla.sh`
  and `testvm/vanilla/install.sh` run Albius unattended in QEMU only (a
  systemd unit given to the live system as an SMBIOS credential, the
  installer's own recipe for `/dev/vda`); an A100 version would run
  Albius against the disk with the serial (`/dev/nvme0n1` in the recipe),
  add the controller's key and the fixed host key, enable `ssh.service`, and
  then run `abroot upgrade --force` and reboot once, so both roots are filled
  (V1: the fresh install leaves B empty).  By hand in the GUI, then
  `abroot upgrade` and a reboot, works too.
- **bs1-adopt on the other root.**  It needs nothing installed on Vanilla
  (sshd, avahi-daemon, Python and efibootmgr are in the image; there's no
  `apt-get`, so a missing tool would stop it, to be layered with `abroot pkg
  add` and `abroot pkg apply` and a reboot).  What it writes in `/etc` lands
  in the present root's upper only, so the other root keeps its own
  hostname and host key: as with ostree's rollback, the controller refuses
  its host key, and `check-boot` for it is from the console, or after
  bs1-adopt run once more in that root's boot.  `/root` is on `/var`, so the
  controller's key is in both.
- **LUKS `/var`** (the installer's encryption option): `abroot unlock-var`
  asks through Plymouth from the init wrapper, not the initramfs, so none of
  bs1-luks's unlock-from-drive families applies (its crypttab line finds
  the volume already open), and the hook is in the read-only root image.
  bs1-adopt records it as family A, attended (2026-11-17, Thinkpad:
  adopt and preflight PASS, `UNLOCK=attended`); no `vanilla3-luks` guest.

## SteamOS 3: two slots on GPT partlabels, from the stick

SteamOS 3 (docs/design/steamos.md) has eight partitions, named and fixed:
`esp`, `efi-A`/`efi-B`, `rootfs-A`/`rootfs-B` (btrfs, read-only images),
`var-A`/`var-B` and `home`.  The booted slot S is at `/`, `/var` and `/efi`;
the ESP at `/esp` and S's efi at `/efi` are automounts that let go after a
minute idle; home's offload (`/home/.steamos/offload/X`) is bound at `/X`
(`/var/log`, `/root`, ...).  `/etc` is an overlay whose upper is
`var/lib/overlays/etc/upper` in S's var.  steamcl on the ESP picks the slot
from the boot records `SteamOS/conf/A.conf` and `B.conf`.  BackShot1 knows it
by os-release's `ID=steamos` and `/` on a partition named `rootfs-A` or
`rootfs-B` (`is_steamos` in bs1-common).  Plumbed on 2026-12-08 (S9).  The
rehearsal, `steamos-bootstrap-qemu.sh`, passes on Chopin and Cinqcent, last
on 2026-12-14 with the final code (runs r15 and c6).  **On hardware it
PASSes**: x13, 2026-12-15, run `steamos-3.9.8-20261215-064141` (3.8.14 in A,
3.9.8 in B; its repository on Bigfoot's REST server): plan, phase2, verify
and both slots' boots (docs/design/steamos.md, "What S10 found").  bs1-all's
row for it is that run's library row, `lib-steamos-x13`.

**Installing it (Decision 9).**  With Secure Boot off in the firmware
(steamcl isn't signed) and the testbed on its stick, `backshot1 bootstrap`
puts `testvm/realworld/steamos-bootstrap.sh` and Valve's system image (the
script pins its SHA-256) into the drive's `backshot1/bootstrap/bs-steamos/`
and runs the script there (rows.json had it as the row `bs-steamos` until
the library row took its place).  For x13, whose
`INTERNAL_SERIAL` is 214532A60C34, this ERASES the internal disk:

    backshot1 --on x13 bootstrap bs-steamos steamos-bootstrap.sh --erase-serial 214532A60C34 \
        --input chopin:/bkoscratch/rebuild-inputs/steamos3/steamdeck-oobe-system-image-20260707.10-3.8.14.img.zst \
        --ok BKO-STEAMOS-INSTALL-OK --limit 90 -- --keys {KEYS} {SERIAL} {HOST}

The drive needs `backshot1/keys/` first: with no system staged from yet,
"Putting a bootstrap on the drive", above.  On a testbed whose network may drop
under a long copy (x13's USB adapter did, on the stick, during the 3.3 GB
image), copy the image onto the drive's `backshot1/bootstrap/bs-steamos/`
beforehand, from the system the testbed runs: `bootstrap` skips an input
whose sha256 is already the same there.  By hand on the stick it is
`steamos-bootstrap.sh --detach [--inputs DIR] [--keys DIR] SERIAL HOSTNAME`,
the image beside the script and the keys in `../keys` unless those say
otherwise.

It refuses a serial that isn't exactly one internal disk (or is the drive's
or the stick's), a stick not booted by UEFI or with Secure Boot on, and an
image whose SHA-256 differs.  It wipes the disk's old signatures, writes the
image onto the disk by its `/dev/disk/by-id` name, moves the backup GPT to
the disk's end (`sgdisk -e`, so home grows at the first boot), and seeds
var-A's `/etc` upper offline: sshd on, root by key (`sshd_config.d/50-bko.conf`
and `/etc/ssh/bko_authorized_keys/root` from the keys' `authorized_keys`:
root's home is an offload bind made at the first boot), the fixed host key,
the hostname, the image user's password if `keys/deck-password-hash` is there
(`openssl passwd -6`), the two files below, the keep file
`atomic-update.conf.d/bko.conf` (so the seed survives updates) and
`/etc/bko-slot` `a`.  Then A.conf's
`boot-requested-at`, so the first boot is A, and steamcl's NVRAM entry
(`efibootmgr -c -d DISK -p 1 -L SteamOS -l '\EFI\steamos\steamcl.efi'`,
first in BootOrder, after deleting entries labelled SteamOS or naming the
old partitions).  The log is `bootstrap-bs-steamos.log` in the controller's
state directory and `bs-steamos.log` beside the script on the drive (with
`--detach`, `/run/bko-steamos/install.log`, copied beside the image as
`install-DATE-exitRC.log`); the last line is `BKO-STEAMOS-INSTALL-OK`.  The
system image's rootfs-B has no filesystem: no backup before the first update.

Two of the seed's files are for a testbed with Steam on it; `adopt` writes
them too, and both are on the keep list:

- **It never sleeps**: `sleep.conf.d/90-backshot1.conf`, as on every testbed,
  and the same text as `zz-backshot1.conf`.  3.9's own
  `steamos-suspend-then-hibernate.conf` allows hibernation, sorts after
  `90-`, and the last file wins.
- **SteamOS's automounter keeps off the drive**: `udev/rules.d/98-backshot1.rules`.
  udev's `99-steamos-automount.rules` (3.9: `99-holo-automount.rules`) runs
  `fsck.ext4 -y` on every ext4 on an `sd*` disk at boot, mounts it under
  `/run/media`, and makes its root mode 777 if the user can't write there:
  x13's drive is one.  Ours takes `ID_FS_USAGE` away from partitions labelled
  `bs1-*`, which both rules then pass over.

**Then, in this order.**  No person is planned: SSH is on from the first boot,
and nothing has to be typed or clicked on the screen.

1. `backshot1 reboot`, then `backshot1 wait-host` (the first boot grows home
   and is slow: `BS1_WAIT_HOST=900`).  The screen shows Game Mode's
   first-time setup (the OOBE); leave it there.  No Steam login: that is the
   user's call.
2. **One update into B**, over SSH as root, **in one session that stays open
   until the update has ended**: the update is detached from it by
   `systemd-run` (it outlives a dropped connection that way), and the polling
   runs inside it, never as new logins.  ADDRESS is what `backshot1 --on x13
   find-host` prints as `HOST=`:

       K=~/.ssh/backshot1
       ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
           -o UserKnownHostsFile=$K/known_hosts -o BatchMode=yes \
           -o ServerAliveInterval=30 -o ServerAliveCountMax=20 root@ADDRESS bash -s <<"EOF"
       mountpoint /run/user/0 && systemctl is-active user@0.service || exit 1
       cat >/run/bko-update.sh <<"EOS"
       u=$(command -v holo-update || command -v steamos-update)
       "$u" </dev/null >/run/bko-update.log 2>&1
       echo $? >/run/bko-update.exit
       EOS
       rm -f /run/bko-update.exit
       systemd-run --quiet --collect --unit=bko-update /bin/sh /run/bko-update.sh </dev/null || exit 1
       for i in $(seq 180); do
           [ ! -e /run/bko-update.exit ] || break
           sleep 20
           tail -c 400 /run/bko-update.log | tr "\r" "\n" | grep -a % | tail -n 1
       done
       echo "update: exit $(cat /run/bko-update.exit || echo none after an hour)"
       ls /run/steamos-atomupd/reboot_for_update
       EOF

   Why one session: with no other root session open, each root login mounts
   `/run/user/0` and the logout unmounts it.  rauc's post-install has `/run`
   bound in a temporary chroot, and a login just as it unmounts that puts the
   new mount in there: `umount: /tmp/tmp.X/run: target is busy`, and the
   update fails (the rehearsal's r14 on Chopin, 2026-12-14, which polled by a
   new login every 20 s).  So no `backshot1` step and no other root login on
   the testbed meanwhile either.  If the session drops, don't log in again
   until an hour after the start, when the update has ended; then read
   `/run/bko-update.exit` in one login.  `steamos-bootstrap-qemu.sh` holds a
   root session over its update for the same reason.

   **On a flaky network, instead of the held session** (x13, 2026-12-15):
   x13's USB network adapter went silent under the update's long download,
   with no kernel message, and the update failed (a casync GET error).  What
   passed: `loginctl enable-linger root` first, so that `/run/user/0` stays
   mounted and a new root login neither mounts nor unmounts it (no race, so
   the polling may log in anew each time and a dropped session costs
   nothing); a watchdog on the testbed that resets the adapter's USB device
   when the gateway stops answering; the update tried up to 4 times; and
   `loginctl disable-linger root` once it has ended.  It passed on its first
   try there, with no reset needed.  Use it as an option where the network
   is unreliable; the held session above is the default.

   An hour at most; it downloads 1-2 GB.
   It must say 0, and `/run/steamos-atomupd/reboot_for_update` must be there.
   The setup on the screen may have started an update of its own:
   `atomupd-manager get-update-status` says `in-progress`, or `successful`
   once it is written; then wait for that one instead.
3. `backshot1 restart`: B comes up on 3.9.x with its own rootfs fsid and its
   own GRUB.  Then `echo b >/etc/bko-slot` in B (an update gives the new slot
   a fresh upper, without the mark; the mark is never on the keep list), and
   `backshot1 stage TOOLS_DIR`.
4. **`adopt`, after the update, not before**: an update keeps only the keep
   list's `/etc` files, so bs1-adopt adds its own (its sshd drop-in, avahi's
   links, firewalld's zones, the sleep drop-ins, the udev rule) to
   `bko.conf`.  It installs nothing: on an image system (`image_system`) a
   missing tool stops it with its Arch name.  A's upper keeps only the seed,
   which is enough for SSH on the other-slot boots.
5. **The run** as on any system.  The drive mounts at `/mnt/bs1-backup`, which
   is `/var/mnt/bs1-backup` (`/mnt` is a link to `var/mnt` on SteamOS), on
   the running slot's var and out of the tree.  **No Steam login in Game Mode
   during a run**: the client could start an update of its own.  That it runs
   at all is fine: each start of it starts atomupd, which the preflight and
   phase 1 stop and mask when no update is under way (below).  After a
   preflight, then, the machine can't update until it has rebooted.

- **The tree is the layout's eight paths** (`storage.backup_sources`): `/`
  (S's rootfs, raw: its image's `/etc`), `/efi`, `/esp`, `/home` and `/var` as
  mounted, and the other slot O's rootfs, var and efi at `/var/mnt`,
  `/var/mnt/var` and `/var/mnt/efi`, which phase 1 mounts read-only under
  `/run/bs1-ro` as their mount hints say (`/dev/disk/by-partlabel/LABEL`,
  `bko-holt ro-mount` for the btrfs and ext4) and binds in.  `/efi` and
  `/esp` are looked at right before each coverage check, so the automounts
  are mounted then.  Each of the tree's binds is made private before
  anything goes under it (`make_tree`). Otherwise the bind at
  `/run/bs1-src/var/mnt` would propagate to the live `/var/mnt` and hide the
  drive, which is mounted at `/mnt/bs1-backup` = `/var/mnt/bs1-backup` here
  (S9's fourth rehearsal).
- **Preflight refuses** (`bs1-steamos preflight`, in phase 1 too) a layout
  without all eight partitions, a rootfs without a filesystem or both with one
  fsid, an update written and waiting for its reboot
  (`/run/steamos-atomupd/reboot_for_update`) or the shutdown's `/etc` sync
  (`holo-booted-slot-sync-trigger`), steamcl choosing another slot than the
  running one next, a factory reset requested, dm-verity partitions or roothashes, dirlock, a writable rootfs
  (`holo-readonly status` not enabled), and a `backup_sources` without the
  eight paths or a hint.
- **An update under way stops it** (`bs1-steamos busy`, in the preflight and
  phase 1): `rauc.service` not inactive, either update mark, or atomupd's own
  status (`atomupd-manager get-update-status`, its D-Bus `UpdateStatus`,
  asked only while the daemon runs) anything but `idle`: `in-progress` from
  an update's first moment, before rauc runs; `paused`; `successful` until
  the reboot; `failed` and `cancelled`, as the other slot may then be half
  written.  atomupd merely active isn't one.  With none under way, the
  preflight, phase 1 and `verify` stop `atomupd.service` and `rauc.service`
  and mask them for their boot (`systemctl mask --runtime`: in `/run`,
  nothing written to `/etc`), and the first two ask again after it.  Phase 1 fails if the running or chosen slot, the boot
  records' choosing keys or the update marks moved while it ran
  (`bs1-steamos state`, before and after).
- **The baseline gains `slots.txt`** (`bs1-steamos record`): S and O, the slot
  steamcl picks next, `holo-bootconf this-image` and `selected-image`, the
  eight partitions' PARTUUIDs, UUIDs, types and labels, each slot's build
  (its `manifest.json`), its rootfs's `ro`, its `/etc/bko-slot`, its
  partsets and GRUB by sha256, steamcl on the ESP by sha256, the boot
  records' lines and the command line; also `steamos-findmnt.txt` and home's
  casefold (`+F`) directories.
- **What verify adds:** the manifest compares both rootfs with no exception
  (only btrfs's compression property may differ), matches S's upper as
  `/etc` and home's offload as the paths it is bound at, gives O's var only
  its own boot's churn, holds each slot's GRUB and partsets and steamcl (its
  fallback copy, version and flag files) byte for byte without regard to
  case, and lets the boot records change only in their per-boot keys.
  `~/.steampath` and `~/.steampid`, two links steam.sh makes again at every
  start of the client, may have a new mtime, but the same target, owner and
  mode.  So may the booted slot's upper copy of
  `/etc/NetworkManager/conf.d/99-valve-wifi-backend.conf`, which
  `steamos-wifi-set-backend` writes again at every boot with a Wi-Fi device
  (x13, 2026-12-15), with the same bytes, size, owner, mode and flags; its
  twin under `upper/previous/` and the other slot's copy get no exception.
  Then `slots.txt` again against the baseline's, and `bs1-steamos boot-check`:
  the default slot booted, `this-image`, its PARTUUID, build and mark, `/`
  read-only, `holo-boot` (3.8: `steamos-boot`) marked the boot good and
  `boot-attempts` is 0, the command line, GRUB, partsets and steamcl as
  recorded.  Then steamcl's NVRAM entry on the ESP, and load's log in home's
  offload.  Each slot's `/etc` upper root carries a made-up
  `bko.overlay-origin` attribute in the manifest (what its
  `trusted.overlay.origin` names: `lower`, `lower-null`, `unknown` (no
  inode overlayfs would find on that lower, as the kernel's lookup has it:
  a value `ovl_check_fb_len` refuses or takes as "origin unknown", another
  CPU's, a UUID other than the lower's, zeros included since SteamOS's two
  filesystems rule out `uuid=off`, a handle that decodes to nothing, or
  one that decodes to an inode of another type than the upper's, which
  `ovl_check_origin_fh` takes as ESTALE; bytes past the value's own `len`
  ignored; harmless for an entry, not for an upper root, whose bytes the
  mount checks with the inodes index on: no rule accepts a root becoming
  `unknown`), `other` (another inode, or it can't be told), `none`), and so
  does each entry below an upper root that has an origin (against the
  lower file at its own path, or its `trusted.overlay.redirect`'s; the
  names of one upper inode marked alike; nothing on another filesystem
  mounted below the upper).  The UUID is read from the lower root alone,
  and no entry or lower file is ever opened (a copied-up link would be
  followed on the host, a named pipe would block).  load rewrites those
  origins, which may change only between two `lower` or two `lower-null`.
  The baseline's manifest is given the dump's `layout.json` (bs1-backup,
  SteamOS only): an entry marked `lower` or `lower-null` that the dump
  never saw (not paired in `slots[].etc_origins` with this path, lower
  path and value, and not in `slots[].etc_origins_seen_unpaired`) and
  whose upper inode's ctime is at or after the dump's walk started
  (`slots[].etc_origins_walk_started`: copied up, or anew, after the dump
  read the upper, before the backup) is marked `lower-unpaired` or
  `lower-null-unpaired`.  One the dump saw and didn't pair while the
  manifest says it names its lower file is a disagreement with the dump's
  pairing and stays `lower`; so does one it never saw that is older than
  the walk (there to be seen: a walk error or bug missed it), and every
  entry of a slot whose dump lacks either list (an older dump), saw no
  entry at all, counted walk errors (`etc_origins_walk_errors` not 0) or
  lacks the count or the walk time; so an empty or broken pairing FAILs
  (`lower -> unknown`).  bs1-backup stops (`bs1-steamos preflight`) when
  the dump has a slot's `etc_handle` but no `etc_origins` (a walk or
  pairing that failed: the message names what to look at; a var without
  the upper is an empty walk, not this), when it read a slot's rootfs but
  has no `etc_handle` for it and the var isn't without an upper (load would
  leave that upper's origin), or when a slot's walk counted errors.
  load has no proof to rewrite it, so it comes back
  byte for byte, and `verify` accepts it only when, as restored, it names
  no inode (`lower-unpaired -> unknown`, likewise from `other`, a value
  that didn't name its own lower file on the source); naming another inode
  (`-> other`) is a FAIL, and so is a paired `lower` that load left as it
  was, whatever it names now.  `bs1-manifest --compare` counts the kept
  ones on a `SteamOS:` line.  Why not accept `lower -> unknown` for every
  entry: a load that stopped rewriting would then pass; why not FAIL every
  unpaired one: the race with a live copy-up would make the rehearsal
  flaky, though such a value is harmless to the kernel and its bytes are
  the source's.  A baseline recorded before these marks (the upper roots':
  2026-12-09; the copied-up entries' and `unknown`, `lower-unpaired`: from
  the commits that added them, the same day) lacks them, so `verify` FAILs
  on those rows (`bko.overlay-origin: ... -> ...`): record the baseline
  again.
- **The other slot boots too** (Decision 7).  After `verify` passes,
  `backshot1 reboot-other` (the host's own `holo-reboot --reboot-other`; as
  `restart` does, it lets the drive go first, waits for the next boot and
  fails if the boot id never changed), then `backshot1
  check-boot NAME`: `BOOT: other`.  The flag is sticky, so the way back is a
  second `backshot1 reboot-other`, then `check-boot` again: `BOOT: default`.
  `bs1-qemu.py` does both on a guest.  `backshot1 cycle` works as for any
  system without LUKS once the first run has passed.

`testvm/realworld/steamos-bootstrap-qemu.sh TEST_IMG SYSTEM_IMAGE TOOLS_DIR
WORK_DIR` rehearses all of it in QEMU: the bootstrap (`--detach`, plus
`--desktop-session`, since Game Mode's screen is black under QEMU; a testbed
gets no `--desktop-session`) onto a blank NVMe with the A100's serial, the first boot into A, the update into B,
then `bs1-qemu.py` on that disk (adopt, the run, both other-slot boots).
It needs Valve's update servers (~1-2 GB).  It passed on both hosts, Chopin
and Cinqcent, again on 2026-12-14 with the final code (r15, c6).

## GNOME OS (a systemd-sysupdate image): raw /usr slots and a TPM-sealed root

GNOME OS 51 (docs/design/gnome-os.md) is an image system: `/usr` is erofs
on dm-verity in A/B GPT slots (`gnomeos_usr_V` and its verity hash
partition `gnomeos_usr_v_V`), written whole by systemd-sysupdate; `/` is
btrfs (in LUKS2 when encrypted), its `/etc` the confext overlay's upper; the
ESP (shim, systemd-boot, the UKIs `EFI/Linux/gnomeos_V.efi`) is a gpt-auto
automount at `/boot`.  BackShot1 knows it by os-release's `IMAGE_VERSION`
and transfers in `/usr/lib/sysupdate.d` (`is_sysupdate` in bs1-common; KDE
Linux later).  Built 2026-12-09 (GN10):

- **bs1-adopt** installs nothing (`image_system`: "GNOME OS"), and skips
  mDNS if the image has no avahi (51 has it).
- **The drive's key** is the install's recovery key, `keys/disk-passphrase`
  (printf '%s', no newline): the key checks and the restore use it.  No
  family writes anything (the initrd is in the signed UKI, and there is no
  crypttab): a root whose LUKS2 header has a `systemd-tpm2` token is
  recorded own (`NAME:UUID:tpm2`), and each boot must prove it: its
  `systemd-cryptsetup@NAME` journal says "TPM2 token unlocks volume"
  (`unlock_how T`), else the run is attended (`UNLOCK=attended`).  With
  no record (bs1-adopt's `luks-unlock` missing, as on x13 2026-12-18), the
  same journal line still makes the volume own on a sysupdate image
  (`is_sysupdate`), and the mode own when every volume has it.  On any other
  system a volume with no record is typed, as before, whatever its journal
  says: dump keeps a LUKS2 header by default only for GNOME OS's root and
  Ubuntu Core's, so elsewhere the restore's new header has no token and the
  restored system's first boot asks (`backshot1 cycle` refuses it).
- **Phase 1** refuses while an update waits for its reboot, a slot is half
  written, a newer UKI waits for its first good boot, a one-shot entry is
  set, or systemd-sysupdate or fwupd is at work (`bs1-sysupdate preflight`,
  `busy`); stops and masks `systemd-sysupdate-{update,reboot}`,
  `systemd-sysupdated`, `systemd-sysupdate@` and `fwupd` for the boot
  (--runtime); dumps the kept LUKS2 header to a private directory in `/run`
  and copies it beside the layout, where load reads it (`keep_headers`, as on
  deepin below); records `baseline/sysupdate.txt` (slots, raw
  partitions' SHA-256, UKIs, boot entry variables, command line); after the
  manifest, stages the four raw partitions on the drive with `bko-holt
  rawpart-stage` (each checked against the dump), binds them read-only at
  `/.bko-holt/rawpart` in the tree for the backup, and takes them away
  again; fails if a slot label, UKI or boot entry variable moved.
- **bs1-verify** holds the same units, compares the files with
  bs1-manifest's sysupdate rules (shim, systemd-boot, the UKIs by their
  names without a boot counter, Secure Boot's keys and the extension
  images byte for byte), each raw partition by PARTUUID, label, type, size
  and SHA-256 against the backup's dump, this boot against the baseline
  (`bs1-sysupdate boot-check`), and the TPM2 unlock.  `bs1-verify --boot`
  checks the other slot, booted by `bootctl set-oneshot gnomeos_V.efi` and
  a reboot, then the default again.
- `bs1-qemu.py` rehearses it on `gnomeos51` and `gnomeos51-tpm`: Secure
  Boot on the guest's own store and an swtpm on a copy of its TPM state,
  as vm-run's options give them; the recovery key from the guest's
  `recovery-key`.

### Installing GNOME OS from the stick (gnomeos-bootstrap.sh)

`../gnomeos-bootstrap.sh` installs GNOME OS 51.1 hands-free: upstream's raw
pre-install from the stick (stage 1, which ERASES the disk), then, once the
first boot answers SSH, stage 2 on the installed system.  It writes the real
recovery key to the drive's `keys/disk-passphrase`.  Its header and
docs/design/gnome-os.md ("GN11 bootstrap") say what each stage does;
`gnomeos-bootstrap-qemu.sh` rehearses both (PASS, 2026-12-18).  Secure Boot
must be off.  For x13, on the controller, the bootstrap's files from this
branch and the driver (`backshot1`, `x13.conf`) from main.  The bootstrap
inputs go onto the drive from the booted stick, as "Putting a bootstrap on
the drive" does it on main:

    K=~/.ssh/backshot1 B=/mnt/bs1-backup/backshot1 G=~/git/backotter-os-gnomeos/testvm
    backshot1/backshot1 --on x13 find-rescue                # RESCUE=ADDRESS
    rescue() { ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
        -o UserKnownHostsFile=$K/known_hosts backotter@ADDRESS "$@"; }
    put() { rescue "sudo sh -c 'umask 077; cat >$B/$2'" <"$1"; }
    rescue "lsblk -dno NAME,SERIAL,TRAN"                    # 214532A60C34, nvme
    rescue "sudo sh -c 'mkdir -p /mnt/bs1-backup; findmnt /mnt/bs1-backup || mount -t ext4 LABEL=bs1-x13 /mnt/bs1-backup; mkdir -p $B/gnomeos/repart.raw.d; mkdir -p -m 700 $B/keys'"
    put $G/realworld/gnomeos-bootstrap.sh gnomeos/gnomeos-bootstrap.sh
    for f in $G/gnomeos/repart.raw.d/*.conf; do put $f gnomeos/repart.raw.d/${f##*/}; done
    put ~/backotter-work/gnomeos-iso/gnome_os_51.1-x86_64.iso gnomeos/gnome_os_51.1-x86_64.iso
    put $K/id_ed25519.pub keys/authorized_keys
    put $K/ssh_host_ed25519_key keys/ssh_host_ed25519_key
    put $K/ssh_host_ed25519_key.pub keys/ssh_host_ed25519_key.pub
    # stage 1: ERASES x13's NVMe
    rescue "sudo bash $B/gnomeos/gnomeos-bootstrap.sh 214532A60C34 $B/gnomeos/gnome_os_51.1-x86_64.iso $B/keys x13"
    rescue "sudo umount /mnt/bs1-backup; sudo systemctl reboot"
    BS1_WAIT_HOST=900 backshot1/backshot1 --on x13 wait-host   # or find-host: HOST=ADDRESS
    # stage 2, as root on GNOME OS (the same fixed host key)
    ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad -o UserKnownHostsFile=$K/known_hosts root@ADDRESS \
        "mkdir -p /mnt/bs1-backup && mount LABEL=bs1-x13 /mnt/bs1-backup && bash $B/gnomeos/gnomeos-bootstrap.sh --stage2 $B/keys x13; r=\$?; umount /mnt/bs1-backup; exit \$r"
    backshot1/backshot1 --on x13 reboot && backshot1/backshot1 --on x13 wait-host

The boot after stage 2 must open the root with no one typing ("TPM2 token
unlocks volume" in its journal).  Then come `stage` and `adopt` as for any
testbed.  The stick's log is `/var/log/bko-gnomeos-bootstrap.log`, stage 2's
is `/var/log/bko-gnomeos-stage2.log` on GNOME OS.  The ISO copy is 3.7 GB.
If x13's network drops during it (SteamOS's note), copy it onto the drive
another way first; stage 1 checks its SHA-256 either way.

Stage 2 sets the drive's earlier `keys/disk-passphrase` aside as
`disk-passphrase.before-gnomeos-DATE` (whatever the drive had, such as the
usual BackShot passphrase).  The next bootstrap of another system on x13
reads `keys/disk-passphrase` as its new passphrase: put the set-aside file
back first, or that install gets GNOME OS's recovery key instead of the
usual one.  If stage 2 says
`/run/bko-gnomeos-stage2 is KEPT`, the new recovery key is only there (a
tmpfs): copy it onto the drive as it says before anything reboots.
## deepin 25: its immutable system

docs/design/deepin.md.  `/run/ostree-booted` is there, but it is no ostree
system as Bazzite is (`is_deepin` in bs1-common, tested first): `/` (Roota)
and `/persistent` (_dde_data) are plain ext4, and `/usr`, `/etc` and `/opt`
are overlays of layers in the two.  The tree is `/`, `/persistent`, `/boot`
and `/boot/efi`, never the overlays.  In QEMU, backup, erase, restore, boot and
verify pass, typed and unlocked by the drive (c4 and c5, 2026-12-14); on x13
too, unlocked by the drive (run `deepin-25-20261214-140342`).

- **Deepin's cleanup job first.**  `deepin-immutable-cleanup.timer` fires 5
  min after the kernel starts (the time at the passphrase prompt counts),
  clears a merge's leftovers away and can make a new deployment.  The
  preflight, phase 1 and verify each wait for it to end (`deepin_settle`, 25
  min at most), so start none of them in a hurry.  Deepin masks it itself in
  the boot that makes the first backup deployment, the first after the
  install: they stop there and ask for a reboot.
- **Then held for the boot** (`--runtime`, phase 1 and verify): that job,
  lastore's daemon, jobs and transient timers, apt's and the app store's
  timers and dpkg's database backup.
- **Preflight refuses** (`bs1-deepin preflight`, in phase 1 too): the
  immutable mode off or the writable mode on; a merge, a clean-up or a
  rollback's `/var` that waits for a reboot; dde-daemon's search for GRUB's
  screen mode not over (below); a new deployment not booted yet,
  or the rollback entry booted; deepin-immutable-ctl, apt, dpkg or a lastore
  job at work; a deployment that lacks its base or checkout, or the booted
  one a layer (a rollback deployment never booted lacks its own, always); a
  kernel or initrd grub.cfg names that isn't there; a dump without
  `boot.deepin` or a LUKS2 header.
- **The LUKS2 header is kept** (`dump --keep-luks-header all
  --luks-header-dir /run/bs1-hdr.X`, then copied beside the layout, mode
  0600, each copy checked by size and SHA-256; dump writes none below a
  directory others can change, and the first run's backup drive had a 0777
  root): the volume key, the key slot and deepin's
  `usec-full-crypt` token come back.  It holds the source's key slots, as
  the run directory's `repo-password` opens its backup: the drive stays with
  the testbeds.
- **The baseline gains** `deepin.txt` (`bs1-deepin record`: the deployments,
  their bases and layers, each kernel and initrd of both GRUB entries,
  grub.cfg, the UUIDs, key slots and tokens with no salt or digest, hard
  links) and `deepin-fsck.txt` (`ostree fsck` of `/ostree/repo`,
  `/persistent/ostree/repo` and `/boot/immutable/repo`, about 70 s; phase 1
  stops if one fails).  It fails if a deployment, a kernel or grub.cfg moved
  during the backup.
- **lastore's apt token** (`/etc/apt/apt.conf.d/99lastore-token.conf`) is in
  no record: the manifest lists the file with neither hash nor size, and
  nothing here reads it.  The backup itself has it, as it has all of /etc.
- **GRUB's screen mode.**  When the desktop finds a better mode than GRUB
  used (a new install, another screen or graphics card), dde-daemon's Grub2
  service writes `/etc/default/grub.d/11_dde.cfg` with
  `DEEPIN_GFXMODE_DETECT=1` and a list of modes, and grub.cfg with them and
  the fallback theme.  The login after the next boot ends the search: those
  two files, `boot/grub/themes` and `themes.bak` are written again.  A backup
  taken in between restores exactly, and then the restored system's first
  login changes them (QEMU run c3: `set gfxmode=LIST` became `1920x1440`, the
  theme `deepin-fallback` became `deepin`, nothing else).  So the preflight
  asks for that reboot and login first, and verify has no exception for
  grub.cfg or the themes.  `bs1-qemu.py` gives a `deepin*` guest the
  virtio-vga card it was installed on, which starts no search.
- **The power mode.**  deepin-power-control writes one of
  `/etc/tlp.d/30_deepin-power-control_{balance,saving,performance,lowbat}.conf`
  and removes the others: balance at the login, saving after some 5 min of an
  idle desktop, the rest by the user's choice or a low battery.  The
  comparison lets those four change, in the top `/etc` layer only, to a
  whiteout (with another mode's file there), to bytes the baseline has for
  that file, or to the bytes the tool makes for that mode.  It makes them of
  `/usr/share/deepin-power-control` (`configs/*.conf` and the `rules/*.yaml`
  that fit the machine and its power source) and nothing else, so bs1-manifest
  works them out from those files as it lists the tree, and compare uses them
  only while those files are the baseline's.  So the desktop may be in use or
  idle, on the mains or on battery, at the backup and at the verify.  Should a
  later version's files not be understood, compare.txt says so ("not worked
  out"), and then a mode the baseline has no file of fails.
- **The file manager's index of file names**
  (`~/.local/share/deepin/dde-file-manager/filename-index`) replaces its file
  `segments_N` by one with a higher number each time it is written.  The
  comparison lets `segments_N` be gone only with such a later one there.  Any
  other file gone from the index fails.
- **Hard links** are counted between regular files only, in `deepin.txt` as
  in the manifest.  The repositories link symlinks into the checkouts too,
  and rustic-bko restores those as separate symlinks, an accepted limit
  (docs/design/bazzite.md).
- **diff.txt's "M" lines** are the whiteouts (character devices 0:0) and a
  FIFO: rustic's diff has no content to compare for a special file and marks
  each one, equal or not, so bs1-restore doesn't count them.  bs1-manifest
  compares their type, owner, mode, time and device number.
- **bs1-verify** compares the files with bs1-manifest's deepin rules (the
  default deployment's layers as /etc, /usr and /opt; everything else, the
  rollback deployment, the checkouts, /boot but grubenv and the ESP among
  it, with no exception; link counts under the three repositories and the
  layers), the record (`bs1-deepin compare`), the three repositories, and
  this boot (`bs1-deepin boot-check`).
- **The rollback entry**, last, by a person at the laptop, after `verify`
  (that boot writes the rollback deployment's own /var layer):
  1. In GRUB pick "Rollback to Deepin 25 Community (DATE)" and type the
     passphrase and Enter, once.  Its own initrd asks, with the drive in too.
  2. In place of the login screen deepin asks "Are you sure you want to roll
     back to DATE ...?".  **Press nothing and click nothing there.**  Confirm
     has the focus, so one Enter (a passphrase typed a second time, say)
     makes the rollback the default and reboots, some 11 s later.  There is
     no time limit: the question waits and never answers itself.
  3. `backshot1 check-boot NAME` from the controller, at once.  It first stops
     and masks lastore's daemon for this boot (`--runtime`, in /run), after
     which Confirm can change nothing, and doesn't wait for the cleanup job.
     Before that it reads the system state and the failed units, and then
     names each failed unit: one that failed before (a FAIL if it isn't in
     the baseline), or one the visit made fail itself by stopping it.  Run c7
     said "system state: degraded" right after the stop, and named nothing:
     whether lastore-daemon was the unit is for the next run to show.
     It checks that the checkout, base, kernel and initrd of this boot are
     the baseline's, and that the default is unchanged.  The rollback
     deployment is from before `adopt`, so it may lack the fixed host key, or
     sshd: then Ctrl+Alt+F2, log in, mount the drive and run `sudo bash
     /PATH/TO/DRIVE/backshot1/bs1-verify --boot RUN`.
  4. Reboot by SSH, the text console or the power button, not by "Cancel and
     Reboot", which needs that daemon.  GRUB starts the default again;
     `check-boot NAME` must say `BOOT: default: PASS`.

  If it was confirmed all the same, `check-boot` says `BOOT: confirmed` and
  compares nothing: the two deployments have changed places, by deepin's
  doing and not the restore's, and only another restore brings the backup's
  order back.  (Where the visit was the deployment's first boot, the
  manifest comparison expects what it added to its own layers.)
- **`bs1-qemu.py` confirms one rollback**, as its last step, on overlays of
  the disks, so that nothing before it is touched: the question must wait a
  minute unanswered, then Enter is pressed, and the next boot must have the
  rollback as the default, with status.list and grub.cfg in agreement
  (`bs1-deepin confirmed-check`) and no new failed unit.  It stops typing the
  passphrase once the guest's sshd answers: in c4 its next round, 50 s after
  power-on, was the Enter that confirmed the rollback.
- **Unlocked by the drive**, as any initramfs-tools system (family D, shown
  in QEMU run c5): bs1-unlock-key takes the place of deepin's own keyscript
  (`usec-askpass`, which reads no key file), and deepin's `update-initramfs`
  wrapper remakes the initrd.  A reboot after `adopt` uses it.  The rollback
  entry has an initrd of its own, which keeps asking.  So once a rollback is
  confirmed, expect every boot to ask: the new default is from before
  `adopt`, its crypttab and initrd too (in c5 it never answered with nothing
  typed; its screen wasn't seen).  Run `bs1-adopt` again there, and reboot.
  To stay attended:

      sudo BS1_DEEPIN_UNLOCK=no sh /PATH/TO/DRIVE/backshot1/bs1-adopt

  on the laptop, at each adopt, since one without it (`backshot1 adopt` too)
  turns the drive's unlock on.  Someone then types the passphrase at each
  boot, and `cycle` refuses the run.  `bs1-adopt --luks-off` puts deepin's
  keyscript back.

## KDE Linux: image files, an /etc layer per version, family U

KDE Linux (docs/design/kde-linux.md, K10) is a sysupdate image too, with
no slots: the btrfs top level at `/system` holds an erofs image file per
version (`kde-linux_V.erofs`), each version's `/etc` layer
(`etc.mstack.v/etc_V.mstack`) and `@system`, the running `/`; the ESP
(systemd-boot, a UKI per version) is gpt-auto's automount at `/boot`.
`is_kdelinux` (bs1-common) knows it by `ID=kde-linux` and its
`50-root-x86-64-erofs.transfer`; everything of GNOME OS's above holds but
the raw partitions, and:

- **bs1-adopt** installs nothing (`image_system`: "KDE Linux").  Its `/etc`
  changes (host name, sshd, the fixed host key, the LUKS record) land in the
  booted version's layer only; an update copies it.  Adopt before the
  update, or boot each version and adopt there too: adopt names the other
  versions whose layer lacks the fixed host key.
- **Updates held:** besides sysupdate's units, the delta proxy
  `kde-linux-sysupdated` (.socket and .service: stopped, masked --runtime;
  in `UPDATERS`).  KDE Linux has no update timer; leave Discover alone.
- **Phase 1** also refuses what dump refuses for KDE Linux and a half
  version (image without UKI or the other way round), and warns of a
  hand-set `LoaderEntryDefault`.  `baseline/sysupdate.txt` has a
  `kdeimage` line per version, `subvol PATH ro=` per subvolume and the
  `quota` mode instead of slot and raw lines.
- **bs1-manifest** maps the tree as HoltTest1's judge.py does
  (`kdelinux_path`: the booted layer's `rw/data` is `etc/`, `@system/X` is
  `X`, UKIs without their counter; `judge.py` is staged beside it) and holds
  judge.py's `KDELINUX_KEPT` to the baseline's bytes: the image files, the
  other versions' layers, `@system/etc`, systemd-boot, `loader.conf`, the
  addons and the UKIs.
- **bs1-verify** checks each version's image line, every subvolume with its
  read-only flag (snapper's snapshots may come or go) and the quota mode
  (`bs1-sysupdate kdelinux-check`); boot-check wants `/usr` to be the
  version's image file.  `bs1-verify --boot` takes the older version by
  `bootctl set-oneshot kde-linux_V.efi`, as GNOME OS's other slot.
- **Unlocking from the drive (family U):** bs1-luks writes the global addon
  `/boot/loader/addons/bs1-luks.addon.efi` (`ukify build` with the addon
  stub; Secure Boot off) with `root=/dev/mapper/root rd.luks.name=UUID=root
  rd.luks.key=UUID=PATH:LABEL=LABEL rd.luks.options=UUID=keyfile-timeout=30s`
  (the name form).  The mapping has to be `root`: kde-linux-mount-generator
  mounts the top level from `/dev/gpt-auto-root`, and the image's udev
  rules (90-image-dissect.rules) link that only to a crypt mapping named
  `root`; `root=` keeps gpt-auto from opening the root by a unit of its
  own.  `BS1_LUKS_U_FORM=uuid` (family B's `rd.luks.uuid=UUID`, the
  mapping `luks-UUID`) would leave the top level unmounted, and is kept for
  the unit tests only.  `unlock_how U` fails a boot whose journal names
  two cryptsetup units (`two-units`), and wants the drive's key device as
  family S.  The rehearsal checks it; else the run is attended.
  `bs1-adopt --luks-off` removes the addon.  A first boot that nobody types
  at: `kdelinux-bootstrap.sh --unlock-from LABEL` leaves a one-off addon with
  the same command line, `bs1-firstboot.addon.efi`; bs1-adopt removes it once
  its own is on the ESP (family U, or own), `--luks-off` too, and family A
  keeps it, saying so (without it every boot would ask).  With `BS1_LUKS=no`
  it stays, named.  If the ESP isn't mounted at `/boot`, the file can't be
  seen: own and `--luks-off` stop there, changing nothing.

## Nitrux: NX Overlayroot and NUTS

docs/design/nitrux.md.  `/` is an overlay (source `overlayroot`) whose lower,
the real root (XFS on LUKS), is mounted read-only at `/media/root-ro`, and
whose upper is a tmpfs: what this boot changes under `/` is gone at the next
one.  bs1-adopt writes its own changes through into the real root
(`overlayroot_persist`).  `is_overlayroot` in bs1-common tells it, for every
step:

- **The tree** is the layout's: the real root at `/` from `/media/root-ro`,
  the ESP, `/home` and `/var/lib`; never the merged `/` nor the upper.  The
  root-on-disk checks (preflight, verify) ask for `/media/root-ro`.  The
  baseline's `fstab` is the real root's (the running one is overlayroot's
  rewrite), and `overlayroot.txt` records the kernel line's `overlayroot=`
  and the real root's filesystem, which verify wants again.
- **NUTS** has no service or timer to hold: only a person starts an update.
  The preflight, phase 1 and verify stop while it is at work (its agent,
  an `overlayroot-chroot`, `xfsdump`, its lock with `nuts-helper` alive) or
  while an update it installed waits for its reboot (`nuts_busy`); a stale
  lock and a real root left read/write are warnings.  Phase 1 fails if NUTS
  ran during the backup (`nuts-before.txt`, `nuts-after.txt`).  Don't start
  an update on the testbed during a run.
- **Unlocking** is attended (family A): GRUB asks for the root's
  passphrase, since `/boot` is inside it.
- **verify** looks for the restore's log at
  `/media/root-ro/var/log/bko-holt`; the restored boot's upper starts empty,
  and nothing compares it.
- **OpenRC, not systemd**: PID 1 is OpenRC's, and `/usr/bin/systemctl` is a
  Python stand-in (docker-systemctl-replacement), whose `is-system-running`
  says `offline`.  Every step takes systemd for there only when it is PID 1
  (`is_systemd_booted` in bs1-common, by `pid1_name`, as `--detach` asks),
  so "the boot finished" and "no unit fails" are n/a, as on any init they
  can't judge.  A baseline from before this whose `failed-units-by.txt`
  says `systemd` is n/a too, and the log line says why.
- **No package database**: the installer's undebianize removed dpkg's, and
  `dpkg-query` is a script of Nitrux's that prints a refusal banner whose
  art changes each run.  `package_list` says so and records `nitrux
  VERSION_ID` (os-release, or the real root's) instead.  A baseline from
  before this whose `packages.txt` holds that banner ("is not supported on
  the host system") makes "the package list is unchanged" n/a; any other
  difference still fails.

## Raw volumes: Nobara's nobara_reserve

Nobara 44's installer makes `nobara_reserve`, a read-only LV with no file
system (docs/design/nobara.md, G7).  `bko-holt dump` takes such an LV as a
raw volume, its bytes rather than its files: a backup source of fstype
`raw`, from null, at `/.bko-holt/raw/VG/LV.img`, which load looks for in
the snapshot it restores (its plan lists `/.bko-holt` there, sizes too)
before it erases anything, and writes back to the LV (`bko-holt
raw-write`, from the archiver's `dump`, checked against `LV.img.sha256`
beside it).  Nothing mounts it, so BackShot1 streams it into the
repository (bs1-common's `rawvol_*`):

- **The preflight** lets these sources through `unhinted_check` and says
  what phase 1 will stream; it stops on an active LV whose size isn't the
  dump's, and says which LVs aren't active (phase 1 activates them with
  `lvchange -ay -K` for the stream and deactivates them after).
- **Room.**  Nothing of an LV goes on the drive.  With the repository on
  the drive, the preflight's and phase 1's room check counts each LV once
  at its full size, as if none of it compressed (the A100's reserve holds
  old LUKS ciphertext), for the repository's growth; phase 1 checks again
  before each LV streams.  With a network repository it counts nothing
  for them ("Network repository", below).
- **Phase 1**, before the baseline's manifest, makes `/.bko-holt/raw` in
  the running root (mode 700, unless it is there already).  The restore
  brings that directory back without what is under it, so the manifest
  records it and needs no rule of its own.  After the manifest and the
  repository's `init`, it streams each LV straight into the repository,
  read once, unless the LV is open or held (`dmsetup info`'s open count,
  a holder in `/sys/block/dm-N/holders`: mounted, a VM's disk, a dm-crypt
  on it), which stops it with why, its bytes being liable to change under
  the read: `RAWVOL_TEE_PY` reads the LV, hashes and counts what it
  passes on to `rustic-bko backup - --stdin-filename
  /mnt/bs1-src/.bko-holt/raw/VG/LV.img`, a snapshot of its own.  The
  stream must be the dump's size; its SHA-256 goes to
  `baseline/rawvol.txt` and to `RUN/rawvol-stage/VG/LV.img.sha256`, a
  stage on the drive that holds those checksums alone, gets the mount
  point's owner, mode, xattrs and times and is bound read-only at
  `.bko-holt/raw` in the tree.  After the tree's backup it merges the
  tree's snapshot and the LVs' into one (`rustic-bko merge --delete`, as
  `bko-stick-backup` merges its ESP copies': a directory both have keeps
  the tree's node).  It merges only if no snapshot's summary has an
  `error_count` or `items_incomplete` that isn't 0 (the merged snapshot's
  summary is new, and would hide them), and keeps them all as they were in
  `baseline/snapshots-premerge.json`.  Then it checks with `ls --json --long --recursive
  latest:/mnt/bs1-src/.bko-holt`, as load's plan does, that the one
  snapshot holds each image at its LV's size with its `.sha256`.  So load
  and bs1-restore find everything where they did when the images were
  staged copies (until 2026-12-13); bko-holt is unchanged.  The merged
  snapshot's paths are `/mnt/bs1-src` and each image's.  The stage, any
  LV it activated and the mount point it made go away after the backup;
  the `EXIT` trap does the same on every failure.
- **bs1-restore** reads each restored LV (in the rescue system, after
  load's restore stage) and holds its size and SHA-256 to
  `baseline/rawvol.txt` (`restores/STAMP/rawvol.txt`); one that differs
  stops it.  Only then are the diff's removals under `.bko-holt/raw` (each
  group's directory, image and `.sha256`) not counted as differences.

Raw partitions (GNOME OS's /usr slots, "GNOME OS" above) are small and
still staged on the drive, then backed up: they count twice in the room
check with the repository on the drive.  Other systems have no raw
volumes, and nothing changes for them.

## FreeBSD: the a100-bsd lane

FreeBSD 15.2 (the default since 2026-12-19; 15.1 by `--release 15.1`) on
the A100, by UEFI, with its own rescue stick, its own UFS drive and
`--on a100-bsd` (`a100-bsd.conf`).  Design, decisions and every dated
result: docs/design/freebsd-bs1.md.  On the A100, each with 0 unexpected
differences, 15.1 on 2026-12-17:

| layout | unlock | result | files compared | round |
|---|---|---|---|---|
| `zfs` (F8) | none | PASS, `cycle` | 51,988 | 6 min |
| `ufs` (F9) | none | PASS, `cycle` | 51,982 | 6 min |
| `zfs-geli` (F10) | attended, 3 typed | PASS, step by step | 51,993 | (waits) |
| `zfs-bootpool-geli` (F11) | drive (family F), the cycle untyped | PASS, `cycle` | 52,000 | 6 min |

and 15.2 on 2026-12-19 (`tools-20261218b-152`, the 15.1-based stick):

| layout | unlock | result | files compared | run |
|---|---|---|---|---|
| `zfs-geli` | attended | PASS, step by step | 52,846 | `freebsd-15.2-20261219-054003` |
| `zfs` | none | PASS, `cycle` | 52,842 | `freebsd-15.2-20261219-062804` |
| `ufs` | none | PASS, `cycle` | 52,837 | `freebsd-15.2-20261219-065200` |
| `zfs-bootpool-geli` | drive (family F), typed once at the install's first boot | PASS, `cycle` | 52,854 | `freebsd-15.2-20261219-083232` |

**Hardware.**  The FreeBSD stick (`STICK_SERIAL` 20240418000000 for these runs; from
2026-12-27 to 2027-01-02 a 58 GB PNY, 07188A90D1861099, now g3's Linux stick;
none since: "Testbeds" above; keyed: `backotter@` by key, root by `mdo`) and the lane drive, a 128 GB PNY USB
2.0 stick (`LANE_SERIAL` 0719940DA82A3D44), GPT + UFS2 labelled `BS1BSD`,
in one of the A100's own ports: the card reader it replaced, behind the
USB2 hub, gave CRC errors.  The PNY takes no SYNCHRONIZE CACHE, so
`release-drive` before it is pulled, always.  The Linux stick is out, and
no other disk may be in (D3's guard refuses).  The first boot of the stick
is by F12; to-stick makes the later ones.

**Environment.**  The stick and the installed system share one MAC and one
address, and `a100.local` doesn't resolve on the stick (nor before adopt's
avahi), so the installed system goes by address; F8-F11 kept a state
directory of their own (the default is by the disk's serial, the same as
`a100.conf`'s):

    export BS1_STATE=~/backotter-work/freebsd-bs1/state-a100
    export BS1_HOST=192.168.68.55          # the A100's address on 2026-12-17
    bs() { testvm/realworld/backshot1/backshot1 --on a100-bsd "$@"; }   # from the repository's root

TOOLS_DIR holds `bko-holt` and `rustic-bko` built for FreeBSD (amd64) and
the verified memstick's `usr/freebsd-packages` (`offline/`, the install's
package repository): 15.2's as `freebsd/media-15.2/`, 15.1's as
`freebsd/media/`.  `stage` copies TOOLS_DIR's `freebsd/` as it is, so each
lands on the drive under its own name (`$B/freebsd/media-15.2`,
`$B/freebsd/media`), and the drive keeps both (tar only adds).  For 15.2
it is `~/backotter-work/freebsd-bs1/tools-20261218b-152`: tools-20261218b's
bko-holt and rustic-bko (below) and the 15.2 media alone (hard links; its
`MANIFEST`), so its `stage` doesn't send the 15.1 media and GhostBSD's ISO
again.  For 15.1 (`--release 15.1`), and for GhostBSD's media, the TOOLS_DIR
is tools-20261218b itself, whose `freebsd/media` is 15.1's.  F3-F11 used
`~/backotter-work/freebsd-bs1/tools-20261217`; since 2026-12-18 it is
`~/backotter-work/freebsd-bs1/tools-20261218b`: bko-holt from 46e70031
(3cf049eb's ESP image, the GELI `gpt_<label>.eli` names, and eeb6eb56: an
unmounted FAT ESP's image keeps only its metadata and allocated clusters),
the pinned cross build of `testvm/test2/holt/builds.json`, rustic-bko and the
media hard links to tools-20261218's (= tools-20261217's); its `MANIFEST` has
the commits and sha256s (tools-20261218, bko-holt from 5f592b61, came before).  A new one
replaces it when bko-holt or rustic-bko is rebuilt.  On the Mac, find-rescue
reads the ARP cache through a launchd job (494fec92: Local Network privacy
hides it from Homebrew's bash).

**Once: the drive.**  Done at F3 (2026-12-17) for `LANE_SERIAL`
0719940DA82A3D44, which now holds F8-F11's runs, the tool root and
`keys/disk-passphrase`: formatting erases all three.  Only for a new or
replacement drive, after the user has named it and said yes in chat; on
the stick:

    bs find-rescue
    bs format-lane SERIAL                  # shows the disk; changes nothing
    bs format-lane SERIAL --yes            # WIPES it: GPT, UFS2 SU+J, BS1BSD
    bs stage --rescue TOOLS_DIR            # leaves the drive mounted

**An install.**  From the stick: `bs find-rescue` after an F12 boot (the
block's first row), else `bs to-stick` from the installed system (the
last row's).  Then `bs list` mounts the drive at `/mnt/bs1-backup` there;
on a drive with no tool root yet (the first `stage` on an installed system
builds it) `list` exits 3 after the mount, and the mount stays.  LAYOUT is
`zfs`, `ufs`, `zfs-geli` or `zfs-bootpool-geli`; it ERASES the disk:

    bs list                                # mounts the drive on the stick
    K=~/.ssh/backshot1 B=/mnt/bs1-backup/backshot1 R=$(cat $BS1_STATE/rescue-ip)
    s1() { ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
        -o UserKnownHostsFile=$K/known_hosts "$@"; }
    s1 backotter@$R "mdo sh $B/freebsd/freebsd-bootstrap.sh S7XMNF0Y787118 LAYOUT $B/freebsd/media-15.2 $B/keys a100"
    s1 backotter@$R 'mdo cat /var/run/backotter/freebsd-install.exit'   # until it holds 0
    s1 backotter@$R 'mdo tail -n 3 /var/run/backotter/freebsd-install.out'   # BKO-FREEBSD-INSTALL-OK
    bs reboot                              # BootNext: the new "FreeBSD" entry
    bs wait-host

(`/var/run/backotter` is root's, mode 700: hence `mdo`.)  The install
takes about 2 min; the script deletes the last install's "FreeBSD" entry
and makes a new one (Boot0005 each time on the A100).  Then, on the
installed system (for `zfs-bootpool-geli`, `bs restart` between adopt and
stage: see "GELI"):

    bs adopt
    bs stage TOOLS_DIR                     # runs `tools`: the stick's tool root
    bs preflight                           # UNLOCK=none, attended or drive
    bs phase1                              # RUN=freebsd-15.2-STAMP
    bs cycle RUN 1 --erase-serial S7XMNF0Y787118

The tool root (bash, python3; 35 MB) is built once (181 s at F8) and found
current after that.  A round takes about 6 min; a row from to-stick to
RESULT about 25 min.

**The release.**  `freebsd-bootstrap.sh` installs 15.2 by default (since
2026-12-19, when 15.2 passed every layout on the A100), from
`$B/freebsd/media-15.2`, as above; `--release 15.2` says the same.
`--release 15.1` installs 15.1 from `$B/freebsd/media` (a TOOLS_DIR with
15.1's `freebsd/media`, such as tools-20261218b), and its run is
`freebsd-15.1-STAMP`:

    s1 backotter@$R "mdo sh $B/freebsd/freebsd-bootstrap.sh --release 15.1 S7XMNF0Y787118 LAYOUT $B/freebsd/media $B/keys a100"

It refuses media of another release than the one it installs (no
`offline/FreeBSD-runtime-R.pkg`), so 15.1's `freebsd/media` without
`--release 15.1` is refused, not installed as 15.2.  The installer is the
stick's either way (15.1-p8's bsdinstall, pkg 2.9.2 and OpenZFS 2.4); the
packages are the release's (15.2: OpenZFS 2.4.4, OpenSSH 10.6p2).  The
QEMU rehearsals (`freebsd-bootstrap-qemu.sh`'s `FREEBSD_RELEASE`,
`bs1-qemu-bsd.py --release`) default to 15.2 too.

**GELI.**  Both GELI layouts read `keys/disk-passphrase` on the drive: no
final newline, mode 600.  F10 wrote it with
`~/backotter-work/freebsd-bs1/set-geli-passphrase.sh` (outside the
repository), run on the Mac while an installed FreeBSD system was up with
the drive mounted at `/mnt/bs1-backup` (after `bs stage`); it asks twice,
without echo, and sends the passphrase over SSH's stdin to
`root@192.168.68.55`, written into the script, with no host key check: make
sure that address is still the A100 (`bs wait-host`) before running it.
It stays on the drive across rows; it can't be written from the stick.

- `zfs-geli` (GELIBOOT) is attended and runs step by step (`cycle` refuses
  `UNLOCK=attended`): `to-stick`, `plan RUN`, `phase2 RUN`, `reboot`,
  `wait-host`, `verify RUN`.  Three prompts: the install's first boot, the
  **stick's** loader (it probes the GELIBOOT disk), the restored system's.
  At F10 to-stick's 420 s and wait-host's 600 s ran out while a prompt
  waited for the person.  Since then phase 1's `UNLOCK=attended` makes
  both 1800 s (`BS1_ATTENDED`, `BS1_WAIT_STICK`, `BS1_WAIT_HOST`: "The
  waits of an attended run"); the run's record is on the drive, so the
  mark comes from this controller's phase 1 (else `BS1_ATTENDED=yes`).
  Should one run out all the same: once they have typed, `find-rescue` or
  `wait-host` again.  The attended row goes first ("Attended runs go
  first").
- `zfs-bootpool-geli` is family F: `/boot` on a plain `bootpool`, zroot's
  provider without GELIBOOT.  Typed once, at the install's first boot.
  `adopt` writes `/boot/lua/local.lua`, `/etc/backshot1/geli-unlock` and
  the drive's `keys/loader-mark`; the loader then reads the passphrase from
  the drive, and `kenv bs1.unlock` says `drive:diskNpM` (`drive:disk1p1` on
  the A100) or `none`.  Without the drive the loader asks, as installed.
  preflight's and phase 1's unlock is that of the current boot, and the
  boot adopt ran in was typed: so `bs restart` with the drive in, check
  `kenv bs1.unlock` shows `drive:disk1p1`, then stage, preflight
  (`UNLOCK=drive`), phase1 and `cycle`; without it preflight says
  `attended` and `cycle` refuses the run.  The stick's loader asked
  nothing in F11's cycle.  F11's three-boot check: drive present, nothing
  typed; absent, typed once, `none`; present again, nothing typed
  (`release-drive` before the drive is pulled).

**Known gaps.**

- `reboot` decides by what answers, not by the address (the stick and the
  installed system share it, `BS1_HOST` included): the stick is
  `backotter@` the find-rescue address with `/.disk/backotter.json` and the
  internal disk; the installed system `root@$BS1_HOST` with the disk and
  without the marker.  The stick is restarted; else the installed system,
  as `bs restart` restarts it (the drive let go, the restart, its new boot
  waited for, then `wait-host`); else nothing, saying which it couldn't
  tell.  `reboot --stick` (cycle's) is the stick or nothing.  Both restart
  by `sync; (sleep 2; shutdown -r now) </dev/null >/dev/null 2>&1 &` (the
  stick's through `mdo`): the plain `shutdown -r now` ends the SSH session
  uncleanly on FreeBSD and GhostBSD.  That form worked by hand at F11 (its
  three boots, the drive unmounted first, then `bs wait-host`); the driver's
  own use of it hasn't run on the A100 yet.
- No base or package upgrades on the installed system before a run (D9:
  an upgrade may make a second boot environment, which preflight refuses).
- rustic-bko warns it can't set owner, mode and times on `boot/efi` (the
  msdosfs mount point); verify counts nothing unexpected.

In BackShot1All the four layouts are a block of their own, run by hand in
a sitting of their own (docs/design/bs1-all.md, "The FreeBSD block").

### GhostBSD (F13)

GhostBSD 26 on the same lane, drive and conf: `ghostbsd-bootstrap.sh`
(testvm/realworld/) runs GhostBSD's own installer backend, pc-sysinstall,
from the stick, with Install Station's ZFS configuration (UEFI: ESP p1,
zroot p2, swap p3 as big as the RAM), and keeps the desktop.  Built
2026-12-17; the QEMU rehearsal PASS 2026-12-17 (install, adopt, stage,
preflight, phase1, two rounds, the second by `cycle`); not yet on the A100
(docs/design/freebsd-bs1.md, "F13 build", "F13 QEMU rehearsal").

**The media, once.**  The ISO and its `.sha256` (no download: Chopin
caches them, `/bkoscratch/vms/ghostbsd26/GhostBSD-26.2-R15.1p6.iso{,.sha256}`)
go in `TOOLS_DIR/ghostbsd/media/`; `stage` (or `stage --rescue`) sends
them to the drive's `backshot1/ghostbsd/media/`, about 14 min for 4.1 GB
on the PNY.  Later stages from a TOOLS_DIR without `ghostbsd/` leave
them there (stage adds, never deletes); `release-drive` before the drive
is pulled, as always.

    rsync -t m@chopin.local:/bkoscratch/vms/ghostbsd26/GhostBSD-26.2-R15.1p6.iso{,.sha256} TOOLS_DIR/ghostbsd/media/

**An install.**  From the stick, as above (`bs list` mounts the drive),
with 6 GiB of RAM or more (the A100 has 16):

    s1 backotter@$R "mdo sh $B/ghostbsd/ghostbsd-bootstrap.sh S7XMNF0Y787118 zfs $B/ghostbsd/media $B/keys a100"
    s1 backotter@$R 'mdo cat /var/run/backotter/ghostbsd-install.exit'   # until it holds 0
    s1 backotter@$R 'mdo tail -n 3 /var/run/backotter/ghostbsd-install.out'   # BKO-GHOSTBSD-INSTALL-OK
    bs reboot                              # BootNext: the new "GhostBSD" entry
    bs wait-host

What it does, detached: checks the ISO's SHA-256; receives the ISO's live
system (`data/system.img`, a ZFS stream) into a pool `bkoghostlive` on an
8g md (RAM) and chroots into it; runs `pc-sysinstall -c` there, Install
Station's configuration plus a post-install doing Setup Station's part (host
name a100, a user `tester` with a random password in
`/root/tester-password`, UTC, Setup Station off) and BackShot1's way in
(DHCP per interface, sshd with the fixed key, root by key, 22/tcp through
GhostBSD's ipfw "workstation" rules), with shims first in its PATH for
efibootmgr (changes logged and checked, not made), kldload and umount
(each path as the stick sees it: umount(8) matches the mount table's names
first, and in the chroot pc-sysinstall's `umount -f /mnt` took the stick's
own /mnt and the lane drive on it); puts back the two GEOM sysctls
pc-sysinstall sets; takes the live system down; deletes
the last install's "FreeBSD" or "GhostBSD" entry on the disk and makes
"GhostBSD" on `\EFI\ghostbsd\BOOTX64.EFI`, with BootNext.
pc-sysinstall's own log, without cpdup's line per file:
`/var/run/backotter/ghostbsd-pc-sysinstall.log`.  A run left half-way
(pool `bkoghostlive` imported, its md attached) is named by the next one,
which stops: `zpool destroy bkoghostlive; mdconfig -d -u N` first.

Two deviations from what a user gets, both named in the run's notes:

- **The ESP in fstab** (`/dev/nda0p1 /boot/efi msdosfs`), the default
  install: its files are then in the backup.  pc-sysinstall's
  native-loader path never puts it there; `--stock-esp` leaves it out, the
  user's real layout, which is supported too (F13's R1): bko-holt's dump
  keeps an unmounted ESP as its image (`esp_image`, as for illumos, the
  labelled BSDs and Haiku) and load writes it back with the partition
  table.  adopt says so (`not mounted ... kept as an image by bko-holt`);
  the preflight lets the unmounted FAT by when it is on an EFI system
  partition and stops if the layout has no image of it
  (bs1-common-freebsd's `bsd_esp_images`: over 4 GiB, or an image over
  64 MiB).  The image of a FAT holds only its metadata (boot sector,
  FSInfo, backup boot sector, reserved sectors, both FATs, a FAT12/16's
  root directory) and its allocated clusters (`esp_image_format` kind
  `fat`, user, 2026-12-18): free clusters aren't stored and come back as
  zeros, so an earlier install's leftovers in them (the A100's GhostBSD
  ESP: 260 MiB, 1.3 MB of files, over 64 MiB of old bytes) neither count
  against the 64 MiB nor return; the 64 MiB are the bytes stored.  A FAT
  bko-holt can't read, or whose chains are damaged (a loop, a cross-link,
  a chain into a free cluster), is kept whole as before (kind `raw`, with
  why).  verify checks the restored system's own dump has the same image:
  the same bytes in its FAT and allocated clusters, so the same files; the
  free clusters' old bytes legitimately differ (zeros now), and neither
  image holds them.  An ESP mounted by hand with no fstab line,
  by any of its names (`/dev/nda0p1`, `/dev/gpt/...`, `/dev/gptid/...`,
  `/dev/msdosfs/...`), is refused by adopt (`bsd_esp_check`) and the
  preflight (`bsd_esp_images`): bko-holt keeps no image of a mounted ESP,
  and the restore mounts only what fstab lists, so it would come back
  empty; unmount it, or add it to fstab.
- **`--no-drm`**, only if the first boot hangs in drm-kmod: xconfig off,
  so no i915kms; X on the EFI framebuffer.  Without it the install is as
  GhostBSD ships it: xconfig loads i915kms at every boot.

Then as for FreeBSD: adopt, stage (finds the tool root current: FreeBSD
built it, and GhostBSD has no FreeBSD-ports repository to build one),
preflight, phase1 (`RUN=ghostbsd-26.2-STAMP`), `cycle`.  adopt installs
`py312-sqlite3` from GhostBSD's own repository, and pkg upgrades itself
first (2.8.4 to 2.9.4 in the rehearsal) and brings GhostBSD-zstd and
GhostBSD-zstd-lib32 from GhostBSD-base (the rehearsal: still one boot
environment; check `bectl list` after: D9), names ipfw's rules and LightDM's autologin (none: a logged-in session
would bring the power manager), and changes neither.  `a100.local` doesn't
answer through ipfw (mDNS queries are dropped): keep `BS1_HOST`.  On an
install from before 2026-12-18, each SSH login waits about 10 s for sshd's
banner (the rehearsal's R5): FreeBSD's sshd looks the client's address up
first (UseDNS, yes by FreeBSD's default), and GhostBSD's nsswitch.conf asks
mdns after dns, which ipfw leaves unanswered.  ghostbsd-bootstrap.sh's
post-install now writes `UseDNS no`; adopt only names it ("sshd: UseDNS
yes, ...") and changes nothing.  The driver waits for it: a100-bsd.conf's
`SSH_CONNECT_TIMEOUT=30` (ssh's ConnectTimeout, which covers the banner
too; 10 s on the other confs), and a banner that times out is asked again
by the pinned login, never handed to the old one (whose known_hosts has no
entry for the A100's address: "Host key verification failed.").

**Rehearsal.**  `freebsd-bootstrap-qemu.sh ghostbsd-zfs ...` (the install
and its first boot) or `bs1-qemu-bsd.py --layouts zfs,ghostbsd-zfs ...`
(the whole cycle; GhostBSD first needs `--tool-root`), with
`GHOSTBSD_MEDIA` (default `~/backotter-work/img-media/ghostbsd/`) holding
the ISO and its `.sha256`: 8 GiB of RAM, a 32 GiB NVMe and lane drive.
MEDIA_DIR still holds a FreeBSD memstick, the default release's (15.2's
since 2026-12-19; 15.1's with `--release 15.1` or `FREEBSD_RELEASE=15.1`).
`bs1-qemu-bsd.py --stock-esp` (`GHOSTBSD_STOCK_ESP=1` for
freebsd-bootstrap-qemu.sh alone) installs with `--stock-esp` and checks
the ESP is in no fstab line and not mounted.

### MidnightBSD (G7)

MidnightBSD 4.1.0 on the same lane: `midnightbsd-bootstrap.sh`
(testvm/realworld/), run on the FreeBSD stick.  Its conf is
`x13-bsd.conf` (`--on x13-bsd`): the X13, with the A100 lane's
stick moved over (none since 2027-01-02: "Testbeds" above) and a drive of its
own.  **Rehearsed in QEMU only**
(2026-12-27); results and what is open: docs/design/midnightbsd.md,
"BackShot1 on the X13 (G7)".  **For the first run, follow "The run" there**:
the person's steps, what must hold before anything is erased, how to stop.
The X13 has the user's own FreeBSD, and no script checks for that.

**The media, once.**  No MidnightBSD medium installs 4.1.0, so
`testvm/midnightbsd/make-dist.sh FROM_DIR OUT_DIR` builds the installer's
sets from the release's commit, with its own release Makefile, in a
throwaway boot of the `midnightbsd41` guest (on a farm host).  OUT_DIR's
`*.txz`, `MANIFEST`, `source` and `SHA256SUMS` go in
`TOOLS_DIR/midnightbsd/media/`; `stage` or `stage --rescue` puts them on
the drive.

On Bigfoot, `~/backotter-work/midnightbsd-x13/` has it all (its `MANIFEST`):
`tools/` is TOOLS_DIR, `tool-root/` is TOOL_ROOT.

**An install.**  LAYOUT is `zfs` or `ufs`, each as MidnightBSD's own
installer lays it out; it ERASES the disk.  With `K` and `s1` as for
FreeBSD above:

    export BS1_STATE=~/backotter-work/midnightbsd-x13/state   # not x13.conf's
    bs() { testvm/realworld/backshot1/backshot1 --on x13-bsd "$@"; }   # from the repository's root
    bs find-rescue                         # after the F12 boot of the stick
    bs format-lane 5403529639613871             # shows the drive; with --yes it ERASES it (once, for a new drive)
    bs stage --rescue TOOLS_DIR            # this machine's bs1.conf, the script, the sets
    B=/mnt/bs1-backup/backshot1 R=$(cat $BS1_STATE/rescue-ip)
    export BS1_HOST=$R                     # the installed system has the same MAC, so mostly the same address
    s1 backotter@$R "mdo sh $B/midnightbsd/midnightbsd-bootstrap.sh 214532A60C34 LAYOUT $B/midnightbsd/media $B/keys x13"
    s1 backotter@$R 'mdo cat /var/run/backotter/midnightbsd-install.exit'   # until it holds 0
    s1 backotter@$R 'mdo tail -n 3 /var/run/backotter/midnightbsd-install.out'   # BKO-MIDNIGHTBSD-INSTALL-OK
    bs reboot                              # BootNext: the new "MidnightBSD" entry
    bs wait-host
    bs adopt                               # installs packages by mport: needs the internet
    bs restart                             # the second boot writes /etc/host.conf anew: before
                                           #   the backup, or verify finds it changed
    bs tools --from TOOL_ROOT              # a new drive has no tool root
    bs stage TOOLS_DIR
    bs preflight                           # UNLOCK=none
    bs phase1                              # RUN=midnightbsd-4.1.0-STAMP
    bs cycle RUN 1 --erase-serial 214532A60C34

What differs from FreeBSD:

- The NVMe disk is `nvd0` on the installed system and `nda0` on the stick.
- Packages are mport's.  mDNS is the base system's `mdnsd`; its ipfw rules
  don't let mDNS queries in, so `x13.local` may not answer: keep
  `BS1_HOST` (should the router give the installed system another address,
  look it up by its MAC).
- The stick's tool root is FreeBSD 15's bash and python3, which MidnightBSD
  can neither build nor run.  `bs1-tools` there keeps a whole one that is
  on the drive, and otherwise asks for `backshot1 tools --from DIR`.
- The script's header lists where the install differs from what a person at
  MidnightBSD's installer gets.

**Known gap (ZFS).**  rustic-bko loses one thing here: a file whose `uarch`
flag is off on ZFS comes back with it on.  It records "no flags" only where
it can tell the file is on ZFS; BackShot1 backs up through nullfs mounts,
and there it asks by an ioctl that OpenZFS 2.1 doesn't have (ENOTTY).  On
FreeBSD 15 the ioctl answers.  `adopt` leaves two such files, the host
key and its `.pub`, so `verify` on `zfs` FAILs on those two until the fork
is fixed.  They are not in the churn list, on purpose.

**Rehearsal.**  `bs1-qemu-bsd.py --layouts midnightbsd-zfs` (or
`midnightbsd-ufs`) `--tool-root DIR`, with `MIDNIGHTBSD_MEDIA` (default
`~/backotter-work/midnightbsd-dist/`) holding the sets.  Such a run has an
Intel network port (e1000e).  `bs1-qemu-x13.py IMG MEDIA_DIR TOP WORK_DIR`
does the X13's whole run, on a disk that holds a FreeBSD like the user's; TOP
is the directory with `tools/` and `tool-root/`.

## Network repository

A testbed's drive is a partition of its rescue stick, too small for the
repositories (and even mybig512's 461 GB were tight for a Nobara's 100 GiB
`nobara_reserve` of old ciphertext, which won't compress), so they live on a
REST server instead: Bigfoot runs restic's `rest-server` at
`http://192.168.68.197:8432/` with `--private-repos`, user `bs1` (paths
under `/bs1/` alone), its data on ZFS at
`/media/DantePool/backotter-backshots/rest`.  It must not run with
`--append-only`: phase 1's `merge --delete` deletes the snapshots it merges.  In the conf (a100.conf and the other testbeds',
the drive's bs1.conf):

    BACKUP_REPO=rest:http://bs1@192.168.68.197:8432/bs1

the base, with the REST login's user and no password; each run's
repository is `BACKUP_REPO/RUN` (`RUN` the run's name, as on the drive it
is `runs/RUN/repo`).  Unset, everything is as before.

- **The password.**  The REST login's password is the controller's
  `~/.ssh/backshot1/rest-password` (no newline).  `backshot1 stage` puts
  it on the drive as `keys/rest-password`, mode 600 before a byte is in
  it, through SSH's stdin (or the FreeBSD lane's tar tree), whenever the
  controller has it, so a run backed up to the server restores whatever
  the conf says later; with `BACKUP_REPO` set and no such file it stops
  before it copies anything.  It goes into no argument and no log:
  every rustic-bko run against a network repository, BackShot1's own and
  `bko-holt load`'s (its `--archiver`), goes through `bs1-rustic`, which
  takes the `-r`/`--repository rest:http://bs1@...` argument out and gives
  rustic-bko the URL with the password, percent-encoded, in
  `RUSTIC_REPOSITORY`.  rustic-bko prints the URL as `bs1:***@`; load's
  `--repo` and the logs have the URL with the user alone.  Some of
  rustic-bko's errors still name the repository as it got it (a backend
  that won't load, a URL that won't parse), so `bs1-rustic` passes its
  standard error through a filter that writes the password, raw or
  percent-encoded, as `***` (its standard output, dump's bytes and ls's
  JSON, untouched; rustic-bko exec'd, so its exit status and load's stop
  SIGINT are its own).  A redaction in rustic-bko itself is still wanted:
  a fork commit, the main machine's.  The password must be printable
  ASCII (no newline, no NUL): the preflight and `backshot1 stage` refuse
  any other byte.  The preflight's check reads the password inside Python
  and sends it in a header.
- **The repository's own password** is `runs/RUN/repo-password` on the
  drive, as before, with a copy on the controller (below).
- **The drive keeps** everything else: `keys/` (family S, D and Z still
  read the LUKS key from it at boot), the conf, the tools, and
  `runs/RUN/` with the layout, the baseline, the logs and the records.
  Phase 1 writes the run's repository URL in `runs/RUN/repo-url`; every
  later step opens the repository by it (`repo_of` in bs1-common), not
  by the conf.  `backshot1 list` shows its size as `network`.
- **The preflight** checks `BACKUP_REPO` (a `rest:http(s)://USER@HOST/PATH`
  URL, no password, `keys/rest-password` there) and that the server
  answers and takes the login (a `HEAD` of a probe repository's
  `config`: 404 is the login taken, 401 refused), and that the drive has
  room for what still goes on it: the run's records and the raw
  partitions' stage.  The server's own free space isn't checked.
- **Phase 1** checks the login again and that nothing is at
  `BACKUP_REPO/RUN` yet, writes `repo-url`, and inits there.  A phase 1
  that stops leaves its repository on the server, as it leaves its run on
  the drive; nothing deletes either.
- **bs1-restore**, on the rescue stick (which has the network), checks
  the server has the run's repository before it reads it all again, and
  gives `bko-holt load` `--repo BACKUP_REPO/RUN --archiver bs1-rustic`.

### A run's copy on the controller

`runs/RUN` is on the stick alone, and writing the stick's image anew destroys
it: the repository on Bigfoot then can't be opened by anyone.  So once
`phase1` passes (with `--detach` and in `cycle --phase1` too), the driver
copies `runs/RUN` without its restores to
`~/backotter-work/backshot1-runs/SERIAL/RUN` (`BS1_RUNS_DIR` in place of
`backshot1-runs`'s path), directories 0700, files 0600, and checks
`layout.json` against `PHASE1_OK`, the LUKS headers the layout names, and
that the baseline's manifest is there.  It holds the repository's password, so
keep it as you keep a key.  The record is 35 MiB as a rule (77 runs on
mybig512, 2026-12-13: 1 to 134 MiB, Bazzite's 328), nearly all of it
`baseline/manifest.tsv`, which `verify` needs and a restore doesn't; the rest
is under 1 MiB.  Over `BS1_SAVE_LIMIT` MiB (512) baseline's files of 1 MiB or
more are left out, and it says so, also in the copy (`backshot1-left-out`).  A copy already there that differs is
never written over: the new one goes beside it.  A run whose repository is on
the drive isn't copied.  Of a restore only its `strict.txt` is copied (what it
found before the first boot, which nothing can make again): `cycle` adds it to
the copy after each `verify`, passed or failed, and after a `phase2` that
failed; after a restore by hand,
`save-run NAME` does.  `put-run` leaves it here.

If the copy fails, phase 1 has still passed: it warns, and

    backshot1 --on x13 save-run NAME

does it later, as it does for a run from before this.  `phase2`, and `cycle
NAME` before its first round, do it for a run that has no copy (phase 1 may
have ended after its driver), with the same warning, and `list` names the
network runs with no copy on this controller.  To restore after the
stick was written anew, with partition 4 made and `stage` done again:

    backshot1 --on x13 put-run NAME

puts the saved run back on the drive, whole or not at all, and refuses if the
drive has it.  An
encrypted system's `keys/disk-passphrase` is no part of a run: put it back by
hand.

### The server on Bigfoot

Set up 2026-12-13 (Debian's `restic-rest-server` 0.13.0):

- **Dataset:** `zfs create -o compression=zstd -o atime=off -o recordsize=1M
  DantePool/backotter-backshots`; in it `rest/`, owner `restic-rest-server`,
  group `m`, mode 2750.  No quota.
- **`/etc/default/restic-rest-server`:** `BACKUP_DIR` (that `rest/`),
  `LISTEN=192.168.68.197:8432` and `ARGS="--private-repos --htpasswd-file
  /etc/restic-rest-server/htpasswd"` (a bcrypt line for `bs1`; root's,
  group `restic-rest-server`, mode 640).
- **`/etc/systemd/system/restic-rest-server.socket`:** systemd holds the
  port (`ListenStream=192.168.68.197:8432`) and hands it to the server.
  `FreeBind=yes` binds it before DHCP has given Bigfoot the address.
  Without it the service failed and restarted every 5 s through the LAN
  outage of 2026-12-13.
- **`restic-rest-server.service.d/backshot1.conf`:** needs the socket;
  starts after `zfs-mount.service` and only with the dataset mounted
  (`AssertPathIsMountPoint`), so it can't write under the mount point; at
  most 5 starts in 10 minutes, 30 s apart.
- **If Bigfoot's address changes,** change it in the socket unit,
  `/etc/default/restic-rest-server` and every conf's `BACKUP_REPO`, then
  `systemctl daemon-reload` and restart the socket.
- **The login goes over plain HTTP:** for the LAN only.  The repositories
  themselves are encrypted by rustic.
- **To delete a run's repository,** on Bigfoot as root:
  `rm -rf /media/DantePool/backotter-backshots/rest/bs1/RUN`.  Nothing
  deletes one by itself.
- **To check it:** `curl -s -o /dev/null -w '%{http_code}\n'
  http://192.168.68.197:8432/bs1/x/config` says 401; its log is
  `journalctl -u restic-rest-server`.

Measured from the A100 with rustic-bko 0.12.0+backotter.8: backups at
65 MB/s, restores at 110 MB/s.  `bs1-qemu.py --rest-repo URL
[--rest-password FILE]` rehearses with it (farm hosts' slirp guests reach
192.168.68.197).

## Proxmox VE: proxmox-boot-tool's ESPs

Proxmox VE 9 installed on ZFS (docs/design/proxmox.md) boots systemd-boot
from ESPs that proxmox-boot-tool keeps: they aren't in fstab, nothing mounts
them but proxmox-boot-tool while it works, and
`/etc/kernel/proxmox-boot-uuids` lists them by vfat volume ID.  So the
coverage check takes a vfat partition on the disk whose volume ID is in
that list as accounted for, and says so; any other unmounted filesystem
still stops it.  They aren't backed up: `bko-holt dump` records them in
`boot.proxmox_boot`, and the preflight and phase 1 stop unless it lists the
same ones, since the restore formats each with its volume ID, then runs
`proxmox-boot-tool init` on each and one `refresh` in the chroot, which put
systemd-boot, the kernels, initrds and loader entries back from `/boot`.
NVRAM: `init`'s `bootctl install` makes or keeps "Linux Boot Manager" for
the restored ESP (load makes no entry of its own for it), and the
partitions keep their GPT GUIDs, so the entry still names it and BootNext
picks it; with none, the one-shot "BKO restored" for `EFI/BOOT/BOOTX64.EFI`,
which `init` writes too.

`/etc/pve` is pmxcfs, a FUSE view of `/var/lib/pve-cluster/config.db`;
that file and its WAL are backed up with `/` while pmxcfs runs, and phase 1
stops (run it again) if pmxcfs checkpointed `config.db` while rustic read
it, since the two copies might then not agree.  The tree's binds show `/etc/pve` as the empty directory under the mount, as
`/var/lib/lxcfs` (lxcfs) too.  `/root/.ssh/authorized_keys` is pmxcfs's
link to `/etc/pve/priv/authorized_keys`, so the controller's key comes back
with `config.db`.  The ZFS datasets (`/`, `/rpool`, `/rpool/ROOT`,
`/rpool/data`, `/var/lib/vz`) are in the tree; zvols for VM disks would
come back empty (vzdump's to back up).  `bs1-manifest` expects
`etc/issue` (pvebanner writes it at every boot, from `/etc/hosts`' address),
`etc/kernel/proxmox-boot-uuids` and `etc/apt/apt.conf.d/76pveconf`
(rewritten by `init` and `refresh`) with new mtimes but the same bytes
(`PROXMOX_REMADE`, for a baseline with `usr/bin/pvebanner`).  The Thinkpad
(2026-11-19: Proxmox VE 9.2.2, ZFS RAID0 on the NVMe, static address in
`/etc/network/interfaces` on `vmbr0`, no LUKS, no swap) hasn't been run yet.

## TrueNAS: its ESP, the boot environments and the config database

TrueNAS Community Edition 25.10 (docs/design/truenas.md) is Debian 12 to
os-release; BackShot1 knows it by `/etc/version` (the release, `25.10.8`)
and `midclt` (`is_truenas` in bs1-common).  Its installer makes three
partitions on the boot disk, a BIOS boot partition, an ESP and `boot-pool`,
and the ESP is in no fstab: only the installer's `grub-install` mounts it.
So on TrueNAS the coverage check takes a vfat partition of the ESP type as
accounted for, and says so; any other unmounted filesystem still stops it,
and so does that ESP anywhere but on TrueNAS.  It isn't backed up:
`bko-holt dump` records it in `boot.truenas.esps`, and the preflight and
phase 1 stop (`truenas_check` in bs1-backup) unless the dump is of TrueNAS
25.10 (`os.product`, the one release load restores), lists each of the
disk's ESPs with the same volume ID, and read each one, holding nothing but
what the restore writes again: load formats it with that volume ID and
label, and its `truenas` boot arm runs `grub-install` for i386-pc and
x86_64-efi (`--bootloader-id=debian --no-nvram`: shim, MokManager, the
fallback, GRUB and its `grub.cfg` stub in `EFI/debian`), copies GRUB to
`EFI/boot/bootx64.efi` and runs `update-grub`.  A file on it besides those
(another loader's, say) stops the preflight, since the restore would lose
it.  NVRAM: load remakes the source's "debian" entry for the ESP, which
keeps its GPT GUID, so BootNext picks it.

The tree is the mounts, as elsewhere: the booted boot environment
`boot-pool/ROOT/V` (`readonly=on`, mounted read-only at `/`), its 15
children (canmount=noauto, mounted by TrueNAS's initramfs), the legacy
`boot-pool/grub` at `/boot/grub` and `boot-pool/.system` with its children
at `/var/db/system`.  `.system/cores` is mounted twice, at
`/var/db/system/cores` and `/var/lib/systemd/coredump`; it is in the tree
once, at the first, as the dump lists it and load mounts it
(`internal_mounts`), and the other path is `var/lib`'s own directory.
Load holds `readonly=on` back until its boot stage is done.  An inactive
boot environment (one per update, `boot-pool/ROOT/OLD`) is mounted by
nothing: the dump lists it as a source with a read-only mount hint, which
only ABRoot's tree mounts, so the preflight and phase 1 stop at one
(`unhinted_check`) rather than let it come back empty.  Phase 1
fails (run it again) if the middleware wrote `/data/freenas-v1.db`, the
whole configuration, while rustic read it.

The middleware writes much of `/etc` from that database at every boot
(`etc.generate_checkpoint`: `/etc/hostname`, `/etc/ssh`'s host keys and
`sshd_config`, which services systemd starts), so whatever is written
there by hand is gone at the next one.  The first round trip
(debian-12-20261125-170305) came back healthy but as `truenas`, with the
install's own host key and `ssh.service` disabled, since adopt had written
`/etc` itself, and the source would have lost them at its next reboot too.
So on TrueNAS bs1-adopt puts them in the database, by the middleware's own
calls: the hostname by `network.configuration.update`; the fixed host key
by `ssh.save_keys`, which reads `/etc/ssh`'s keys into `services_ssh`'s
columns (base64; the private key encrypted with `/data/pwenc_secret`), then
`etc.generate ssh`, which writes them and `sshd_config` back from there (the
RSA and ECDSA keys the database has come back with them); `ssh.service` at
boot by `service.update ssh '{"enable": true}'`; mDNS by
`service_announcement`'s `mdns`.  It adds nothing to `sshd_config`: the
middleware's lets root in by key (`PermitRootLogin without-password`).
root's `authorized_keys` and the sleep drop-in are files the middleware
doesn't write, as elsewhere.  adopt is idempotent: a second run says
`unchanged` for each.  It writes the boot it last changed the database in
to `/etc/backshot1/truenas-adopt`, and the preflight and phase 1 stop
(`truenas_adopted`) until a later boot, and while the database lacks any of
those settings: so reboot after adopt (`systemctl reboot`).  That reboot
shows they stay, makes the baseline what a boot makes of the database (as
the restored system's first boot is), and finishes a fresh install's
`/etc`: its first boot couldn't generate the nfsd group (no
`system.globalid` yet), so `/etc/nfs.conf`, `exports`, `idmapd.conf` and
`default/rpcbind` came only at the second.

What a boot does to the files, from the first round trip and two plain
reboots after adopt (`TRUENAS_*` in bs1-manifest, on a baseline with
`midclt` and `/data/freenas-v1.db`): written again with the same bytes, new
mtimes (`TRUENAS_REMADE`), `user-services.json`, the default certificate and
key (from the database's `system_certificate` row, which came back the
same), `grub.d/truenas.cfg`, the hostname, the `localtime` and
`vconsole.conf` links, `/etc/nut`, `resolv.conf.bak`, `ca-certificates.crt`,
the fixed ed25519 host key, the system dataset's `nfs/rmtab` and samba's
`netlogon_creds_cli.tdb`.  With other bytes (`TRUENAS_CHANGED`, each still a
regular file of the same mode and owner): `cron.d/middlewared`, whose
`update.download` gets a random minute and hour each time, `netdata.conf`,
whose disk space netdata sizes by the metrics it counts at that boot, and
`freenas-v1.db` itself, whose pages a boot writes again with the same rows.
The running system's own, made, changed or gone (`TRUENAS_EXPECTED`): the
audit databases' WAL and shared memory and syslog-ng's queues in `/audit`,
and netdata's metrics under `var/db/system/netdata`.  The audit databases
themselves and the rest of `/etc` and the system dataset are held.

So `freenas-v1.db` is compared by its rows instead: phase 1 records them in
`baseline/truenas-db.txt` (`bs1-manifest --db-dump`: each table's rows as
JSON and the schema, sorted, so the same rows read the same however the
pages lie), between the stats that show the middleware didn't write it
during the backup; `verify` dumps the restored one and compares
(`--db-compare`, `truenas-db-compare.txt`), failing on any row or schema
entry only one side has, and on a baseline without the record.  No table is
left out (`TRUENAS_DB_VOLATILE`): neither the restore's first boot nor two
plain reboots changed a row.

The Thinkpad (2026-11-25: TrueNAS SCALE 25.10.8, one boot environment, no
data pool, no LUKS, UEFI): debian-12-20261125-170305 restored and booted
(phase 2 PASS) but failed `wait-host` and a verify by address, on the
hostname and the paths above that adopt had written.  The restored system,
adopted again and rebooted, answers as `thinkpad.local` with the fixed key,
and passes the preflight.

## Puppy Linux: a frugal install, PUPMODE 12

Puppy Linux (docs/design/puppy.md; TrixiePup64 Wayland) is a frugal install.
The ESP is p1. The ext4 at `/initrd/mnt/dev_save` holds:
- the kernel, the initrd and the sfs files;
- the save folder, whose `upper/` is the running overlay's upper.

os-release says Debian (bdrv's). BackShot1 knows Puppy by
`/etc/rc.d/PUPSTATE` (`is_puppy` in bs1-common), and bko-holt dumps it only
in PUPMODE 12.

**The tree.** The tree is the layout's: the save partition as mounted, and
the ESP at `/run/puppy/esp`. Nothing mounts the ESP, so phase 1 mounts it
read-only as the dump's hint says. The tree is never the merged `/`. The
root-on-disk checks are of `/initrd/mnt/dev_save`.

**Nothing in the save layer.** Puppy's `/run` is a plain directory in the
save layer. So `TREE` and `RO_MOUNTS` are each a private tmpfs
(`puppy_scratch`), and drop_tree unmounts them and removes the mount points.

**Adopt.** puppy-bootstrap.sh sets up SSH, mDNS, the firewall rules and the
host name offline. `bs1-adopt` installs and changes nothing on Puppy. It
only checks that setup (`puppy_check`) and names what isn't so.

**The boot and the manifest.** The boot is over when rc.services is
(`rc.services-finished`). bs1-manifest matches the upper as `/` and expects
only Puppy's own churn:
- `fsckme.flg`;
- the machine-ids, `tmp`, `initrd/`, and the pid files in `run/` and
  `var/run/`;
- `run/backshot1.boot`;
- the save folder's `work/`, which load restores empty (bs1-restore takes
  its removals out of the diff's count too);
- load's log at `/initrd/mnt/dev_save/bko-holt`.

## ZimaOS: offline only, from the stick

ZimaOS 1.8 (docs/design/zimaos.md; `zimaos-bootstrap.sh` installs it) is an
A/B system. GRUB and grubenv are on p1, slot A's kernel and squashfs on p2
and p3, and slot B on p4 and p5. The `/etc` overlay's upper is on p7 and
the data on p8 (`/DATA`). It mustn't mount the drive ("The drive and
ZimaOS", below). So the backup is taken offline, from the stick (`bko-holt dump
--disk`: p1-p7 raw, p8 as files), and nothing runs from the drive on
ZimaOS. What runs there is pushed into `/run` over SSH and removed after
(`push_run`, as `to-stick --no-drive` does). `bs1-zimaos` has the five
words, and the driver has words of its own for them. `cycle`, `phase1` and
`verify` aren't for ZimaOS.

**The drive and ZimaOS.** ZimaOS's kernel has no XFS but it does have ext4,
so it could read a testbed's drive (partition 4 of the stick), and its USB
automounter (`zimaos-local-storage`) mounts every USB partition it can,
read-write. Its services run as root, and the drive holds `keys/` and the
runs' passwords. Its setting for this, `USBAutoMount=False`, has no effect
(rehearsed 2026-12-13). So `zimaos-bootstrap.sh`'s seed hides the partition:

- A udev rule (`/etc/udev/rules.d/61-bs1-hide-drive.rules`) has the kernel
  forget any partition of a USB disk whose file system is labelled `bs1-*`, as
  soon as it appears (`partx -d`). Then there is no `/dev/sdb4` to mount. The
  stick's own partition table isn't written, and the rescue system sees
  partition 4 as before.
- The automounter's two units do the same before they start
  (`/etc/backshot1/zimaos-hide-drive start`). They don't start at all if the
  partition can't be taken away, or a USB partition can't be read, five tries
  running. systemd starts the main one again and again. While it is down,
  ZimaOS has no storage service and **slot A isn't marked good**. Every such
  boot counts, and after three GRUB starts slot A's rescue shell: console only,
  no SSH. So don't restart ZimaOS to see if it goes away. Stop, and read
  `journalctl -b -t bs1-hide-drive`.
- The stick's other partitions stay, and ZimaOS mounts them, read-write.
  `bs1-to-stick` needs the ESP and `BACKOTTER`.

The helper logs to the journal (`journalctl -t bs1-hide-drive`) and counts in
`/run/bs1-drive-hidden`. This keeps the automounter from the drive, not a
service that reads the whole disk by itself (`/dev/sdb`). Leave ZimaOS's web
page alone during a run, and don't re-read the stick's table there (`partprobe`,
pulling the stick and plugging it in): the rule hides the partition again, but
the automounter sees the same event.

    backshot1 drive-guard

checks it, on ZimaOS, once the automounter's service has been active for 60 s
(in all five recorded boots of a rehearsal with nothing hidden, its mounts
were there by the end of startup, about 15 s after the kernel's start). It
waits up to 6 minutes for that. Where the drive is the stick's own partition 4
(a label `bs1-*`: a100, x13 and g3) it passes only when all of this is so:

- the stick is there, and its own table, read from the disk, has the partition
  labelled `BACKUP_LABEL`;
- the kernel has no such partition;
- no process's mount namespace has it mounted;
- the kernel's log of this boot has no mount of it, by name or by the file
  system's UUID (a log without even ZimaOS's own ext4 mounts is a failure).

It then says "the drive bs1-g3 is hidden". A partition that the kernel has is a
failure even if nothing has it mounted. Two other passes:

- a100 and x13, whose stick may be unplugged: "the drive ... isn't plugged in".
  There must be no BackOtter stick at all, no mount left at a directory named
  after the drive, and no ext4 or XFS mount of any USB disk in this boot's log.
  Two sticks, or one whose table can't be read, is a failure.
- A USB drive of its own under another label (`mybig512`, as in the older
  rehearsals), which the rule doesn't hide: there and not mounted ("nothing has
  the drive ... mounted"), or not plugged in, by the same checks.

With `STICK_SWITCH=yes` (g3) the stick is always there, so "not plugged in" is a
failure too.

A mount is always a failure, not a warning: it names it, unmounts what a
plain `umount` will while the drive is there, and stops either way. After such a stop the keys on the
drive count as read, and it fails for the rest of that boot: it keeps a mark
(`/run/bs1-drive-seen`). `live` and `boot-check` check the same, and
`phase1-offline` and `cycle-offline` run `drive-guard` after their `wait-host`.
Run it yourself after any other `wait-host`.

While ZimaOS is up, use only its own words, `to-stick --no-drive`, `reboot` and
`wait-host`. `stage` without `--rescue`, `list`, `plan`,
`save-run` and the like mount the drive where they run, so on ZimaOS they stop
("this is ZimaOS, which must not mount the drive"): use those with the stick up.

**Staging.** ZimaOS mustn't stage the drive either. `backshot1 stage
--rescue TOOLS_DIR` stages it through the stick (`sudo -n`), as the FreeBSD
lane does. Stage again after any change to `bs1-zimaos` (or `bs1-common`):
`live` and `boot-check` run the controller's copy (pushed), but `backup`
and `verify-disk` run the drive's, so an unstaged change splits the two.

**State.** The live record, the runs verify-disk keeps for boot-check and
the boot checks waiting for the drive are in `$STATE/zimaos/`. `$STATE`
defaults to `$TMPDIR/backshot1-state-SERIAL`, which a reboot or a temp
cleaner of the controller may empty: set `BS1_STATE` to a lasting directory,
one for each testbed (for example `~/backotter-work/backshot1-state-a100`),
for ZimaOS runs.

**The repository** is at `BACKUP_REPO/RUN` where the conf has `BACKUP_REPO`
(a100's, x13's and g3's; "Network repository", above), else on the drive.
`phase1-offline` stops before it touches the machine if the controller has no
`rest-password`. `backup` (and its `--preflight`) checks the server and the
login before it makes anything, and again just before the init, where
nothing may be at the run's URL yet. The URL goes into `runs/RUN/repo-url`. The
drive then needs room for p1-p7's stage alone (about 12.3 GiB), and the run is
copied to the controller before the restart into ZimaOS. Without a whole copy
there (or with one of another repository), `phase1-offline` stops and leaves
the stick up: `save-run RUN`, then `reboot`, `wait-host` and `drive-guard`. A
backup that stops after the init leaves its half-made repository on the server and names its URL: nothing deletes it.

**Time limits.** Each remote step is bounded, and a step that runs out
stops with "timed out after N s": `drive-guard` 480 s
(`BS1_ZIMAOS_GUARD_TIMEOUT`), `live` 1800 s
(`BS1_ZIMAOS_LIVE_TIMEOUT`; it waits up to 360 s for the automounter, 600 s for
mark-good and 300 s for the boot to settle),
`boot-check` 1800 s (`BS1_ZIMAOS_BOOT_TIMEOUT`), `backup` 4 h
(`BS1_ZIMAOS_BACKUP_TIMEOUT`, 14400) and `verify-disk` 2 h
(`BS1_ZIMAOS_VERIFY_TIMEOUT`, 7200). `to-stick --no-drive`'s push, which
only sets BootNext, stays unbounded.

**Phase 1.** `backshot1 phase1-offline`, from ZimaOS:

1. `bs1-zimaos live`, pushed: the gate. It stops unless all of these hold:
   - os-release says zimaos 1.8.x, and the host name is `SOURCE_HOST`;
   - slot A booted, and this boot's mark-good is done (`A_OK=1`,
     `A_TRY=0`; it waits up to 10 min, `BS1_ZIMAOS_WAIT`);
   - rauc is idle, no other slot is pending (grubenv's `ORDER` starts with
     A), and `/DATA/.ota/offline` is empty;
   - the controller's key is in `/DATA/.ssh/authorized_keys`, and sshd's
     effective settings (`sshd -T`) are the seed's: root by key only,
     `PerSourceMaxStartups none`, no `PerSourcePenalties`. Only where
     `sshd -T` fails, each keyword's first line in `sshd_config`.

   Nothing is masked or stopped: a busy or pending updater is refused
   instead. Its record (the `LIVE` lines: the command line, grubenv's keys,
   BootCurrent, sshd, whether the drive is hidden, the failed units, `rauc
   status`) is kept in
   `$STATE/zimaos/live.txt`.
2. `to-stick --no-drive`. ZimaOS has the stick's FAT partitions mounted
   (`/media/ESP`, `/media/BACKOTTER`): `bs1-to-stick` and `bs1-stick-switch`
   use them there, and mount them themselves where it hasn't. Neither needs
   the hidden partition.
3. `bs1-zimaos backup` on the stick, from the drive, the record on stdin.
   It refuses a record older than 2 h (`BS1_ZIMAOS_LIVE_AGE`). Then it
   refuses any refusal of `dump --disk`, a dump that names the drive,
   grubenv keys other than the record's (`A_TRY` not 0: ZimaOS booted
   since), a fallback or rescue next boot, and any layout but p1-p7 raw and
   p8 at `/var/lib/casaos_data`, before it makes the run dir. The run is
   `zimaos-1.8.1-STAMP`.
   - The tree is a private tmpfs with p8 read-only (`bko-holt ro-mount`).
     p7 is mounted aside for the record only.
   - The baseline: `live.txt`, `manifest.tsv` (of the tree), `zimaos.txt`,
     `efibootmgr.txt`, `lsblk.txt`, `sfdisk.txt`, `packages.txt`
     (os-release and `rauc status`) and `unlock.txt` (`none`).
     `zimaos.txt` has the GPT's eight entries (`gpt pN`, five fields
     each) and its disk GUID (`diskguid`), p1's FAT serial and label
     (`fat`), p7's and p8's UUID, LABEL and TYPE (`fs pN`, blkid -p), p8's
     ext4 features (`ext4 p8 features`, dumpe2fs -h, without the transient
     needs_recovery and orphan_present), grubenv's keys (`grubenv`; a p1
     that won't mount gives `nogrubenv`), p1-p7's SHA-256s from the dump
     (`raw`), `.etc-state`'s generations, upper_etc's host name and the
     hostname helper's runs.
   - Nothing is staged unless `zimaos.txt` is whole: all 40 `gpt` lines,
     the disk GUID, a FAT serial and label, the six grubenv keys with a
     MACHINE_ID, p7's and p8's UUID and TYPE, p8's features and seven `raw`
     lines with SHA-256s. An empty value on both sides would compare equal.
   - p1-p7 are staged on the drive (`rawpart_stage`, each against its
     dump's SHA-256) and backed up with the tree; `check --read-data`
     passes, and `PHASE1_OK` is written. A stop after the repository's
     init and before `PHASE1_OK` removes the run's half-made `repo/` (one on
     the server stays); its `run.log` and baseline stay.
   - BootNext is then ZimaOS's own entry. Nothing on the internal disk is
     written. `bs1-zimaos backup --preflight` stops after the dump's checks.
4. The run's copy on the controller (a network repository's only), then
   `reboot`, `wait-host` and `drive-guard`: back in ZimaOS. It prints `RUN=`.

**The restore and its checks.** From the stick, `plan NAME` and `phase2
NAME`, as for any run. bs1-restore is unchanged: load writes p1-p7 back
byte for byte, makes p8 and restores its files, and makes the ZimaOS
entry, which BootNext names. Then, before the restored disk's first boot:

    backshot1 verify-disk NAME

holds the disk to the baseline exactly:
- its own record whole (as backup's), then p1-p7 byte for byte
  (SHA-256), the GPT's entries and disk GUID, p1's FAT serial and label,
  p7's and p8's file system identity, p8's ext4 features, and grubenv's
  keys;
- p8 read-only, its manifest the baseline's row for row (only
  `.bko-holt/`, load's log, may be added);
- BootNext, ZimaOS's entry for p1.

Its log is the attempt's `verify-disk.log`; a FAIL, or a stop once it
has chosen the attempt, writes the attempt's `RESULT`. It keeps the run's
`zimaos.txt` and `live.txt`, the entry and the attempt in
`$STATE/zimaos/runs/RUN/`. Then `reboot`, `wait-host` and `drive-guard`,
and on the restored ZimaOS:

    backshot1 boot-check NAME

pushes `bs1-zimaos boot-check` with those files. It checks:
- slot A, and no first boot (no `systemd.condition-first-boot`,
  casaos-first-boot.service loaded and its condition evaluated this boot
  and false, the hostname helper not run again);
- the host name, sshd enabled and active, and MACHINE_ID;
- slot A marked good within 10 min, `B_OK`, and BootCurrent the entry;
- `.etc-state`'s generations unchanged (no `/etc` rebuild), no new failed
  unit, and `rauc status` as in the record, line for line but for its
  colours and slot markers (x and o, or symbols, by the locale). ZimaOS has
  no `diff`; a check whose command is missing or fails is a FAIL;
- the drive is hidden, and nothing has had it mounted (as `drive-guard`).

It prints `BOOT: PASS` or `BOOT: FAIL`. ZimaOS mustn't write the drive, so
its log and `RESULT` wait in `$STATE/zimaos/pending/RUN/ATTEMPT/`. They go
into the drive's attempt dir at the next stick step (`phase1-offline`,
`verify-disk`).

**Hands-free.** With the stick and the drive plugged in and ZimaOS up:

    backshot1 cycle-offline NAME COUNT --erase-serial SERIAL

does COUNT rounds of `to-stick --no-drive`, `plan`, `phase2`,
`verify-disk`, `reboot`, `wait-host`, `drive-guard` and `boot-check`. Each
round restores
the same run, normally the one `phase1-offline` just took. It counts the
firmware's entries after each round, as `cycle` does. It reads the drive
only from the stick, so it checks the run (an offline ZimaOS backup, UEFI)
after the first `to-stick`. The reboots are BootNext's.

## Legacy BIOS sources: antiX 26.1, from the stick

antiX 26.1 (docs/design/antix.md) is the first source booted by legacy
BIOS: the A100 with CSM on, an MBR (dos) disk, GRUB for i386-pc in the MBR
and the gap after it, ext4 / and a 3 GiB swap partition, no LUKS, runit as
PID 1 and no systemd.  Its os-release is Debian 13's, so bko-holt restores
it by Debian's path (`grub-install --target=i386-pc` onto the disk debconf
names) and the run is named `debian-13-DATE`.  Its installer, minstall, is
a GUI; `antix-bootstrap.sh` does what it does, from the stick:

    sudo bash /mnt/bs1-backup/backshot1/antix/antix-bootstrap.sh SERIAL \
        /mnt/bs1-backup/backshot1/antix/antiX-26.1_x64-full.iso /mnt/bs1-backup/backshot1/keys thinkpad

(`testvm/realworld/antix-bootstrap.sh`, copied to the drive's
`backshot1/antix/` beside the ISO, whose sha256 the script pins; the ISO is
in `/bkoscratch/rebuild-inputs/antix26` on Chopin).  It erases the disk with
that serial (never a USB disk), runs the ISO's own parted, mkfs, cp,
live-to-installed, grub-install and update-grub from a tmpfs overlay of its
squashfs, adds the controller's key, the fixed host key and avahi-daemon's
runit link, and ends with `BKO-ANTIX-INSTALL-OK`.  It needs no network.

Before it, in the A100's F1 setup: Secure Boot off, CSM (Legacy support)
on, boot mode "Legacy first" or "Auto" (not UEFI only), and the NVMe's
legacy entry before USB in the boot order.  Set it back before the next
UEFI source.

There is no NVRAM and no BootNext, so `to-stick` and `cycle` refuse (their
messages point here) and a round goes by hand:

- `stage`, `adopt` (runit: `/etc/service`), `preflight` and `phase1` as
  usual;
- reboot the laptop and pick the stick in the F12 menu (by UEFI or by
  legacy: the restore writes the BIOS loader either way), then
  `find-rescue`, `plan` and `phase2`;
- `reboot`: F12's pick was for one boot, so the firmware's boot order
  brings up the NVMe; then `wait-host` (its efibootmgr line prints nothing)
  and `verify`.  bs1-verify skips the ESP entry check and the systemd
  checks.

`testvm/realworld/antix-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`
rehearses the install, the antiX boot and `bs1-adopt` under SeaBIOS (NVMe
serial BKOANXTEST, the fake mybig512).  Written 2026-12-12, not yet run;
the A100 hasn't been run either.

## Keeping a library of backups

Each backup is a run of its own, named after the distro and the time:
`backshot1/runs/ubuntu-26.10-20261108-204147/`, holding its repository, layout,
password and baseline.  `backshot1 list` shows them and how each last restored.

NAME is a whole run's name, or a distro (`ubuntu-26.10`, `debian-13`) for its
newest backup.  A partial name that fits two distros is refused.  Any run can be
restored any number of times, in any order, without reinstalling anything: its
system already has BackShot1's keys.  Each attempt logs to
`runs/RUN/restores/STAMP/`, and `verify` checks only the newest.

An old backup tests the restore and the rescue image, not `dump` or the backup, so
take a fresh one when those change.  The firmware's boot list is the one thing
that carries over from one restore to the next.

## Unlocking from the drive

`bs1-adopt` makes a LUKS install unlock at boot with
`backshot1/keys/disk-passphrase` from the drive labelled `BACKUP_LABEL`
(`bs1-luks`; docs/design/bs1-luks-unattended.md).  If the drive isn't there
within 30 s, or the key doesn't fit, the usual prompt follows.  The settings
are in the installed system, so in the backup: the restore's boot stage
remakes the initramfs from them, and the restored system unlocks itself too
(on NixOS by UEFI the restore remakes nothing: the restored system boots the
initrd the backed-up ESP has, which already has them; on AerynOS the
backed-up ESP's boot entries carry family B's command line, and its
`cmdline.d` file comes back with `/etc` for the next `moss boot sync`).  The drive may be
ext4 or xfs (`mybig512` is xfs; the sticks' partitions are ext4).  Run again
from a drive with another label, `bs1-adopt` moves the system to that one: its
own key entry (`/backshot1/keys/disk-passphrase:LABEL=...`) is told by its
path, whatever the label, and any other key file is the system's own.  An adopt
(families S, D, E, B, P and R) or a `--luks-off` cut off before the initramfs
was remade leaves `/etc/backshot1/remake-pending`, and the next one remakes it.
How depends on what opens the volume:

| Family | Who | How |
|---|---|---|
| S | systemd in the initramfs: dracut (Fedora, EndeavourOS, openSUSE, Gentoo systemd, Ubuntu 26.04), mkinitcpio's `sd-encrypt`; and any volume the booted system opens under systemd; Ubuntu's ZFS keystore on dracut (26.10's "ZFS + encryption", volume `K`) | crypttab's key field `/backshot1/keys/disk-passphrase:LABEL=mybig512`, option `keyfile-timeout=30s`; `/etc/crypttab.initramfs` for `sd-encrypt`; a dracut or mkinitcpio drop-in adds the USB modules, ext4 and the drive's own file system.  On mkinitcpio's unified kernel images (presets with `default_uki`), `rd.luks.name`/`uuid`/`options` in the command line mkinitcpio bakes into them (`/etc/kernel/cmdline`, `/etc/cmdline.d/*.conf`) become each volume's `crypttab.initramfs` line and are taken out of that file, in the same `mkinitcpio -P` (below).  Ubuntu's keystore: a dracut module of BackShot1's, `/usr/lib/dracut/modules.d/99backshot1`, puts the drive's key where `systemd-cryptsetup` looks before it asks (below) |
| D | initramfs-tools: Debian, Ubuntu up to 25.04, Mint, MX, Chimera; and on sysvinit (MX, Devuan) any volume Debian's `cryptdisks-early` or `cryptdisks` init script opens after the initramfs | crypttab option `keyscript=/usr/local/lib/backshot1/unlock-key` (`bs1-unlock-key`), the key field left as it was (`none`, or decrypt_keyctl's cache ID); it asks with askpass when the drive's key can't be read, and once a boot found no drive the later volumes ask without waiting again.  Debian's `keyscript=decrypt_keyctl` (MX's installer) is replaced by it, the line's other options kept, so a typed boot asks for each volume instead of once for all; deepin's own (`usec-askpass`) is replaced too; any other keyscript is attended.  A late volume needs the keyscript on the root file system (`/usr/local` not a mount of its own) and `CRYPTDISKS_ENABLE` not off (any value starting `N` or `n`, as the init scripts read it); OpenRC's `dmcrypt`, runit and dinit opening one stay attended |
| E | mkinitcpio's busybox `encrypt`: Arch, Manjaro, Omarchy | a `bs1key` hook, put right before `encrypt` by `/etc/mkinitcpio.conf.d/zz-backshot1.conf`, writes `/crypto_keyfile.bin` only if that key opens the volume |
| N | NixOS (systemd or scripted stage 1) | `/etc/nixos/backshot1-luks.nix`, imported by `backshot1.nix` while it exists, sets each typed `boot.initrd.luks.devices` volume's `keyFile`: systemd stage 1 the same `PATH:LABEL=` form and `keyFileTimeout = 30`; scripted stage 1 a copy its `preOpenCommands` take off the drive (mounted read-only, `norecovery` for xfs), with `fallbackToPassword`; then `nixos-rebuild switch` |
| B | AerynOS: systemd in the initramfs that comes prebuilt with the kernel (it reads no crypttab of the system's), the kernel command line written by blsforme from `/etc/kernel/cmdline.d` | `/etc/kernel/cmdline.d/90-backshot1-luks.cmdline` gives each volume the initramfs opens `rd.luks.uuid=UUID rd.luks.key=UUID=/backshot1/keys/disk-passphrase:LABEL=mybig512 rd.luks.options=UUID=OPTIONS,keyfile-timeout=30s`, OPTIONS those the other `cmdline.d` files already give it (one `rd.luks.options=` for the volume, since the last wins); then `moss boot sync`, and every boot entry on the ESP must carry the key and those options as the last of each; a volume the booted system opens is S's |
| P | booster (PikaOS), its command line rEFInd's `/boot/refind_linux.conf` | booster reads a key file only from inside its image, once, as the volume appears, before the drive is there; so each `refind_linux.conf` line that opens the volume gets `rdinit=/usr/local/lib/backshot1/booster-preinit rd.luks.key=UUID=/backshot1-key.UUID` (and `booster.log=warning` on a `quiet` line).  The preinit makes that key file a FIFO, starts `bs1-unlock-key --booster-run` in the background and execs booster's `/init`; the helper writes the drive's key into the FIFO booster is waiting on (`/run/backshot1-unlock`: `NAME drive`), or ends it empty after 30 s without the drive, and booster asks; no FIFO is ever left for no one to write.  `/etc/booster.yaml`'s `extra_files` gain busybox, the preinit, the script and the record, its `modules_force_load` the USB modules and the drive's file system; each kernel's image is remade (`booster build`) and checked before `refind_linux.conf` is written (below) |
| R | dracut without systemd under OpenRC or runit (Gentoo `gentoo-luks`, Void), GRUB's menu from `/etc/default/grub` (not BLS) | a block at the end of `/etc/default/grub` adds `rd.luks.key=/backshot1/keys/disk-passphrase:LABEL=mybig512 rd.luks.key.tout=30` to `GRUB_CMDLINE_LINUX`; dracut's crypt module probes the drive for the key and tries it before it asks.  BackShot1's dracut module (`99backshot1`, `add_dracutmodules`) adds a pre-mount hook, `bs1-unlock-key --dracut-done`, that marks each volume in `/run/backshot1-unlock` (`drive` when dracut found the key on the drive and it opens the volume).  The images are remade and checked, then `grub-mkconfig`, and every `linux` line of the menu must carry the key.  A volume OpenRC's `dmcrypt` opens later with a key file of its own on `/` is own; any other late one is attended.  New with docs/design/gentoo-finish.md's GF6b: tested by `test_bs1_luks.py` only, its `bs1-qemu.py` rehearsal on `gentoo-luks` waits for that guest's build |
| Z | ZFSBootMenu with ZFS native encryption (passphrase) and no LUKS: `void-zbm-enc`, the ZFSBootMenu guide's install | ZFSBootMenu hooks on the ESP in `EFI/ZBM/backshot1/` (a `load-key.d` hook made from `bs1-unlock-key --zfs`, and a `boot-sel.d` hook), named by `zbm.hookroot=UUID=ESP//EFI/ZBM/backshot1 zbm.wait_for=UUID=ESP` added to `EFI/ZBM/VMLINUZ.EFI`'s embedded command line (below) |
| G | Guix System: GRUB opens /boot's and the store's LUKS1 volume, then the initrd opens it again (`guix15-luks`, Guix's installer's encrypted layout) | `/etc/backshot1/luks.scm`, applied by adopt's `system.scm` while it exists: a boot loader inheriting `grub-efi-bootloader` that writes `EFI/Guix/grubx64.efi` again with BackShot1's script (`cryptomount -k` with the drive's key, else the prompt), `extra-initrd` with the key in a cpio and each volume's `#:key-file`; then `guix system reconfigure` (below) |
| A | non-systemd dracut under systemd, or without GRUB's `/etc/default/grub` (family R's), Alpine's mkinitfs, ostree, deepin with `BS1_DEEPIN_UNLOCK=no` ("deepin 25" above); ZFS native encryption not booted by ZFSBootMenu (no record is written for it); GRUB reading /boot from LUKS, whatever the initramfs is, but on Guix System (G; below) | nothing: the run is attended |

A volume that already opens with no one typing (a key file of its own in the
initramfs, TPM2, FIDO2; on B an `rd.luks.key=` of its own in another
`cmdline.d` file; on P one in `refind_linux.conf`) is left alone (`own`).  The boot loader is never touched,
nor the kernel command line, but for B's `cmdline.d` file and the entries
`moss boot sync` writes from it, S's unified images and P's
`refind_linux.conf` (below); another
`cmdline.d` file is never edited (adopt warns of one with an `rd.luks.key=`:
`--luks-off` leaves it).  Adopt
checks the key with `cryptsetup --test-passphrase` before changing
anything, makes the drive's key file mode 600 (systemd-cryptsetup warns of
one anyone can read; `backshot1 stage` does too), saves each file it
changes in `/etc/backshot1/orig/`, records what it did in
`/etc/backshot1/luks-unlock`, remakes the initramfs as the restore does (B:
the boot entries) and checks the new one; if that fails, it puts everything
back.  Run again, it changes nothing.

**S on mkinitcpio's unified kernel images** (Arch with `sd-encrypt`,
`default_uki` in `/etc/mkinitcpio.d/linux.preset`, systemd-boot; the
Thinkpad, 2026-11-18): `rd.luks.options=` on the command line overrides
crypttab's options, `keyfile-timeout` with them, so before this adopt said
family A.  When those arguments come from the files mkinitcpio bakes into
the images' `.cmdline` (`/etc/kernel/cmdline`, else
`/usr/lib/kernel/cmdline`, then every `/etc/cmdline.d/*.conf`), adopt
instead:

- writes each volume's `/etc/crypttab.initramfs` line: its open mapping
  name (so `root=/dev/mapper/NAME` still matches), `UUID=`, the drive's
  key, and the options the command line put in force with
  `keyfile-timeout=30s` (`keyfile-offset`, `-size` and `-erase` dropped);
- takes `rd.luks.name`, `rd.luks.uuid` and `rd.luks.options` (and `luks.`
  ones) out of `/etc/kernel/cmdline` or the `/etc/cmdline.d` file they're
  in, everything else byte for byte, the original in `/etc/backshot1/orig/`
  (`--luks-off` puts it back exactly and remakes the images);
- runs `mkinitcpio -P` once for both, and checks each remade image: its
  initramfs has the crypttab line, and its `.cmdline` (read from the PE
  section) has no `rd.luks.options`, `.key` or `.crypttab`, nor any
  `rd.luks` argument left.  Otherwise it puts everything back.

The running `/proc/cmdline` keeps the old arguments until the next boot,
so adopt decides from the files (and from its own copy of them in
`orig/`): run again before the reboot, it changes nothing.  The reboot
preflight wants is the same as ever.  It stays family A (nothing changes)
when the arguments come from the boot loader instead (a systemd-boot type 1
entry's `options`, GRUB's `GRUB_CMDLINE_LINUX`, Limine's or rEFInd's
config: on `/proc/cmdline` but in none of those files), from a preset's
own command line (`NAME_cmdline`, `ALL_cmdline`, `--cmdline`), from
`/usr/lib/kernel/cmdline` or a link, when this boot didn't come through a
unified image (no systemd-stub `StubInfo` EFI variable), and for anything
it can't move into crypttab as it is: TPM2, FIDO2 or PKCS#11 options, an
`rd.luks.key=` that isn't the drive's, `rd.luks.crypttab=`, `rd.luks.data=`,
a UUID that isn't a typed volume opened early, a name that isn't the one
the volume is open as, or a `crypttab.initramfs` line the command line
didn't name (it would open in the initramfs once nothing is named).  The
boot loader's own entries stay out of reach because the remake that bakes
crypttab into the initramfs (`mkinitcpio -P`, as the restore's boot stage
runs it) doesn't rewrite them, so the two couldn't land in the same step;
a boot whose command line no longer names the volume, with no crypttab
line for it either, would wait for its root until the emergency shell.

**S on dracut with GRUB's BLS entries** (`GRUB_ENABLE_BLSCFG=true` in
`/etc/default/grub`; Nobara 44, whose installer puts
`rd.luks.options=UUID=discard,x-initrd.attach` on every command line):
adopt takes `rd.luks.options=UUID=...` (or `luks.`) of each volume it
adopts, and no other UUID's, out of `GRUB_CMDLINE_LINUX` and
`GRUB_CMDLINE_LINUX_DEFAULT`, `/etc/kernel/cmdline`, the `options` lines of
`/boot/loader/entries/*.conf`, grubenv's `kernelopts` and dracut's
`kernel_cmdline` (in `/etc/dracut.conf` and `/etc/dracut.conf.d`), the rest
of each file byte for byte and its original in `/etc/backshot1/orig/`, then
remakes the initramfs.  The decision reads those files as well as
`/proc/cmdline`, so a rerun before the reboot changes nothing.  It stays
family A when the volume's crypttab line lacks an option the command line
gave it, and for `rd.luks.key=`, `rd.luks.crypttab=` or an
`rd.luks.options=` for every volume (docs/design/nobara.md, G1).

**S, Ubuntu's ZFS keystore** (Ubuntu 26.10's "ZFS + encryption", the
Thinkpad 2026-11-19; volume HOW `K` in the record).  `rpool` is natively
encrypted with a raw key, `keylocation=file:///run/keystore/rpool/system.key`,
and that file is on ext4 in a LUKS2 volume on the zvol `rpool/keystore`.
Nothing in crypttab or on the command line opens it: Ubuntu's dracut `zfs`
module does (zfs-linux's `4001-dracut-Open-and-mount-luks-keystore.patch`,
LP #2070066), in its pre-mount hook `90-zfs-load-key.sh`, once the pool is
imported, by `systemd-cryptsetup attach keystore-rpool
/dev/zvol/rpool/keystore` with no key file.  Given none, systemd-cryptsetup
first tries `/run/cryptsetup-keys.d/keystore-rpool.key` and asks only when
that's missing or doesn't fit.  Adopt:

- checks that the volume is `keystore-POOL` on the zvol `POOL/keystore`, that
  `POOL` is an encryption root keyed from `/run/keystore/POOL/` with `/`
  under it, that the initramfs is dracut with systemd, and that the `zfs`
  dracut module's `zfs-load-key.sh` opens it with `systemd-cryptsetup attach`;
  anything else is family A, as before;
- writes `/usr/lib/dracut/modules.d/99backshot1/` (module `backshot1`, asked
  for by `add_dracutmodules` in `/etc/dracut.conf.d/90-backshot1.conf` with
  the USB modules and the drive's file system) and
  `/usr/local/lib/backshot1/unlock-key`.  Its pre-mount hook
  `85-backshot1-keystore.sh` (`bs1-unlock-key --keystore`) waits up to 30 s
  for the drive, mounts it read-only and copies the key to
  `/run/cryptsetup-keys.d/keystore-rpool.key`; `95-backshot1-keystore-done.sh`
  (`--keystore-done`), after the zfs module's, marks `keystore-rpool drive`
  in `/run/backshot1-unlock` when the volume is open and that key opens it
  (else `typed`), and removes the key;
- remakes the initramfs and checks each image has the three hooks in that
  order, `systemd-cryptsetup`, the script and the record.

crypttab, the pool and the boot loader are not touched.  The restore makes
the keystore with the drive's key (`--key-file keystore-rpool=...`), and its
boot stage remakes the initramfs with the module, so the restored system
unlocks by itself too.  The random-key swap needs nothing.

**Z, ZFSBootMenu** (ZFS native encryption with a passphrase, no LUKS; the
ZFSBootMenu guide's UEFI install, `EFI/ZBM/VMLINUZ.EFI` with
`VMLINUZ-BACKUP.EFI` beside it).  ZFSBootMenu asks for the boot
environment's encryption root, then kexecs the boot environment's kernel,
whose own initramfs loads the key from the key file `keylocation=file://`
names inside it (the guide's `/etc/zfs/zroot.key`).  So only ZFSBootMenu's
prompt has to go, and nothing in the pool changes: no property, no dataset.
Adopt:

- checks `keys/disk-passphrase` against every encryption root that asks
  (`zfs load-key -n -L file://...`), and the running boot environment's key
  file against it: the same bytes, or one newline at the end of either (as
  libzfs reads a passphrase file, and as bko-holt's restore checks it).
  Either failing stops adopt with nothing changed;
- writes two hooks in `EFI/ZBM/backshot1/` on the ESP.  The `load-key.d`
  hook is `bs1-unlock-key --zfs` with the record's values at its top
  (ZFSBootMenu's own initramfs has no `/etc/backshot1`).  It waits up to 30 s
  for the drive, mounts it read-only (`norecovery` for xfs), runs
  `zfs load-key -L file://.../keys/disk-passphrase ROOT` and unmounts.  It
  never fails: without the drive, or with a key that doesn't fit,
  ZFSBootMenu asks as before.  The `boot-sel.d` hook carries what happened
  over the kexec: `bs1.zbm=ROOT:drive` (or `:typed`) on the booted kernel's
  command line, written into ZFSBootMenu's own per-boot-environment command
  line cache just before ZFSBootMenu reads it;
- adds `zbm.hookroot=UUID=ESP//EFI/ZBM/backshot1 zbm.wait_for=UUID=ESP` to
  `VMLINUZ.EFI`'s `.cmdline` section with objcopy, the way ZFSBootMenu's
  `zbm-kcl` does it (byte for byte the same image, checked on the v3.1.0
  release, but for objcopy's timestamp).  It installs binutils if objcopy
  is missing.  The original is saved in `/etc/backshot1/orig/`.
  `VMLINUZ-BACKUP.EFI` is never touched: it stays the attended way in.
  `zbm.wait_for` names only the ESP, never the drive: for a device that
  isn't there, ZFSBootMenu waits until a key is pressed.

The ESP comes back file by file under the same FAT volume ID (`mkfs.fat
-i`), so the restored image finds its hooks, and the restored boot
environment's initramfs is remade with the restored key file; nothing needs
adopting again.  It stays family A (nothing changes) when a boot
environment's encryption root has `keylocation=prompt` (its initramfs would
ask again), or the running boot environment isn't under it; when an
encryption root with no boot environment has `keylocation=prompt`; and when
the image is signed, has quoted arguments, or has a `zbm.hookroot=` or
`zbm.wait_for=` of its own; one that was family Z is put back first.  A
`VMLINUZ.EFI` replaced since adopt (a ZFSBootMenu update, which drops the
two arguments) is the original from the next adopt on, and an ESP whose
volume ID changed gets its pair rewritten.  `--luks-off` puts `VMLINUZ.EFI`
back, removes the hooks and their directories, and remakes nothing; it
changes nothing unless the recorded ESP is mounted where adopt found it,
and keeps `/etc/backshot1` when a file can't be put back.  ZFS native
encryption without ZFSBootMenu (the initramfs's own ZFS code asks) is
attended, as before, and adopt writes no record for it.

**P, booster** (PikaOS 4 on LUKS, `pika-bootstrap.sh --luks`; booster
0.12.1, Pika's fork).  booster's init opens the volume that
`rd.luks.name=UUID=NAME` names as soon as the disk appears; its
`rd.luks.key=UUID=PATH` is a file in the image, read once then (the
`PATH:UUID=` form, a key on another device, isn't built), and when it is
missing, empty or doesn't fit, booster asks.  It reads no crypttab, runs no
hook before the root is mounted, and its `/init` is its own binary.  The
backup drive comes seconds after the internal disk, but a FIFO waits for
it: booster's read blocks until a writer closes it.  Adopt:

- checks that `refind_linux.conf`'s first line (rEFInd's default) names the
  volume by `rd.luks.name=UUID=NAME` (as it is open now) or `rd.luks.uuid=`,
  that no line has an `rdinit=` of its own (one with an `rd.luks.key=` of
  its own is `own`), and that `/usr/bin/busybox` is there with the applets
  the preinit and the helper need (`--list`: `ln mknod sh cat mount umount
  mkdir rmdir rm mkfifo sleep grep findfs timeout`); anything else is
  family A, as is booster without `refind_linux.conf`;
- writes `/usr/local/lib/backshot1/booster-preinit` (busybox `sh`: it links
  the applets `bs1-unlock-key` needs under `/backshot1-bin`, makes
  `/dev/null` (the kernel's `/dev` has only `console` before booster mounts
  devtmpfs, and busybox `sh` starts no background job without it), runs
  `bs1-unlock-key --booster-fifos`, starts `bs1-unlock-key --booster-run` in
  the background, removes the FIFOs if that hasn't said it started within
  3 s, and execs `/init`) and `/usr/local/lib/backshot1/unlock-key`,
  and adds to `/etc/booster.yaml` (the original in `orig/`) `extra_files`'
  busybox, both scripts and the record, and `modules_force_load`'s
  `usb_storage`, `uas`, `sd_mod`, `xhci_pci` and the drive's file system
  (those the kernel has as modules: booster has no modprobe in the image);
- remakes each kernel's image as the restore does (`booster build --force
  --kernel-version K /boot/booster.img-K`) and checks every one has the
  preinit, busybox, the script and the record, and loads those modules;
- only then writes `refind_linux.conf`: on each line naming the volume,
  `rdinit=` and `rd.luks.key=` (and `booster.log=warning` where `quiet` would
  hide booster's warnings) before the closing ` ---`.  An image without the
  preinit wouldn't boot from such a line, so `--luks-off` puts
  `refind_linux.conf` and `booster.yaml` back before it remakes the images;
  if the check fails, everything is put back.

At boot the helper waits for booster's `/run` (booster moves it into the
booted system, with the mark), then up to 30 s for `LABEL=mybig512`
(busybox `findfs`: booster makes no by-label links), mounts it read-only
(`norecovery` for xfs) and writes the key into the FIFO.  Booster's read
of a FIFO ends only when its last writer closes it, so the helper never
leaves one unwritten: without the drive, or when booster hasn't read the
key within 600 s, it opens the FIFO read-write (which never waits), removes
it and closes it, so a waiting booster reads nothing and a late one finds
no key file, and both ask; a deadline 60 s past the drive wait does the
same should the drive's mount hang, and whatever the helper leaves when it
ends goes too.  Evidence: the mark `NAME drive`, unless this boot's kernel
log has booster's "password in keyfile ... was unable to unseal" or
"reading password:".  PikaOS's `booster.yaml` sets no
`mount_timeout`, and this booster then waits for the root for ever (its
images' `booster.init.yaml` has no `mounttimeout`), so a typed boot without
the drive has no time limit after the 30 s wait.  `.bak` and
`.dpkg-bak` copies of older images lack the preinit; adopt warns of them.
The restore puts back `refind_linux.conf`, `booster.yaml` and the scripts
with the tree and runs `booster build` per kernel in its chroot, so the
restored images carry the preinit too.

**G, Guix System** (docs/design/guix.md, "guix15-luks"): /boot and the
store are inside the LUKS1 volume, so Guix's GRUB asks first and the initrd
asks again.  Adopt:

- writes `/etc/backshot1/luks.scm`, a procedure `system.scm` applies to the
  configuration while the file exists: its boot loader inherits
  `grub-efi-bootloader`, runs Guix's own installer and then
  `/etc/backshot1/grub-image`, which writes `EFI/Guix/grubx64.efi` again
  with the same GRUB's `grub-mkimage`: a memdisk script that searches for
  the drive by label, `cryptomount -k (DRIVE)/backshot1/keys/disk-passphrase
  -u UUID`, else `cryptomount -u UUID` (the prompt), records which in
  `EFI/Guix/backshot1.env` (`save_env`: what `bs1-verify --unlock` reads),
  sets the prefix to the one Guix's image had (`(cryptouuid/HEX)/@/boot/grub`:
  an image with a memdisk says `(memdisk)/boot/grub` whatever `-p` says)
  and reads Guix's `grub.cfg`;
- puts the drive's key in `/etc/backshot1/luks-key.cpio` (mode 600), which
  `extra-initrd` names, and gives each volume `#:key-file
  "/backshot1-luks.key"`, so the initrd opens it with no prompt once GRUB
  has (by the drive or typed);
- reconfigures with root's own `guix` (the one `guix pull` updates, before
  the system profile's: bs1-common), and checks the image, every
  `grub.cfg` initrd line, the cpio and the running system's initrd.

Without the drive the passphrase is typed once, at GRUB.  The restore
brings the image back with the ESP and the cpio with /, and the new LUKS1
header (made with `--key-file cryptroot=disk-passphrase`) opens with the
same bytes, so nothing needs adopting again.  `system.scm` and the LUKS
step load `/etc/config.scm` with `primitive-load`, never `load`, which
takes a compiled copy from Guile's cache that another Guix may have made
("record ABI mismatch").  A volume the initrd doesn't open, a boot loader
other than `grub-efi-bootloader`, an `extra-initrd` of the configuration's
own, or / and the store on different file systems are family A.

**GRUB with /boot inside LUKS** (`GRUB_ENABLE_CRYPTODISK=y`, no separate
unencrypted /boot: Manjaro's installer puts /boot on the LUKS1 root,
2026-11-20).  GRUB itself asks for that volume's passphrase before Linux
starts, and nothing adopt writes reaches GRUB; the key file the installer
builds into the initramfs (`/crypto_keyfile.bin`, opening the root and swap
a second time) only spares a second prompt, so those volumes look `own` to
crypttab and the initramfs.  When the file system holding
`/boot/grub/grub.cfg` (or `/boot/grub2/grub.cfg`) is on an open LUKS
volume, and this boot's `LoaderInfo` EFI variable, if any, names GRUB (a
`grub.cfg` left behind by an install that boots by systemd-boot doesn't
count), adopt records family A, "GRUB asks for the passphrase of NAME
before Linux: /boot is inside LUKS", and changes nothing; the preflight
and phase 1 say `UNLOCK=attended` with that reason from the running system
whatever the record says (one written before this said `own`), so `cycle`
refuses the run and it goes in the attended block (below).  A separate
unencrypted /boot is as before.

**Testbed only,** like the fixed host key: with the drive and the laptop
together, anyone can read the disk.  Never on a release image, nor a machine
outside the testbed.  `backshot1 adopt --luks-off` (`bs1-adopt --luks-off`)
puts the files back and remakes the initramfs (B: `moss boot sync`);
`BS1_LUKS=no` skips the step.

The preflight and phase 1 check the drive's key against every volume, and
say how the system unlocks, `UNLOCK=`:

- `drive`: the drive's key opened every typed volume at this boot (the
  journal's key-device mount for S, B and NixOS's systemd stage 1,
  `/run/backshot1-unlock` for D, E, R, S's Ubuntu keystore and NixOS's
  scripted stage 1, and
  `bs1.zbm=ROOT:drive` on `/proc/cmdline` for Z, whose volumes are the ZFS
  encryption roots that ask; `backshot1 unlock` shows it);
- `own`: every volume opens by itself;
- `attended`: someone types at boot (family A, GRUB reading /boot from
  LUKS, a system adopted before this, or one not rebooted since adopt);
- `none`: nothing encrypted.

Phase 1 writes it to the baseline's `unlock.txt`, and `verify` then checks
that each volume the drive opened before the backup was opened by the drive
at the restored system's boot too, not typed.  Boots without the drive wait
30 s before the prompt.

## Attended runs go first, in one block

A run whose `UNLOCK=` is `attended` (family A, or a library backup made
before unlocking from the drive existed, which has no `unlock.txt`) needs the
person once: at the restored system's first boot.  So does an ostree run's
rollback visit.  The backup is of the running, unlocked system, and the
reboot into the stick asks for nothing.  So when a session has several runs
to do:

- Do every attended run first, one after another, while the person is there;
  the unattended runs follow.
- End the block on a system that needs nobody: restore an unattended backup
  from the library (or start the first unattended run) before the person
  leaves.  A restored system left at its unlock prompt stops every later run,
  since the next one starts from it.
- When an attended restored system hasn't answered SSH a minute or two after
  its reboot, send the person a push notification to type the passphrase, so
  nobody has to watch the screen through the restore.  An `UNLOCK=drive`
  system reboots like any other; if it isn't back after 5 min, it is at its
  prompt (the drive's key failed): push then.
- To bring an old library backup of a LUKS install into the unattended
  order: restore it (typed, once more), `backshot1 adopt`, reboot, and take a
  new backup.

The same order holds for BackShot2's runs on the A100 (its tier 3).

**The waits of an attended run.**  `to-stick` waits 420 s for the stick
(`BS1_WAIT_STICK`) and `wait-host` 600 s for the restored system
(`BS1_WAIT_HOST`): too short while a person boots the stick by hand (F12)
or types a GELI or LUKS passphrase at a loader.  When the run is attended
both wait 1800 s instead.  The driver takes it as attended when
`BS1_ATTENDED=yes`, or when the controller's state directory holds
`attended`: the last phase 1 there printed `UNLOCK=attended`, or phase2
restored a run whose baseline (the controller's copy of its record, which a
run with its repository on the drive doesn't have) says `attended`.  A later
phase 1 or phase2 of an unattended run clears it; `BS1_ATTENDED=no`
overrides it.  `BS1_WAIT_STICK` or `BS1_WAIT_HOST` set to seconds wins over
all of these.  The driver says when it waits the longer time, and why.
`cycle` and `cycle-offline` refuse attended runs and keep the unattended
waits (`BS1_ATTENDED=no`, unless it is set).

### The Pi that types

A testbed whose conf has `TYPIST` and `TYPIST_SERIAL` has a Raspberry Pi
plugged in as a USB keyboard, and the Pi can type the passphrase in place of
the person.  x13, a100 and g3 each have their own (`root@x13keyboard.local`,
`root@a100keyboard.local`, `root@g3keyboard.local`; their files and set-up:
`typist/`; to press other keys with them: `docs/usb-keyboards.md`).  It types by
itself, by hand and in BackShot1All, in the steps that wait for the installed
system's next boot: `wait-host`, `restart`, `cycle`, `reboot-other`, and `reboot`
of the installed system.

| `BS1_TYPE_KEY` | What the Pi types |
|---|---|
| not set | the drive's passphrase, if the system that restarted had a LUKS volume or an encrypted ZFS pool (from the stick: a LUKS volume only) |
| `drive` | the drive's passphrase, whatever the disk looked like: for ZFS encryption restored from the stick, which the stick can't see |
| `NAME` | the file `NAME` in `~/.ssh/backshot1`, whatever the drive has: for a volume that still has an older passphrase |
| `no` | nothing |

The drive's passphrase is the one in the drive's `keys/disk-passphrase`, which a
restored or newly installed volume opens with (exceptions: the limits, below).
Just before the restart, the driver looks in `~/.ssh/backshot1` for a file named
`*disk-passphrase` or `*-recovery-key` with the same bytes (the first by name,
if several have them), and the Pi types that file.  If there is none, or the drive's key can't be read, the restart goes on,
and the Pi types the backups alone (next); with no backups, nothing.

**Backups** (user, 2027-01-02).  An old restored system may still have an older
passphrase.  So when the one above was typed twice and no system came up, the Pi
types the next one.

- The conf's `TYPIST_BACKUP` names the files in `~/.ssh/backshot1`:
  `disk-passphrase` (the usual one) and the testbed's own (`a100-disk-passphrase`
  and so on).  A file with the same bytes as one before it in the turn is
  skipped.  So the usual one is the backup where the drive has the older one.
- `BS1_TYPE_BACKUP="NAME NAME"` uses these backups instead; `BS1_TYPE_BACKUP=no`
  uses none.
- Each passphrase is typed twice in a row, then the next one, then again from the
  first.  A boot can have two prompts (GRUB's, then the initramfs's), and the first try can come before
  the prompt is there.  A try that failed (`TYPIST=failed`) isn't one of the two.
- A backup that is missing, unreadable, empty or not printable ASCII is left out,
  and a line on stderr says so.
- A file that `BS1_TYPE_KEY` names gets backups too.  But if that file itself
  can't be typed, nothing is, and a person is asked at once.

- **When.**  `wait-host` sleeps 30 s, then starts its wait.  Where a prompt is
  expected (an attended run, or `BS1_TYPE_KEY` is set), the Pi types 60 s into
  the wait.  Where the system should open by itself (`BS1_TYPE_LATE=yes` says so
  when `BS1_TYPE_KEY` is set), it types after 210 s: in BackShot1All's run of
  2026-12-31 such systems were up within 2 min.  Then it types every 120 s, at
  most 5 times, and 2 more for each backup (`TYPIST_DELAY`, `TYPIST_EVERY`,
  `TYPIST_TRIES`).  These are the earliest times: each try waits for the look for
  the system to end, which took up to about a minute in BackShot1All's run of
  2027-01-01.  Each try is
  Ctrl+U, the passphrase and Enter.  So a boot with two prompts takes two tries.
  Unless `BS1_WAIT_HOST` is set, the wait is then at least 20 min, and 5 min
  more for each backup.
- **`cycle`** goes by the run's own `unlock.txt`.  `none`: nothing is typed.
  `drive` or `own`: late, as above.  `attended`: early; but first it checks, before it
  wipes anything, that the Pi is there and has the key.  If not, it refuses the
  run, as it always did; backups don't count for this check.
- **Never into a system that is up.**  Each try comes after a look for the
  system by SSH, and after a ping and an SSH probe of its name and of the
  address it had before the restart.
- **The right PC.**  Just before `reboot` or `restart` restarts the testbed,
  it looks for the Pi's serial number among the testbed's USB devices.  The
  next `wait-host` types only if the Pi was seen there, at most 15 min
  before.  That record counts once.  If the Pi is plugged into the controller,
  nothing is typed.
- **What it says.**  `TYPIST=typed N` (for a backup, `TYPIST=typed N (backup:
  NAME)`), `TYPIST=failed N WHY` (the Pi or the PC
  didn't take the keys; tried again) or `TYPIST=gave-up WHY`: then a person
  types, and the wait goes on as usual.  If the Pi can't type where no prompt is
  expected, only a line on stderr says so.
- **A typed passphrase isn't a pass for the drive's key.**  `verify` still fails a
  volume that the key should have opened and didn't.  There is one exception: an
  old run that mounts its drive as XFS, with no such XFS there (families D, E, P,
  Z and N, from mybig512).  That volume counts as not checked (`n/a`).
- **The passphrase** goes to the Pi on SSH's standard input, and is in no
  command line, environment, log or state file.  Nor is its hash, by which the
  files are compared; only the file's name is kept.  The file must be printable
  ASCII with no newline.

Its limits:

- It goes by time.  Nothing sees the screen, so nothing knows that the prompt
  is there.  A system that is up with no network gets the passphrase typed into
  whatever its screen shows.
- It types as on a US keyboard, whatever the PC's own keyboard is.  So a prompt
  that reads the US layout gets the right characters, on the A100 with its
  French keyboard too.  A prompt with another layout gets other characters.
- `drive` is the key on the drive at the restart.  A volume made before that key
  was changed, or whose LUKS header was kept from the source (deepin's), may have
  another passphrase.  The Pi opens it only if that one is among the backups.
- A backup doesn't help at GRUB's own prompt: after one wrong passphrase, GRUB
  shows its rescue shell and asks no more.  A person restarts the machine then.
- A boot with three prompts gets the backups, twice each, between its second and
  its third right answer.  The third prompt must allow those wrong answers
  (`BS1_TYPE_BACKUP=no` avoids them).
- The Pi must be plugged into that testbed, and be seen there before the
  restart.  After a restart by hand, a person types.
- Anyone with root on the Pi can type on the PC.
- `wait-install` (AlmaLinux's and CentOS's installers) stays a person's:
  nothing shows when the installer ends, and keys typed into an installer
  could change what it does.
- The FreeBSD lanes have no such look, so nothing is typed there.
- `bs1-d7` has the Pi type late if the lent key didn't open the restored system,
  so that the system comes up and the key is taken back.  The run still fails, as
  the lent key is what it tests.  A `g3-d7.conf` from before 2027-01-01 has no
  `TYPIST`: `bs1-d7 conf` writes it anew.

## BackShot1All

Every row of `bs1-all/rows.json` on the three testbeds at once, one lane per
testbed, each its own queue (docs/design/bs1-all.md; built 2026-12-14).  A
library row restores an old backup (A), then takes and restores a new one in
that boot (B, with `--load-wipes`); a bootstrap row installs from the stick
(I), backs up and restores (R), and most do B too.  A failed step parks its
row and the lane goes on with the next.  It erases the internal disk of every
testbed in its lanes, over and over, so it starts only when the user asks for
it.

The driver is `bs1-all/bs1-all` (python3's standard library), on the
controller: **Bigfoot** (`linux-og`, user m; the user's word, 2026-12-14),
or the Mac.  It runs nothing but `backshot1 --on LANE STEP`, and ssh only
for a bootstrap's inputs (the enabled hosts of `testvm/hosts.json`, never
Bigfoot) and the REST store's free space: `df` of the store's directory on
Bigfoot itself, through Chopin from anywhere else.  It keeps the controller
awake: `systemd-inhibit --what=sleep:idle --mode=block` on Linux,
`caffeinate` on macOS; without one (or logind refusing) it warns and runs
on.

**On Bigfoot.**  Everything is Bigfoot's own: the runs
(`~/backotter-work/bs1all/`, each lane's backshot1 state in it), backshot1's
per-testbed locks (`~/backotter-work/backshot1-locks`), the run records
(`~/backotter-work/backshot1-runs`) and the keys (`~/.ssh/backshot1`).
Locks are per controller; across controllers each lane holds its testbed's
claim on Chopin (README, "Testbeds") from its start to its end, so the Mac's
`backshot1` refuses every step that changes that testbed.  The words that
only look aren't refused, but their ssh tries can make a stick refuse
Bigfoot for a while: while the run lives the Mac runs none on its lanes, not
even `where`.  It runs from Bigfoot's `og1/`/`og2/`
branch head once this work is on origin (the user pushes main, Bigfoot
merges `origin/main`, clean).  It takes no farm claim (it uses no farm
host but Chopin's testbed claims), but Bigfoot's link and REST server carry every lane: no
`sync-hosts`, image round or vm work starts on Bigfoot meanwhile (OtterGrind
included).  "Only Chopin talks to Bigfoot" still holds for every other
machine.  By hand, once, before the import:

1. `~/.ssh/backshot1` on Bigfoot (0700): `id_ed25519`(`.pub`),
   `known_hosts`, `ssh_host_ed25519_key`(`.pub`) as on the Mac (the same
   files: one login key and the pinned host key `bs1-thinkpad`; copy them
   by hand, never through a farm host's disk), and `rest-password`: the
   `bs1` login's password, printable ASCII, no newline, 0600 (the server
   keeps only its bcrypt in `/etc/restic-rest-server/htpasswd`, so it comes
   from where the user keeps it).
2. m@Bigfoot reaches `m@chopin.local` (and the other enabled hosts, for
   bootstrap inputs) by ssh with BatchMode; m on Bigfoot has `sudo -n`
   (the import reads the root-only files of mybig512's copy, there on
   Bigfoot, through it; until 2026-12-14 it read the drive on Chopin, with
   m's `sudo -n` there).
3. Debian packages: `libarchive-tools` (bsdtar), `iputils-ping`,
   `net-tools` or `iproute2`, `openssh-client`, `python3`, and
   `libnss-mdns` with avahi for the `.local` names (`bs1-all check` looks
   up `chopin.local` and, for a bootstrap row, hosts.json's enabled hosts,
   without connecting; an ssh_config `Host` entry with its `HostName` does
   too); `systemd-inhibit`
   comes with systemd.  From an ssh login logind refuses m's block
   inhibitor ("Interactive authentication required", seen on cinqcent
   2026-12-14), and the driver then warns and runs on.  Bigfoot is a server
   that doesn't suspend by itself, so that is fine; to have the inhibitor
   anyway, the user (root) adds `/etc/polkit-1/rules.d/50-bs1-inhibit.rules`
   returning `polkit.Result.YES` for `subject.user == "m"` and the actions
   `org.freedesktop.login1.inhibit-block-sleep` and `...-block-idle`.
4. `bs1-all check` until it lists nothing missing but (when a row wants it)
   `mybig512-disk-passphrase`: only the import copies that file, so before
   the import check may not list nothing.
5. Then the import (below), then `bs1-all check` until it lists nothing
   missing, `dry-run`, the tools dir, `start`.

**The lanes** (`bs1-all dry-run` on 2026-12-14, rows.json `8182f9a9c695`):

| lane | rows | est. | what |
|---|---|---|---|
| x13 | 14 | 559 min | 12 library (Vanilla and KaOS attended), Kubuntu and pearOS bootstraps |
| a100 | 35 | 955 min | all library, the old runs from mybig512 (3 attended first) |
| g3 | 10 | 575 min | TUXEDO's library run and 9 bootstraps |

11 rows are `waiting` and skipped: 9 whose OS branch isn't merged, RHEL
and FreeBSD (its own lane, run by hand: bs1-all.md, "The FreeBSD block";
"FreeBSD: the a100-bsd lane" above).  Typed waits aren't in the
minutes.  Rows with a typed boot (`attended`, `unlock` attended or
`first_boot_typed`) come first in each lane, put there by the driver
(stable: rows.json's order otherwise; "Attended runs go first"); `dry-run`
says how many, and at which ones a person types, not the Pi.

**Before a start.**

- The library: `bs1-all/bs1-import-library --dry-run`, then without
  `--dry-run`, on Bigfoot.  It copies each `import: copy` row's
  repository from mybig512's copy (`--source [HOST:]DIR`, by default
  `m@bigfoot.local:/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1`,
  read only) to the REST server, through the REST protocol, byte for
  byte, and checks it (`--check structure`, or `read-data`, with
  `~/backotter-work/bko-bin/linux-arm64/rustic-bko` on Bigfoot, `linux/` on
  an amd64 source host; `--rustic` names another).  A source on the
  machine it runs on (its own name, `localhost`, or a bare `/DIR`) is read
  there with `sh -c`, no ssh (Bigfoot has none to itself); from any other
  controller it would ssh to Bigfoot, which CLAUDE.md leaves to Chopin.
  The copy's `keys/` and every `repo-password` are root's, so it reads
  them through `sudo -n` (`--sudo auto`, it says so; `--sudo no` never).
  It records each run on the controller in
  `~/backotter-work/backshot1-runs/SERIAL/RUN` with its `repo-url`, and
  mybig512's passphrase in `~/.ssh/backshot1/mybig512-disk-passphrase`.
  The dry run from the Mac on 2026-12-14 (source: the drive on Chopin)
  found all 44 runs (142.8 GiB); the one on Bigfoot at 16:13Z that day
  (source: the copy) found them too, every one already in the store
  (`store=same`, nothing to upload) with its record there, and
  mybig512's passphrase the same.
  It never deletes, and runs again safely (a partial copy is resumed).  A
  library row with no record parks at `lane.start`; the two `import: none`
  rows (KaOS on x13, TUXEDO on g3) take theirs from the testbed's drive by
  `save-run` at the lane's start.
- The tools: one directory holding `bko-holt` (HoltTest2's static build of
  main's head: the promoted holt-bin of 2026-12-12 predates TUXEDO's, KaOS's
  and Peppermint's support), `rustic-bko` (the promoted one) and their
  `SHA256SUMS`.  `start --tools DIR` copies it into the run; each lane's
  start stages that copy on its drive (`backshot1 --on LANE stage
  RUNDIR/tools`), and `requeue --restage` stages a newer one.
- `~/.ssh/backshot1/rest-password` on the controller (missing on the Mac
  on 2026-12-14).
- `bs1-all check [--lanes ...] [--only ROW...]` lists in one list what the
  controller lacks: tools (bash, ssh, scp, python3 3.9+, ping, libarchive's
  tar, arp or ip, sha256sum or shasum, df) and keys (above; `rest-password`
  when a conf has `BACKUP_REPO`, `mybig512-disk-passphrase` when a row
  needs it), with notes (`LANE-disk-passphrase` for typing a bootstrap's
  boot, keep-awake, nss-mdns, where the store's df runs, the state dirs).
  It asks no testbed; `start` refuses while it lists anything.
- `bs1-all dry-run [--lanes ...] [--only ROW...]` prints the check, every
  lane's steps as backshot1 commands and the rows that have no record yet;
  nothing runs.  A cycle row whose run's record here says attended in
  `baseline/unlock.txt` shows `A.cycle: PARKED: ...`: cycle refuses that
  run, so the driver parks the row there, before cycle runs (such a row
  wants mode steps, as lib-gnomeos-x13's).
- The user's part: each testbed on its PSU, lid open, its USB Ethernet in,
  its stick in one of its own ports (never a hub), no other USB stick,
  nobody else's session on them; the controller on power (Bigfoot's UPS).  Then they type a
  passphrase when a push asks (an old library run's is mybig512's, a
  bootstrap's the testbed's own; about 7 on a100, 8 on x13, none on g3), and
  boot a stick (F12; g3: Esc as the stick leaves) when a lane shows no
  system.

**Start and watch.**

    cd testvm/realworld/backshot1/bs1-all
    ./bs1-all start --tools ~/backotter-work/bs1all/tools-STAMP   # prints RUNID=...
    tail -n 20 ~/backotter-work/bs1all/latest/journal
    ./bs1-all status          # or --json

`start` refuses while any driver is alive, then starts one apart from the
shell and returns.  The state is `~/backotter-work/bs1all/RUNID/` (`latest`
points at the newest): `run.json`, `rows.json` and `tools/` as started,
`confs/` (each lane's mybig512 conf), and per lane `state.json`, `journal`
and `logs/`.  The journal is one line per step: time, lane, row, step,
status (`START`, `OK`, `FAIL`, `PARKED`, `WAIT-USER`, `NEED-PASSPHRASE`,
`TYPED`, `CONTINUE`, `ALL-DONE`), detail.  Watch it with grep and tail, never
read it whole.  `NEED-PASSPHRASE` is a typed boot not back 90 s after its
reboot: push the user.  On a lane with a Pi that types (all three: "The Pi
that types", above), `TYPED` says that it typed, and `NEED-PASSPHRASE` comes only
once it can't or gave up.  For AlmaLinux and CentOS (`I.wait-install`) it comes 6 min
into the installer, which runs first, 6 to 20 min, and can't be seen from
here: type when the screen asks, and never restart the machine because the
screen stands still.  `WAIT-USER` (the question is in `LANE/WAIT-USER`) waits
for `bs1-all continue LANE go|park|retry`: a lane that shows no system, or
a verify whose only differences are the row's `known_diffs`.

**Park, fix, requeue.**  A parked row gets a High-effort fixer at once
(docs/design/bs1-all.md, "Fix policy").  Then `bs1-all requeue ROW [--from
A|B|I|R] [--restage]` puts it first in its lane's queue, taken anew from
rows.json; `bs1-all park ROW [--reason TEXT]` sets a queued row aside;
`bs1-all stop [LANE]` stops at the next step boundary, never in a step,
and `bs1-all resume` goes on from the state.  A row whose `unlock` is
`mybig512-label` runs with the lane's drive relabelled `mybig512` (its key
mybig512's), so the old run unlocks as it did; the next row that wants the
drive's own label gets it back, and each lane ends on its own label with
`hold off`.  A row whose `unlock` is `mybig512-xfs` needs the stick's key
partition instead, a small XFS labelled `mybig512` (`backshot1 key-part`):
docs/design/bs1-all.md, "The key partition", has the steps.  Without one, the
drive is relabelled for that row too, and the lane's Pi types.

**Installers started by kexec** (AlmaLinux, CentOS: `bootstrap.kexec_result`
in rows.json).  The script ends by booting the installer in the stick's
place, and the installer restarts the machine by itself.  So `backshot1
bootstrap ... --kexec` first sets the stick's switch to "internal" (g3) and
deletes a BootNext still pending, and `backshot1 wait-install ROWID --result
MARKER` takes the place of `reboot` and `wait-host`: it waits for the
installed system, or for the stick again, and passes only when the one new
`backshot1/bootstrap/ROWID/install-*/RESULT` on the drive is MARKER
(docs/design/bs1-all.md, "b. backshot1's new steps").  A row interrupted in
`bootstrap` is parked and never installed again by itself; let the installer
end before anything else, then `wait-install` by hand, with `BS1_STATE` the
lane's `bs1-state/`, says how it did.

**The holds.**  `backshot1 hold on` right after each wait-host, before
verify: a sleep inhibitor, the sleep targets and the distros' updaters
masked for the boot, in `/run` (a reboot undoes it).  An updater at work is
waited for, never stopped.  Systemd is PID 1's name, never
`/run/systemd/system`, which KaOS's dinit makes (2026-12-14); with no
systemd, `HOLD=none`.

**Rehearsed** (2026-12-14): `bs1-qemu.py --load-wipes` ("Rehearsal",
below) on `alpine324-uefi` and `ubuntu26-luks`.  Its first runs stopped at
"planning the restore": load's `--json` plan refused the run's
`repo-password` in its 755 directory (`key_file_unsafe`), nothing erased.
bs1-restore gives that plan private copies of the key files since 3a772ac4,
and both then passed.  Not rehearsed yet: `bs1-all` itself on hardware, and
`bootstrap --kexec` with `wait-install` on a real machine, or for AlmaLinux.
CentOS's passed in QEMU (2026-12-14, docs/design/centos.md, `BS1_KEXEC`).

**A restore redone in the same boot.**  `bs1-restore` run again in the
stick boot of an earlier restore (it wrote the disk and a later step, the
comparison say, failed; or the copy itself failed) erases that restore
first, from load's partition stage, which load's records of this boot
would otherwise skip.  Two refusals of load's lead there, each only when
it is the plan's one problem: the text plan's kept LUKS2 headers
(`holt/src/load/keptwipe.rs`, any backup that kept them), and, with
`--load-wipes`, the `--json` plan's `remake_after_restore`
(docs/design/holt-json.md, J19: a restore began on the disk this
session, and assemble or format would make it anew with no partition
stage first), or its `other_snapshot`: that restore was of another
backup.  (Without the option `bs1-restore` stops there, as load copies no
backup over another, and nothing has been erased; so it does with it over
files copied by hand, for which load names no snapshot.)  Then
`bs1-restore` plans `load --only partition` too
(`plan-erase.txt`, no `--commit`), checks it as it checks the plan (the
drive, the stick and the bystanders untouched; with `--load-wipes`, a
partition stage to run), and after the serial and mount checks runs
`--only partition --commit`, then `--through restore --commit`, whose
"partition: done already" is then right; load's log has to show the
disk zeroed.  Either way the same stages run after the same wipe.  Any other
problem beside it, in either plan, stops it with "nothing has been
erased".  `--plan-only` stops after `plan-erase.txt` and says a restore
without it erases the earlier one first.  Tests:
`testvm/test2/tests/test_restore_retry.py`, `test_bs1_load_wipes.py`.

## What guards the wipe

- `bs1-restore` wipes only with `--erase-serial` naming this machine's disk.
- Phase 1's `PHASE1_OK` must exist and match `layout.json`.
- The whole backup is read again from the rescue system first.
- The restore plan must not map to or command the backup drive, the stick or
  any bystander (below).
- Exactly one disk has the internal disk's serial, and exactly one
  filesystem the drive's label; the stick is `/cdrom`'s disk, never the
  internal disk.  Nothing on the internal disk may be mounted.
- The stick may be the backup drive, since 2026-12-06: a rescue disk
  (`docs/design/rescue-disk.md`), the Linux image in partitions 1-3 and the
  backups in partition 4, so `/cdrom`'s disk is the drive's.  mybig512 was
  one from 2026-12-06 to 2026-12-13; no testbed's drive is one now, and the
  code stays.  `restore.log` says so ("the stick is the backup drive, ...")
  and its summary line marks the stick "(the same disk)".  The guards
  above treat that one disk as both.
- Any other disk (a second USB stick, a card reader) is a bystander, since
  2026-12-05: it used to stop the restore ("unexpected disks here"), which
  meant unplugging it first.  Now each is logged with its name, size, model
  and serial (`bystander, left alone: ...` in `restore.log`), load gets
  `--only-disk` naming the internal disk, so it may use and write that disk
  alone, and the wipe stops only the volume groups, md arrays and ZFS pools
  that rest on the internal disk (by `on_disk`), never with `vgchange -an`,
  `mdadm --stop --scan` or `zpool export -a` of everything.  A bystander
  with the internal disk's serial still stops it.  `bs1-qemu.py
  --bystander` proves it.  A made-up block device, one with no
  `/sys/block/NAME/device` (the stick's own zram0 swap, ram*, nbd*), is
  no disk at all: neither a bystander nor an unexpected disk, as
  `real_disk` in the stick's `bko-stick-lib` (zram0 was logged as a
  bystander on 2026-12-07).  This needs a staged `bko-holt` whose `load
  --help` lists `--only-disk`; with an older one the three-disk guard
  holds as before ("unexpected disks here: ... (this bko-holt has no load
  --only-disk; unplug them, or stage a newer bko-holt)"), and so does the
  old whole-plan check.
- On the FreeBSD stick none of that: no disks may be present besides those
  three, by D3's rule (`docs/design/freebsd-bs1.md`).

## What's expected to differ after the restore

`bs1-manifest`'s `EXPECTED` list: what a boot changes (`/var`, caches, histories),
the time the backup took, and what `bko-holt` remakes on purpose (the initramfs,
`grub.cfg` and the ESP's loader).  Anything else fails `verify`.

It compares each file's extended attributes as well as its content, owner, mode
and mtime: SELinux labels, capabilities, POSIX ACLs and `user.*` attributes.

These lists excuse the size, mtime and content of a path that was written
again, and one that is new, never its metadata.  An entry that both sides have,
with the same type, and that has another mode, owner, group, label, ACL or
other attribute fails `verify` wherever it is, `/var`, the homes and `/etc`
included, and whatever else of it moved: a restore that got those wrong looks
just so, also where a boot has written to the file since, and until 2026-12-23
the path excused it.  Expected are only changes known to be a boot's or load's
boot stage's, each by what exactly moved: `META_EXPECTED` (journald's journals
made anew, gdm's greeter files to nobody's group, AccountsService's users'
files to 0600, cupsd's two cache directories and, in an overlay,
`printers.conf`, dnf5's log's label, the label of Bazzite's `plasmalogin` home,
systemd-tmpfiles' ACLs on an image never booted, dracut's initramfs 0600,
grub-install's images 0644, and load's own log, 0700 and 0600, over the 0755
and 0644 one of a bko-holt from before 2026-11-22), each with its writer (`plasmalogin`'s isn't known
for sure), and the rules that were there (a label in `/boot` that load's
`setfiles` made the policy's, `/tmp`'s at a first boot, `btrfs.compression`,
the overlays' origins, `fwupd.conf`'s 0640, EasyOS's copies).  A baseline with
`/.autorelabel` in it was relabelled by the boot after the restore, so another
label alone is expected there, but not none or `unlabeled_t`, nor under `/boot`
another type than the policy's there.  Where no such relabel ran, a path in
`/boot` or `/etc/kernel` that had no label in the baseline must have none (user,
2026-12-27), as in HoltTest1's judge.  The comparison counts what it expected
(`metadata: ...`).  In the 122 pairs of manifests kept from 2026-11-16 to
2026-12-21 nothing else had moved, but for the `btrfs.compression` of one Aeon
baseline without flags (below).  A new one is a fault until its writer is
known; then it gets an entry of its own.

What the baseline had and the restored system lacks has a list of its own,
`GONE`, in place of `EXPECTED`: temporary files and caches, databases' side
files, logs rotated out, the modules load's `grub-install` leaves out, and a
few programs' files, by name.  A Steam client that has updated itself since the
backup (its `package/` has another manifest) may also lack the files that are
named for their version or content (`STEAM_VERSIONED`), and any file of its own
that was 0700 may be 0755 (`steam_rewritten`).  A user's journal
(`user-UID.journal`) may be gone only when journald archived it: a new
`user-UID@...` file beside it is the same journal by its creation time
(`user.crtime_usec`), mode, owner and attributes (`journal_archived`).  The
comparison names the two; with no such file the journal is lost, and `verify`
fails.  An empty mount point udisksd made for a drive
(`/media/USER/LABEL`) may be gone, or be new: udisksd removes, when it starts,
those of drives that aren't mounted, and makes one for each drive the desktop
mounts (`udisks_mount_point`).  Anything else that is
gone, from `/var/lib`, `/var/spool` or a home too, fails `verify`.  The systems' own lists
still take what those systems remove.

Two things happen at the first boot of a restore made weeks after its backup,
and the comparison names each:
- flatpak replaces its list of a remote's programs
  (`var/lib/flatpak/appstream/REMOTE/ARCH/COMMIT`) with a newer one.  The old
  list may be gone only when all of it is, and `active` names another list
  that is there (`flatpak_lists_replaced`).
- gpg checks the trust of pacman's keys once a date in `trustdb.gpg` has
  passed.  It writes `trustdb.gpg` and, for an old `pubring.gpg`, that file and
  `pubring.gpg~` too.  They may have changed only while the keyring has the
  baseline's bytes (`trust_checked`).  The manifest can't tell what changed
  inside `trustdb.gpg`: only the strict comparison, before the first boot,
  shows that it came back as it was.

A few files a boot writes again must keep their content (`REMADE`):
`/etc/machine-id`, systemd-boot's `entry-token`, and OpenRC's saved console
keymap and encoding (`/usr/libexec/rc/console/*`, Gentoo's `save-keymaps`).
On Linux Lite (a baseline with `etc/llver`; `LINUXLITE_REMADE`, user,
2026-12-19), each only with its writer in both manifests:
`usr/lib/os-release`, which `prettypatchll.service`'s `sed -i` writes anew
at every boot, and the hicolor `256x256/apps/ubuntu-logo-icon.png` link,
which `etc/cron.hourly/logo` removes and links again; a new mtime only, the
same bytes or target, mode and owner.
On Debian (the source's dump says `debian`), a new Python bytecode file
(`.pyc`) is expected when `xfs_scrub_all.timer` has fired since the backup
(user, 2027-01-02; `scrub_ran`, `scrub_ok`).  Only the 62 files that
`xfs_scrub_all` makes Python 3.13 write count (`SCRUB_MODULES`), each root's,
0644, and only if its `.py` is the baseline's.  Any other new `.pyc`, a new
`__pycache__` directory, and a file changed or gone still fail `verify`.
On openKylin, its overlay uppers are matched as `/etc` and `/var/lib`, and
its own boot writes have their lists (`OPENKYLIN_*`; "openKylin 3.0 SP1"
above).
Some of the ESP is held to its bytes although the rest of it may change
(`KEPT`): on AnduinOS (a baseline with `EFI/AnduinOS/shimx64.efi`) shim,
MokManager and the GRUB signed with the machine's own MOK, in
`EFI/AnduinOS` and `EFI/BOOT`, which the restore keeps and never
reinstalls; on Solus (a baseline with clr-boot-manager's shim or a Solus
kernel) the whole ESP at `/boot`.  A snapshot that only one side has is expected, snapper's or
AnduinOS's Disk Snapshots Manager's (its scheduler runs 2 min after every
boot), and with the manager's, its records' changes too; phase 1 and
`verify` hold both schedulers for their boot.

The manifest has every regular file's inode flags (`FS_IOC_GETFLAGS`), but
compares them only under `ostree/`: elsewhere they are the filesystem's as
much as the file's.  They decide one thing there.  `mkfs.btrfs --rootdir
--compress` (systemd-repart, so openSUSE Aeon's installer) leaves its files
with the compress flag (`lsattr`'s `c`) and no `btrfs.compression` property,
a state no mounted btrfs can make: the kernel writes the property, with the
mount's algorithm, whenever `FS_IOC_SETFLAGS` sets the flag, and removing
the property clears the flag.  So a regular file that had the flag and comes
back with the flag and a `btrfs.compression` of `zstd`, `zlib` or `lzo`, and
no other attribute changed, is expected (12,115 files on Aeon,
aeon-20261121-20261123-131915), and the comparison says how many there
were.  A file that gained the property without having had the flag is not,
nor is any against a baseline from before the flags were recorded.

Where GRUB's core image names /boot/grub's LV by UUID,
`(lvmid/VG-UUID/LV-UUID)` (Gentoo with / on LVM, as on the A100),
phase 1 records each EFI binary's embedded ids in the baseline's
`lvmid.txt`, and `verify` checks that every one is now the restored LV's
`lvs -o vg_uuid,lv_uuid` (the restore's `lvmid-after.txt`), as HoltTest1's
ht1.sh does.

The btrfs subvolumes (GF3, docs/design/gentoo-finish.md; the A100's OpenRC
run had a nested `/srv` subvolume nothing checked): phase 1 records each
btrfs filesystem on the internal disk, its mounts and `btrfs subvolume list
-a` (nested ones and those nothing mounts too, each read-only or not) in the
baseline's `btrfs-subvolumes.txt`, and `verify`, on every system, ostree's
too, records them again (`btrfs-subvolumes-after.txt`) and compares the set
by path and read-only flag, never by ID (`btrfs-subvolumes-compare.txt`).
Each filesystem is found by where it is mounted.  Only what the backup
reached counts: a subvolume under one of the baseline's mounts of it
(Timeshift's, at the top level outside every mount, are not), and never one
a snapshotter owns, under a `.snapshots` directory, under
`timeshift-btrfs/`, or under whatever is mounted at `/.snapshots`
(AnduinOS's `@snapshots`), which may come and go between phase 1 and
`verify`.  A subvolume missing, new or with its read-only flag changed
fails `verify`; a filesystem `--reformat` remade isn't compared.  A
baseline from before this (every backup on mybig512 until GF3) has no
record: `verify` says it skips the check, and passes or fails on the rest.
So far tested by `test_bs1_btrfs_subvols.py` only (a missing nested
subvolume, a baseline without the record); no rehearsal has run it yet.
That's a check on the whole trip, `bko-holt`'s boot stage and the live backup
included; SticTest1 is what tests `rustic-bko` itself, inode flags too.  A
baseline taken before this has no attributes, and only the rest is compared.

### Before the first boot: the strict comparison

`verify` comes after a boot, so it has to excuse what a boot may change.
`phase2` compares once before any (`bs1-manifest --strict`): when its diff with
the backup has passed, and before load's boot stage, it takes the manifest of
the restored tree and compares every column with the baseline's, none of the
lists above applied.  The restore's record is `strict.txt`, and
`manifest-restored.tsv` if anything differed.

The btrfs snapshots that load makes only after its boot stage aren't there yet.
`bs1-restore` compares them with the backup before load's stage `close` (names, types, sizes,
owners, modes, times, extended attributes), and its log names each one as the
same, different, missing or not compared.  Any but the first fails the restore,
unless the backup hasn't got it.  The record is `restores/STAMP/late/`: `words` and
`differences.txt`.

**It is a check since 2026-12-28** (`STRICT=check` at the top of
`bs1-restore`): any difference, or that it couldn't be made, stops the
restore.  Then the disk is wiped and its files are restored, but the boot loader
isn't redone and no boot is set, so the system may not start: leave the machine
on the stick.  `phase2` ends with what it found and these steps:

1. Look at `strict.txt` and `strict.err` in the run's newest `restores/STAMP/`.
   The restored tree is still mounted at `/mnt/bko-target`.  A line `restored
   wrong` (below) is the restore's fault: mend that, then restore again.
2. Before any new restore, let go of the disk: the last lines have the command
   (`bko-holt load ... --only close --commit`), for a root shell on the stick.
   (`bs1-d7 install` does it by itself.)
3. If the difference is no fault of the restore's, restore again with
   `BS1_STRICT_NOTE=1`, and the options `phase2` had:

       BS1_STRICT_NOTE=1 backshot1 --on x13 phase2 NAME

   It wipes and restores again, with the comparison as a note
   (`bs1-restore --strict-note`), and the log says so; `bs1-d7 install` takes
   it the same way.  Then go on by hand with `reboot`, `wait-host` and `verify`,
   also after a `cycle` or a row that `bs1-all` parked: `cycle` starts from the
   installed system, which isn't up.  There is no way to go on from where the
   restore stopped.

As a note it is printed, again among the restore's last lines, and stops
nothing.  `verify` then reads `strict.txt`: an entry `restored wrong` is a failed
check, and anything else it found, or that it couldn't be made, was left out or
isn't there, is said, again just before the `RESULT`.

The user's condition for the change (2026-12-27) was one clean btrfs run and one
clean ZFS or FreeBSD run, as a false difference leaves a machine that can't
boot.  In these runs neither it nor the layout comparison (below) found a
difference:

- Parrot 7.5, LUKS1 and btrfs, `parrot-7.5-20261227-112214` on g3 and
  `parrot-7.5-20261227-165640` on the A100 (docs/design/parrot.md);
- MidnightBSD 4.1 on UFS, from the FreeBSD stick,
  `midnightbsd-4.1.0-20261228-002911` on the X13 (docs/design/midnightbsd.md);
- MX Linux 25.4, `debian-13-20261225-091458` (docs/design/mx.md);
- Mageia 10 with `--luks`, `mageia-10-20261226-202611`
  (docs/design/mageia.md, "What F21 found");
- LMDE 7, `linuxmint-7-20261227-055550` (docs/design/lmde.md).

MidnightBSD on ZFS (`midnightbsd-4.1.0-20261228-005955`) had no strict
difference, and three in the layout: `objects`, the number of files in a
dataset that isn't mounted, which only the `bko-holt` that restored it recorded.
Both the field and its line in `judge.py`'s `NEW_FIELDS` are on the branch
`fix/bsd-night`, so `bs1-layout` needs no rule.

The source keeps running between its baseline and its backup, a minute or
more, and what it changed meanwhile is no fault.  The snapshot's own metadata
(`rustic-bko ls --json --long`) tells:

- `restored wrong`: the tree isn't as the snapshot has it (never said of a
  file's bytes, which the diff has just compared); an entry that came after
  the baseline has no row there, so all of it is held to its node;
- the running source's, only counted, with ten names: the tree is as the
  snapshot has it, and the snapshot has the entry's ctime or mtime after the
  dump, which comes just before the baseline (for one that came or went, a
  directory's it was in);
- `backed up wrong`: the tree is as the snapshot has it, but nothing had
  changed the entry since the dump;
- `not told apart`: the snapshot doesn't say (an ACL, flag or attribute on
  FreeBSD, whose manifest names them its own way; something gone from `/`
  itself; a listing that ended early).

A line each names what isn't compared: modes, owners and attributes on a FAT,
which are its mount's; the content of a swap file in use and of a UFS's
`.sujournal`, which the kernel writes in place without a new time; the
`btrfs.compression` that a file with the compress flag gains (above);
SteamOS's `bko.overlay-origin` marks, which load's boot stage makes right; the
overlay work directory that load empties on Puppy and EasyOS, and the running
flags it resets on EasyOS; a second boot environment's mount points.  Inode
flags, a directory's size and hard links outside `ostree/` aren't compared
either, and nothing is under `--reformat`, nor for a run without its
`baseline/manifest.tsv`.  ZimaOS has its own check of this kind
(`bs1-zimaos`'s `manifest_exact`).

### After the first boot: the layout comparison

`verify` holds the restored disk's layout to the source's: `bs1-layout` has
HoltTest1's `judge.py` compare the restored system's own dump (`after.json`)
with the run's `layout.json`, field by field: the partitions, LUKS headers,
volume groups, pools, subvolumes and filesystems, what mounts them, the boot
loaders and the firmware's entries.  It gets the restore's `--reformat`, its
`--fit-largest` where load's plan says it fitted the layout, and on a bigger
disk `--grow`.  The attempt's record is `layout-compare.txt`; of a value over
500 characters it has only the part around the first difference, marked
`(cut: ...)`, and the two dumps have the whole.

**It is a check since 2026-12-28** (`LAYOUT=check` at the top of `bs1-verify`):
a difference, or that it couldn't be made, is a `FAIL`, said again just before
the `RESULT`, and the checks after it still run.  Its clean runs on real
machines are the strict comparison's (above).  With `LAYOUT=note` it stops
nothing.

`judge.py` knows what two boots of one virtual machine may differ in.  A real
machine changes more that isn't the layout's, and `bs1-layout` takes that out
of both dumps first, by a rule each (`RULES`), saying which it used
(`allowed: ...`): mounts of other drives, and the dump's warning that they
aren't in the backup; a disk with another kernel name; the
other testbed's names; the firmware's own `UEFI OS` entry, and on FreeBSD the
stick's; the source's own boot entry that the A100's firmware had parked
(hidden, behind a `VenHw(99e275e7-...)` path) while other systems had the disk,
if the same entry is there in use too; the one-shot `BKO restored` entry that
`bs1-restore` makes for the first boot where no entry names a restored ESP;
what a systemd-boot left in the firmware (`LoaderSystemToken`,
`LoaderConfigTimeout`); a source that ran an older kernel or loader than the
one it had installed; a ZFS vdev's other name; a swap with a random key;
VitruvianOS's own GRUB menu, which load makes Debian's (approved for that system:
docs/design/vitruvian.md); BackShot1's own `bs1.zbm=` mark on the command line; a
boot environment that the backup's manifest has no files of, which `verify` then
counts as not checked; the dump's warning of ZFS quotas it couldn't read, where
the source's dump is from before 2026-12-29.  A
rule has its condition, and the same field in any other state is a difference.
A new one is a fault until its cause is known; then it gets a rule, with a test
of what it allows and one of what it doesn't (`test_bs1_layout.py`).  The
storage's differences come first: `verify` prints only the first 40 lines.

A backup kept for months was dumped by the `bko-holt` of its day, and the
restored system is by today's, so a field that the dump gained since is taken
out by a rule too: `ADDED` in `bs1-layout` has each one since 2026-11-16 with
its day (`keyboard` and `time`: 2026-12-07).  A field that the source's
`bko-holt` could have written, or that only the source has, stays a difference.
**A change of `holt/src` that adds a field to the dump adds it to `ADDED`.**
Three rules are for values that a `bko-holt` from before 2026-12-25 had otherwise
(Nitrux and deepin on x13, 2027-01-01).  `key_file_cost`: it didn't record which LUKS2 key
slot crypttab's key file opens, so load gives that slot the cost of the one that
asks for the least memory; only just that cost is allowed.  `initramfs_conf_d`:
it read `MODULES` and `COMPRESS` from `initramfs.conf` alone, not from `conf.d`;
the file comparison checks those files themselves.  `initramfs_keymap`: it
didn't read the packages' `conf-hooks.d`, whose `KEYMAP=y` overrules
`initramfs.conf`'s `n`, so `keyboard.boot_prompt` gives another reason (`why`),
and may no longer say that it is US for want of a map (`us_fallback`); another
layout at the prompt stays a difference.
A FreeBSD UFS's settings (`tunefs`), which older dumps have as `{}`, have a
rule of their own, `ufs_settings`: ACLs that are on after the restore are said
in its line, as `NOTE`.

It needs only the two files, so an attempt that is over can be compared too:

    testvm/realworld/backshot1/bs1-layout RUN/layout.json RUN/restores/STAMP/after.json

with `--reformat MOUNT=TYPE` for each line of the attempt's `reformat`,
`--plan RUN/restores/STAMP/plan.txt` (the IDs load gave btrfs snapshots), and
`--fit-pct PCT` if its `plan.txt` says `fitted with --fit-largest PCT%`.

Of the 80 pairs of dumps kept from 2026-11-16 to 2026-12-21 (on Bigfoot), 54
have no difference.  26 have, 19 of them runs that passed, and none is the
machine's doing:

- a volume group's metadata sequence number one too high, on every system with
  LVM (15; bko-holt until 2026-12-19);
- a LUKS2 header's flags and sequence number (Fedora 45, AlmaLinux, Omarchy;
  until 2026-12-12), its key slots and token (Aeon's first run) or a second key
  slot (Arch, 2026-12-12), a LUKS1 header's iterations (Guix, Manjaro; until
  2026-11-24);
- Void's second boot environment, which came back empty in a run that passed
  (void-20261119-133257; `bs1-backup` refuses such a source now);
- a ZFS dataset's `atime` (Ubuntu 26.10), TrueNAS's hostname, EasyOS's
  `lost+found` and mount options, each gone in the next run;
- the loader at the removable path, shim where the source had GRUB (KDE neon),
  and btrfs's `metadata_uuid` (Omarchy).

No pair is of FreeBSD, SteamOS, GNOME OS or KDE Linux, and none of the clean
runs above has ZFS, a sysupdate image or ABRoot: a difference there may be the
first of its kind.

## Rehearsal

`bs1-qemu.py TEST_IMG GUEST_DIR TOOLS_DIR WORK_DIR` runs these same scripts on a
test guest, as three boots: source, rescue, restored.  `--bios` is for a guest
that doesn't boot by UEFI, `--virtio` for one whose initramfs has no NVMe driver,
`--nic-slot2` for one whose firewall names its network card as vm-run's slot
2 gives it (`enp0s2`: mageia10's shorewall).  `--bystander` attaches one
more USB disk at the rescue boots, 2 GiB, raw (a btrfs labelled
`BKOBACKUP`, an ext4, and an LVM PV of the group `bkobystander` with an
ext4 LV): `bs1-restore` must log it as a bystander, never make it a target,
leave its LV as active as it was, and leave the file's sha256 as it was.
Add 2 to D for it.  `--detach` runs phase 1 as `phase1 --detach` does
(`bs1-backup --detach`, its exit file polled, `RUN=` from the output's
end); `--ssh-drop` with it starts phase 1 through a connection that stays
open and, once phase 1 is backing up, kills that connection's sshd on the
guest (SIGKILL, as a dropped link leaves it): phase 1 must still pass.

**Where to run one.**  On any amd64 farm host that caches the guest, not
just Chopin and Cinqcent, where the rehearsals below ran by habit.  Place it
with `testvm/pick-host`.  Its `--guest` checks that the guest is in the
host's cache (`vms/GUEST/*.qcow2`; a small host caches only the published
guests, so a guest still unpublished is found only on its builder), and its
`--reserve` checks the work dir and memory against the host's ceiling:

    H=$(testvm/pick-host --reserve D 6 --guest GUEST)        # from ~/git/backotter

D is the work dir's peak: the guest's overlay, the USB drive with the
repository, the restored internal disk and the stick's copy (kinoite44
peaked at 10.3 GiB, so `--reserve 12 6`; alpine324-uefi at 1.9 GiB, so `--reserve 4 6`).
M is 6 because the VM gets 6 GiB.  A rehearsal under a small host's ceiling
(9 GiB of RAM disk, 10.1 GiB memory) may add `--class small` to leave the
big pair free.  On H, run it from /mnt/bko-ram under `cmp-run.sh --reserve D
6` with a `WEAR_TAG=bs1:GUEST` and a `--port` of its own:

  - TOOLS_DIR: a directory of your own with `bko-holt` and `rustic-bko`
    side by side (bs1-qemu.py copies `TOOLS_DIR/bko-holt` and
    `TOOLS_DIR/rustic-bko`), copied or linked from the host's
    `holt-bin/linux/bko-holt` and `bko-bin/linux/rustic-bko`, which every
    host holds as the same set.  `~/backotter-work` itself is not one.
  - TEST_IMG: `images/linux/test/*.img` on a host that has one.  The small
    hosts have no `images/` yet (until the image fan-out, img-speed I8), so
    copy one from Chopin or Cinqcent (`scp` host to host) and compare their
    SHA-256 before the run.

On a LUKS guest the harness's USB drive (`BKOBACKUPA`) stands in for
`mybig512`, and the guest's passphrase goes into its
`keys/disk-passphrase`.  When adopt sets up unlocking from the drive, the
source also runs adopt a second time (nothing may change), boots with the
drive and nothing typed (`UNLOCK=drive`), boots without it (the prompt must
come, and is answered), then boots with it for the backup; the restored
system boots with the drive and nothing typed, and once more without it.
`--luks-typed` answers the guest's own first boot on the serial console
(`--luks-monitor`: on the keyboard, for Omarchy's Plymouth),
`--strip-embedded-key` first takes a guest's built-in key file away so it
asks (`gentoo-systemd`, `chimera-uefi`), and `--luks-off` checks that
`bs1-adopt --luks-off` puts every file back.  A ZFS guest's `zfs-passphrase`
counts too: family Z (`void-zbm-enc`) runs the same boots with
`--luks-typed` (ZFSBootMenu asks at the source's first boot), and the files
compared include the ESP's `EFI/ZBM`.  Family G (`guix15-luks`, `--virtio --luks-typed`:
Guix's GRUB asks at the source's first boot) too: OVMF connects only the
devices QEMU's bootorder names, so on a boot that gives the internal disk
a bootindex the drive gets the last one, as a laptop's firmware connects
its USB disks; a boot by the NVRAM's entry has no bootindex and OVMF
connects everything.

Passed on 2026-11-09: Ubuntu 26.04 and Fedora 44 (UEFI), Devuan 6 (OpenRC, and
`bs1-adopt` alone on plain sysvinit), Alpine 3.24, Artix (dinit and s6), Void
(musl), AerynOS and NixOS 26.05; on 2026-11-11, Kinoite 44 (ostree, on both
hosts, with its rollback booted); on 2026-11-12, Chimera (`chimera-uefi` and
`chimera-zfs`, FreeBSD's userland, on both hosts) and Gentoo (`gentoo`, the
Thinkpad's OpenRC install in small, on both hosts, with GRUB's embedded
lvmid that of the restored vg0/root).  Artix's OpenRC and runit editions have no
guest.  On 2026-11-13, unlocking from the drive, on Cinqcent: `ubuntu26-luks`
(family S, Ubuntu's dracut; with `--luks-off`), `omarchy` (E, Limine and
Plymouth), `chimera-uefi` (D, Chimera's port of initramfs-tools) and
`gentoo-systemd` (S, `rd.luks.uuid` on the command line), the last two with
`--strip-embedded-key`, and `alpine324-luks` (`own`: left alone).  Debian's
own initramfs-tools has no LUKS guest yet.  On 2026-11-20, Ubuntu 26.10's "ZFS + encryption"
(`ubuntu2610-zfsenc`, `make-ubuntu.sh --uefi --zfs-enc`; family S, the
keystore's dracut hooks; `--luks-typed --luks-off`) on Cinqcent, run
`ubuntu-26.10-20261120-022116`: every boot with the drive opened
`keystore-rpool` with its key, the restored one too, and without it the
prompt came after the 30 s wait.  On 2026-11-14, Garuda (`garuda`,
GRUB on btrfs with snapper's 4 snapshots restored as shared ones, dracut
through `dracut-rebuild`, the source booted by the firmware's own entry for
its fallback loader; on both hosts) and BigLinux (`biglinux`, `--virtio`,
btrfs with Timeshift's snapshot left out and systemd-swap's `@swapfile`,
booted by the `BigLinux` NVRAM entry a Calamares install leaves; on both
hosts).  On 2026-11-24, Guix's encrypted layout (`guix15-luks`,
family G, `--virtio --luks-typed`) on Cinqcent, run
`guix-20261124-154640`: every boot with the drive was opened by GRUB with
the drive's key and the initrd with the cpio's, nothing typed
(`UNLOCK=drive`, the source's and the restored system's), and without the
drive GRUB asked once.  On 2026-11-27, the first on a small host: `alpine324-uefi`
(`--virtio`) on Cage, placed by `pick-host --reserve 4 6 --guest
alpine324-uefi --class small`, run `alpine-3.24.4-20261127-012714`, 25
checks ok.  On 2026-12-02, `chimera` (`--bios --virtio`, SeaBIOS and
i386-pc GRUB) on Cage PASS, run `chimera-20261202-044115`.  On
2026-12-14, `--load-wipes` (BackShot1All's B half; bko-holt 0.2.6, holt-bin
`25848b09`): `alpine324-uefi` (`--virtio`) on Cage, run
`alpine-3.24.4-20261214-091952`, 26 checks ok, and `ubuntu26-luks`
(`--luks-typed`, family S) on Cinqcent, run `ubuntu-26.04-20261214-090938`,
37 checks ok; each restore's plan said the partition stage wipes the disk
(`will_erase`), and the restored LUKS system opened by the drive's key.

Every rehearsal also runs the preflight, and checks that the snapshot is named
`/mnt/bs1-src` and keeps a file's real access time.  On an ostree guest
(`kinoite44`) the restored rollback then boots, pointed at by a `default` key
in grubenv (bootupd's `grub.cfg` ignores `grub2-reboot`'s `next_entry`), and
`bs1-verify --boot` checks it, then the default again, with grubenv put back
as it was.  The internal disk is the guest's own size.
