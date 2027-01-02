# Restoring from the stick, started at boot

Status: approved 2026-12-06 by the user with every recommendation (D1-D8).
The restore half of stick-backup.md and stick-backup-boot.md: same stick,
same partition 4, same console. It adds one command, `bko-stick-restore`,
and a way to start it at boot. It changes neither how backups are made nor
what they hold.

## Today

`bko-stick-backup` writes the backup to the stick's partition 4
(`BKOBACKUP`, btrfs), in `backups/machines/<install-id>/`. That folder holds
`repo/`, `layout.json`, `layouts/`, `logs/` and `README.txt`. The GRUB menu
and the console menu (item 5) can start a backup.

Nothing starts a restore. The only way is README.txt's steps, typed in the
stick's shell:

1. Mount `LABEL=BKOBACKUP`.
2. Put the password in a file in RAM.
3. Run `bko-holt load ... --map nvme0n1=/dev/nvme0n1 --erase /dev/nvme0n1
   --only-disk nvme0n1 --repo ... --snapshot latest:/mnt/bko-src
   --archiver rustic-bko`, which prints the plan.
4. Run it again with `--through restore --commit`, then with
   `--through close --commit`.

That's four long commands to type exactly, with a password file to make by
hand. On 2026-12-06 the user booted the SanDisk to restore its Alpine backup
and found no option for it in either menu.

## What the user does

1. Boot the PC from the stick. At the GRUB menu, pick **Restore this PC
   from this stick**. Or pick a rescue entry, then **6) Restore this PC from
   this stick** in the console menu. (Since boot-menu.md, 2026-12-11: GRUB's
   top item and console item 6 are **Restore this PC**, which finds backups
   on this stick or any other disk; see "Offered only when the stick holds a
   backup" below.)
2. The screen names the backup it found for this PC: hostname, OS, the date
   of the newest backup, and its size. The person may pick an older backup
   instead.
3. Type the backup's password.
4. The confirm screen names each disk it will erase (model, size, serial,
   and what is on it now) and what goes onto it. Type `ERASE` to go on.
5. It restores, sets up the boot loader again, and says PASS or why not. On
   PASS: take the stick out and press Enter. The PC reboots into the
   restored system.

## The design

### `bko-stick-restore` (new, stick/layer/usr/local/bin)

It is a script beside `bko-stick-backup`, sharing `bko-stick-lib`. It
drives `bko-holt load` as README.txt does, and does nothing load doesn't
already do.

1. **Guards, before anything is read:**
   - `stick_lock`, so it can't run beside a backup;
   - `one_stick`, the two-stick guard, so the backup it reads is this
     stick's own;
   - partition 4 exists and holds `backotter-backup.json`.

   Otherwise it refuses, writes nothing, and says why.
2. **Mount partition 4 read-only (D5)**, at `/run/backotter/stick-restore/bk`.
3. **Which machine.** Each `machines/*/layout.json` names its disks by
   serial and size. A folder matches when every one of its disks is an
   internal disk here, by serial.
   - One match: that's the machine.
   - Several matches, or none: a numbered list of the stick's machines
     (hostname, OS, newest backup, disks).
   - None matches (a new disk, or a new PC): restoring onto other disks is
     D4.
4. **Which backup (D3).**
   - The default is the newest snapshot whose read-back check passed: the
     one `bko-stick-backup` names, at each PASS, in README.txt ("Checked
     snapshot: ID") and restorable.json (`snapshot`).  A run whose check
     failed, or whose stick was pulled during it, leaves its snapshot in the
     repository; such a newer snapshot is never the default (the review of
     SR1-SR3, 2026-12-06).
   - `o` lists the others (`rustic-bko snapshots --json`) by date, size and
     tags, a newer one marked "not checked".
   - A stick backed up before the ID was recorded keeps the newest as the
     default, with a line that its check can't be confirmed.
   - A snapshot tagged `excluded:PATH` says so: "This backup left out the
     contents of PATH: it comes back as an empty folder."
5. **Password.**
   - Read with `read_password`, which moves from `bko-stick-backup` into the
     lib, with the US-layout note on a VT.
   - Kept in `/run/backotter/stick-restore/pw` (umask 077, RAM), and
     removed on every exit.
   - Checked at once with `rustic-bko snapshots`. A wrong one is asked
     again, up to D7's limit.
6. **The plan.** `bko-holt load` without `--commit`, with `--only-disk` for
   each target where this bko-holt takes it (`holt_has_only_disk`).
   Otherwise the plan is checked for writes to any other disk, as
   `bko-realworld-1a` does. A plan that fails stops it here, with load's
   reason, and nothing written.
7. **The confirm screen.**
   - For each target: `/dev` name, model, size and serial.
   - Its partitions now, with their filesystem types and labels.
   - Where a root filesystem can be mounted read-only with `ro_opts` (no
     journal replay, as ro-boot.md requires), the name of the OS on it,
     from os-release.
   - Then the backup: hostname, OS and date.
   - "Everything on the disks above will be erased.  Type ERASE to go on:"
     (D2). Anything else leaves the disks as they were and goes back to
     the menu.
8. **The restore:** `--through restore --commit`, then
   `--through close --commit`, as README.txt says.
   - Once the first commit starts, Ctrl-C and hangups are ignored, with a
     line saying why: a half-restored disk won't boot.
   - A power cut leaves the disk unbootable. Running the restore again
     starts over from the partition stage.
   - Over a restore from earlier in this boot that load won't go over
     (another backup's, or one whose LUKS2 headers the backup kept),
     `--only partition --commit` runs first.
9. **The check (D8).** With the restored tree still mounted, it compares
   the tree with the snapshot: names, types, sizes, modes, owners and
   mtimes. That uses `rustic-bko diff` against the local path if its flags
   allow a metadata-only compare (SR1 checks), and a small walker in the
   lib if not. Only the differences bko-holt itself makes are expected
   (fstab's UUIDs where the target differs, the restore log), and they're
   listed as expected. Anything else turns PASS into FAIL, with the list.
   The btrfs snapshots that load makes after boot are compared the same
   way, and by their extended attributes, before load's stage `close`
   (live-first.md, slice 11); the result names each one.  What load restores then
   of what no mount of a btrfs showed is only named as not compared
   (unreached-subvolumes.md, section 7).
10. **Logs:**
    - in RAM (`/run/backotter/stick-restore/<stamp>/`);
    - on the restored system, as load writes them today (`/var/log/bko-holt`).

    Partition 4 stays read-only, so the stick isn't written at all (D5).
11. **Exit status** for the console: 0 PASS; 1 refused before any write;
    2 failed after erasing started (the disks may have been erased); 3
    restored and the boot loader set up, but a check after (D8's compare,
    or load's status) failed; 5 restored and checked, but not all the btrfs
    snapshots are there (`RESULT: PARTIAL`, with their names, and whether
    running it again erases the finished system: btrfs-snapshots.md, "When a
    snapshot fails").

### The console (`console`)

It is the same machinery as the backup start (stick-backup-boot.md), made
general:

- `bko.stick-restore` on `/proc/cmdline` starts `bko-stick-restore`, under
  the same rules: once per boot (the same `BOOT_MARK`, so a boot with both
  arguments starts only the first), on the primary console, in the
  foreground. The other console shows "The restore is running on ttyS0".
- **The menu** gets `6) Restore this PC from this stick`, and the prompt
  becomes `Choose [1-6]`. The other images keep `[1-4]`.
- **The result screen:**
  - PASS: "Take the stick out, then press Enter to start the restored
    system.  p: power off   m: menu".  Enter and `p` reboot and power off
    through `/proc/sysrq-trigger` (bash builtins: after a restore bigger
    than RAM, with the stick out, systemctl may no longer be cached), and
    `systemctl` only if that fails.
  - Refused (1): its reason, then `Enter: menu   r: reboot   p: power off`.
  - Failed after erasing (2): its reason, plus "The disk may have been
    erased, and won't start as it is.  Run the restore again (menu item 6),
    or restore by hand: README.txt on partition 4", then the same keys.
  - Restored, but the check after failed (3): "The disk was restored and
    its boot loader set up, but the check after failed.  Read
    compare-unexpected.txt or the log (named above) before trusting it",
    then the same keys.
  - Restored, but not all its btrfs snapshots (5): "To start it, take the
    stick out, then press r", then the same keys; `r` and `p` go through
    `/proc/sysrq-trigger`, as after a PASS.
- **The other console** says "A backup or restore is running on another
  console" while a run started from a menu holds the stick lock.

### GRUB entries (make-img.sh)

They go after the two backup entries, before the firmware's:

- "Restore this PC from this stick": the plain rescue line plus
  `bko.stick-restore` (`--id bko-restore`).
- "Restore this PC from this stick (serial console ttyS0)" (`ttyAMA0` on
  arm64; `--id bko-restore-serial`).

The default stays entry 0, and the `bko_entry` test hook is unchanged. The
GRUB pick is not consent. The password and `ERASE` are.

### Offered only when the stick holds a backup (the user, 2026-12-06)

**Superseded for GRUB and console item 6 on 2026-12-11** (docs/design/
boot-menu.md, D2 and OQ3). The restore entries and item 6 become "Restore
this PC" (`bko.restore`): it looks on this stick and on every other disk
with a BackOtter backup partition, so they are always shown, on any stick.
With no backup anywhere it says so and waits for a disk to be plugged in.
`restorable.json` stays, with a new role: the chooser uses it to list this
stick's backup first; GRUB no longer tests it. `bko.stick-restore` (this
stick only) and the refusal in `bko-stick-restore` below are unchanged, for
scripts and tests; no GRUB entry uses it. The rest of this section is the
2026-12-06 design, kept for the record.

No front end offers a restore from a stick that holds no backup. That
covers the GRUB entries, console menu item 6, and bko-rescue's TUI once it
gains a restore screen (rescue-tui.md).

- **"Holds a backup"** means partition 4 is this stick's (it has
  `backotter-backup.json`) and has at least one finished backup: a
  `backups/machines/<id>/` folder with README.txt. README.txt is written
  only after the backup was read back and checked.
- **The flag file:** `bko-stick-backup` writes `restorable.json` at the top
  of partition 4 after each PASS (atomically: `.new`, fsync, rename). It
  holds the stamp and the machine folder. GRUB can test for one fixed
  path; it can't walk folders. Since the one layout (backup-store.md,
  built 2026-12-09) it is GRUB's flag only, its folder
  `backotter/machines/<id>`: which snapshot passed is the `bko-unchecked`
  tag's to say, and bko-stick-restore reads the tag there.
- **GRUB:** the restore entries sit inside
  `if [ -e (STICK,gpt4)/restorable.json ]`. STICK is the booted stick's
  disk, as the ESP menu already finds it for `live-media=` (ro-boot.md,
  "Two sticks"). If GRUB can't read the btrfs or can't tell which disk it
  booted from, the test is false and the entries stay hidden. BIOS boots
  read the ISO's menu; there the test loads `btrfs` from the ISO's
  `i386-pc` modules if they're there, and otherwise the entries stay
  hidden.
- **The console:** item 6 is shown when partition 4 holds a backup. The
  console looks once per menu draw, with partition 4 mounted read-only
  (`ro,nologreplay`), and unmounts it after. So a backup made in this boot
  shows item 6 on return to the menu. Sticks backed up before this change
  have no `restorable.json`: item 6 still shows for them, and their GRUB
  entries appear after their next backup.
- **`bko-stick-restore`:** refuses on a stick without a backup ("This
  stick holds no backups"), with nothing written, however it was started
  (a shell, an old menu, a GRUB entry typed by hand).

### README.txt (bko-stick-backup)

Step 1 becomes: "Boot the machine from this stick and choose 'Restore this
PC from this stick'.  Or, by hand: ..." The by-hand steps stay below, for a
stick whose image predates the restore. Existing sticks get the new text at
their next backup.

### What doesn't change

- **Backups and their format:** partition 4's layout, the repository, the
  tags, `bko-stick-backup`'s checks.
- **Scope:** what the backup takes is what this restores: plain partitions
  (v1), and since 2026-12-09 stacked disks ("Stacked backups" below).
- **The rescue TUI (rescue-tui.md):** it can call `bko-stick-restore` later,
  or replace it once BACKOTTER carries a system.json for partition 4's
  backups (stick-backup.md, "Later").
- **No countdown** before the start, as D4 of stick-backup-boot.md.

## Decisions for the user

| | Question | Recommended | Other choices |
|---|---|---|---|
| D1 | Where the option is | **Both** GRUB entries (plain + serial) and console menu item 6 | Menu item 6 only (an erase is never one GRUB pick away); GRUB only |
| D2 | The word that consents to erasing | **`ERASE`** (not the backup's `YES`, so a habit from backing up can't erase) | `YES`; the last 4 characters of the disk's serial |
| D3 | Which backup | **The newest, with `o` for the older ones** | The newest only |
| D4 | No backup on the stick matches this PC's disks (a new disk, a new PC) | **Offer the stick's machines.** Then: (a) the person picks each target among the internal disks; (b) the plan maps them with `--map`, and with `--fit-largest` where a target is another size (layload.md, "Fitting a disk of another size": the largest partition takes the difference, and load refuses if the data won't fit); (c) the confirm screen also says "This backup was made on another disk (serial ...)" and names any partition the fit resized | Refuse: matching serials only (a new disk needs README.txt by hand) |
| D5 | Partition 4 during a restore | **Read-only.** A restore can't change or harm the backups. Its logs stay in RAM and on the restored system | Read-write, with logs in `logs/<stamp>-restore/` beside the backup logs |
| D6 | After PASS | **Wait for Enter (stick out first), then reboot** into the restored system | Power off; reboot by itself after 60 s |
| D7 | Wrong passwords | **3 tries, then back to the menu** (nothing written) | Unlimited tries |
| D8 | Checking the result | **Compare metadata** (names, types, sizes, modes, owners, mtimes) of the restored tree with the snapshot, without reading the content again (decryption already authenticates every blob it restores) | Also re-read every file's content (about doubles the time); no check beyond load's own |

## Tests

1. **The menu** (test_arm64_image.py's `MakeImgMenu`, both arches):
   - the two restore entries exist, each line its rescue twin's plus
     `bko.stick-restore`;
   - the default and timeout are unchanged;
   - the restore entries are inside the `restorable.json` test, and the
     backup and rescue entries aren't.
2. **boot-test.py:**
   - `MENU` takes `[1-4]`, `[1-5]` or `[1-6]`;
   - the Linux check script sees item 6;
   - `bko.stick-restore` is absent on every normal boot.
3. **stick-backup-qemu.py** (UEFI, entry picked through the `bko_entry`
   hook, typed over the serial console), after a Q21-style backup:
   - **Q25:** from `bko-restore-serial`:
     1. the found backup is named; the password; `ERASE`; PASS;
     2. Enter reboots into the restored guest, which boots;
     3. the D8 compare and Q4's compare both find 0 unexpected
        differences;
     4. partition 4 is byte-identical before and after (sha256 of the
        partition);
     5. exactly one run, though tty1 ran `console` too.
   - **Q26:** menu item 6 after a rescue-entry boot:
     1. a wrong password twice, then the right one;
     2. `no` at the confirm screen: "Nothing was changed", the menu;
     3. the guest's disk is byte-identical;
     4. agetty's restart doesn't start a second run.
   - **Q27:** two guests backed up to one stick. Each guest's restore
     finds its own folder by serial, without a list.
   - **Q28:** a replacement disk (new serial, larger). There's no match, so
     the list, then the second warning. Restored with `--map` and
     `--fit-largest`, it boots, and its largest partition has grown (D4).
   - **Q29:** an older snapshot picked with `o`. The restored files are
     that snapshot's, not the newest's.
   - **Q30:** refusals, each with nothing written:
     - another BackOtter stick plugged in;
     - a stick with no partition 4;
     - a target disk too small for the data (load's fit refuses);
     - three wrong passwords.
   - **Q32:** offered only with a backup:
     1. a fresh stick (no partition 4): no restore entry in GRUB's menu
        (read off the serial console, UEFI and SeaBIOS), no item 6, and
        the prompt reads `[1-5]`;
     2. after Q21's first backup: both entries and item 6 are there;
     3. a partition 4 left half-made by Q9's pulled stick: still none;
     4. `restorable.json` deleted but a finished folder there (an older
        stick): item 6 shows, the GRUB entries don't.
   - **Q31:** a backup tagged `excluded:/home`. The confirm screen says so,
     and the restored /home/<user> is empty, with owner and mode kept.
   - **Q33:** a later backup stopped during its read-back check (QEMU
     killed): Enter restores the last checked snapshot; the newer one is
     offered only under `o`, marked "not checked".
4. **Real hardware:** the Thinkpad, with the SanDisk's Alpine backup (made
   2026-12-06 13:56 UTC with the password the user typed) restored over
   whatever runs then.
   - The user picks the GRUB entry and types the password and `ERASE`.
     This is the only attended step, so it goes first in that day's tests.
   - Then BackShot1's checks: it boots, answers SSH, and D8's compare is
     clean.
   - `bs1-manifest` is compared too where a manifest of that backup's tree
     was taken. If none was, the restored tree is compared with the
     snapshot restored to a scratch directory on another machine.

## Order of work

- **SR1:** `bko-stick-restore`, and `bko-stick-backup` writing
  `restorable.json` after a PASS.
  - `read_password` and the confirm helpers move into `bko-stick-lib`.
  - README.txt's new first step.
  - Check `rustic-bko diff`'s flags against a read-only repository.
- **SR2:** `console`: the second boot argument, item 6 (shown only with a
  backup), and the three result screens.
- **SR3:** make-img.sh: the two entries inside the `restorable.json`
  test, their ids, and the header comment.
- **SR4:** the tests in 1-3, run on the farm (Q25-Q32 under `cmp-run.sh
  --reserve`, big hosts: Q27 holds two guests).
- **SR5:** docs:
  - stick-backup.md's "What the user does" gets the restore;
  - ro-boot.md and rescue-tui.md get one line each;
  - this file's "As built".
- **SR6:** the next Linux image round (the tests digest changes, so Linux
  is retested everywhere), then the Thinkpad run.

SR1-SR3 are source changes, done by High-effort subagents and reviewed.
SR1 is the bulk: a few hundred lines of bash. Most of it is screens around
the `bko-holt load` calls README.txt already makes. SR2 and SR3 are a few
dozen lines each.

## As built (2026-12-06)

SR1-SR5 on main:
- d6b9660c, SR1;
- 5db08c6d, SR2;
- 1054b482, SR3;
- the review and test fixes, 7a43bef2..cae7766d;
- the tests, 169c2650 (Q25-Q33, plus case R);
- the docs, 638880dc.

Changes from the text above:
- **Exit 3:** restored, but the check after it failed. Status 2's text says
  the disk "may have been" erased.
- **The default restore** is the last snapshot whose read-back check
  passed. bko-stick-backup records its ID in README.txt and in
  `restorable.json`. Newer snapshots appear only under `o`, marked "not
  checked" (Q33).
- **After PASS,** Enter reboots and `p` powers off through sysrq, since the
  stick is already out and nothing can be read from its squashfs.
- **The password comes before the choice of backup:** listing snapshots
  needs it.
- **D8** uses `rustic-bko ls --json --long` on both sides, compared by
  `meta_compare` in bko-stick-lib. `diff --metadata` also compares inode
  numbers and ctimes, which no restore can match.

QEMU: every case passed in its last run, on chopin and cinqcent: Q25-Q33,
R, and Q1, Q4, Q14 and Q21-Q24 again. MakeImgMenu passed, and so did
boot-test UEFI and BIOS. GRUB shows the restore entries under both OVMF and
SeaBIOS only when the stick holds a finished backup.

SR6 (2026-12-06/07): round-20261206e built all 7 platforms, PASS, 7
identical holders; Linux backotter-live-linux-dev.20261206.5388afe (with
5388afea, `real_disk`: zram is not an internal disk).

Thinkpad run PASS (Lenovo A100, attended): the stock 5388afe image on a
Gigastone 128 GB stick, nothing injected but SSH keys. The person picked
"Back up this PC to this stick" in GRUB (Alpine 3.24, plain), then booted
the stick again, picked "Restore this PC from this stick", typed the
password and `ERASE`; PASS, and Alpine booted from its restored NVRAM entry
(0028). bs1-manifest: 9,425 files, 0 missing, 0 added, 315 changed, the one
unexpected change the manifest file itself (written after the snapshot).

The slow close stage (205-225 s in QEMU's Q25, ubuntu26-uefi): ~165 s of it
was the boot stage putting back ~28,000 atimes with one `touch` each (every
directory: relatime bumps an old restored atime on the first readdir).
b54f719e moved that into `bko-holt atimes-back` (one utimensat a path):
Q25's close 38 s, PASS. It ships with the next bko-holt promotion.

## Stacked backups (2026-12-09)

A backup of stacked disks (LUKS, LVM, md, btrfs, ZFS; docs/design/
stick-stacks.md) restores through the same screens, with these additions.
The stick-stacks.md "S5 built" section has the details.

- **The list** marks a backup made from a degraded array or pool
  "degraded source: NAME" and a PARTIAL one "PARTIAL: N path(s) not backed up whole".
- **A degraded source** is restored whole when the PC has a disk for each
  missing member.  Each such disk is asked for in the disk menu ("missing
  when the backup was made"), and its partitions are copied from a member's.
  With too few disks, the restore says so and asks for `DEGRADED` before it
  builds the array or pool degraded.
- **Passphrases** are asked before the plan and the `ERASE` screen:
  - A volume whose LUKS2 header the backup kept: the passphrase it had,
    checked against the header (three tries).  It keeps its UUID, keyslots
    and passphrases.
  - Any volume made anew (LUKS1, a ZFS encryption root): the passphrase it
    will have, typed twice.  Enter reuses the one typed last.

  They are held in RAM files (mode 600), given to load by path, and deleted
  at the end.  On a VT the US-keyboard note comes first, once.
- **The confirm screen** lists the encrypted volumes and how each is
  opened.
- **The result screen** names each TPM2, FIDO2, PKCS#11 or clevis enrolment
  to make again, with the command.
- **New options:** `--key-file NAME=FILE` and `--passphrase-file FILE`.
  The second is for test benches: it is tried before asking.
- **Unchanged:** the GRUB and console entries still show only when the stick
  holds a finished backup (until boot-menu.md, 2026-12-11: always shown).

- **Built degraded without fstab's ESP disk (A1, the user, 2026-12-14).**
  When the disk holding the ESP fstab mounts at `/boot/efi` is the one
  missing, a surviving ESP copy that holds this system's loader (or
  `EFI/BOOT`), preferably on a disk of the degraded array or pool, takes
  the vfat UUID fstab names, and load's boot stage mounts it at `/boot/efi`
  (after the D8 compare).  fstab is not edited.  The confirm and result
  screens name that disk and say never to connect the old disk again (two
  filesystems with one UUID).  After load's boot stage the restore makes
  its UEFI boot entry, as load makes the source's (`bko-holt efi-dedupe`,
  then `efibootmgr --create --disk --part --label --loader`), placed in
  BootOrder where the source had it among the entries load makes (the user,
  2026-12-16; review fixes the same day).  Which: the source's entries of
  the missing disk whose loader the copy holds (label, loader, optional
  data; one per loader and data).  An entry is the missing disk's only when
  the dump didn't find its partition, its GPT GUID or MBR signature names
  nothing in the layout or on the machine's disks now but the targets (the
  stick's own among them), its partition has the copy's number, start and
  size, its loader isn't at the fallback path (firmware's own "UEFI:
  SanDisk ..." entries), and it names the first such partition in BootOrder
  (one missing ESP's entries only, as load's lost_esp_target).  Else one
  for the system's loader on the copy, read again after the boot stage
  (shim first, `shim<arch>.efi`, `shim.efi`, any `shim*.efi`; then GRUB, also
  `grub.efi`; then systemd-boot), labelled by its directory and placed after
  load's entries, or first where load's plan puts the system's own first.
  None when the system starts from `EFI/BOOT` only, or the plan keeps no
  entry on purpose (`grub-install --removable`, load's "no boot entry is
  made" notes: Peppermint, ELILO, GNOME OS).  Only on a stick started by UEFI
  with efivarfs read-write, and not when load's plan makes the same loader's
  entry on that partition; otherwise, or when efibootmgr fails, the screens say no
  UEFI boot entry was made, and why.  When fstab mounts another ESP
  (debian13-stack's `/boot/efi2`) and no copy qualifies, nothing moves:
  the boot loader goes there, and the screens say the first boot may stop
  for `/boot/efi` without `nofail`.
  With no usable ESP left at all, the restore refuses before ERASE,
  whatever the boot loader; a loader that is only restored, never installed
  (shim, rEFInd, Limine), needs a copy that holds it.  A BIOS system backed
  up from a stick started by UEFI, its only GRUB disk missing, is refused
  with that reason: make the backup again from a stick started by BIOS.
- **The plan's ESP, whole restores too (the user, 2026-12-16).** Any
  restore, not only a degraded one, is refused before ERASE when load's
  plan installs a boot loader on an ESP directory (`grub-install
  --efi-directory`, `bootctl install`) and mounts no vfat there: the boot
  stage would fail with the disks erased.  Nothing else is looked at, so
  BIOS plans, ESP-less systems, ZFSBootMenu, loaders that come back as
  files and ESPs nothing mounts are never refused by it.
- **Alpine onto NVMe or SD (C1, the user, 2026-12-14).** When a target disk
  is NVMe (or mmcblk) and the restored `/etc/mkinitfs/mkinitfs.conf`'s
  features lack `nvme` (or `mmc`), load adds that word, in place (inode,
  mode, owner, label kept; mtime the edit's), remakes the initramfs and
  says so.  Any other restore leaves the file byte for byte.  The kernel
  command line is not touched; Q40 showed it isn't needed.
- **Atimes of btrfs alias mount points (B1, the user, 2026-12-14).** The
  mount-point directories a btrfs root shows bare inside itself (leap16's
  `/.snapshots/1/snapshot/home` and the like) get the source's atimes back,
  as every other path does.

QEMU (stick-stacks.md has the cells): Q37's dry run, Q40 (round trips),
Q41 (degraded, disk 0 missing included) and Q42 (TPM2 re-enrol) PASS,
on chopin and cinqcent, 2026-12-10 to 2026-12-15 (stick-stacks.md,
"Finish (20261214og1)").
