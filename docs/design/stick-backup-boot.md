# Starting the stick backup at boot

Status: approved 2026-12-06 by the user with every recommendation (D1-D5).  Builds on
`bko-stick-backup` (stick-backup.md, built, shipped in round-20261206,
proven on the Thinkpad); changes only how it is started.

## Today

The Linux image's GRUB menu has three entries: "BackOtter rescue", "(safe
graphics)" and "(serial console ttyS0)".  Each boots to the placeholder
console (`stick/layer/usr/lib/backotter/console`, run by agetty on tty1 and
on a serial console): status, then `1) Shell  2) Allow remote access (SSH)
3) Reboot  4) Power off`.  To back up, the person picks 1, types
`bko-stick-backup`, types the password (twice on a first run) and `YES` on
its confirm screen.  Nothing at boot names the backup.

## What the user does

1. Boot the PC from the stick.  At the GRUB menu, pick **Back up this PC
   to this stick**.
2. The stick boots straight into `bko-stick-backup`: its screens as today
   (what it found, what to leave out if the backup may not fit, the password,
   the confirm screen naming the disks; type `YES`).
3. At the end it says PASS or why not.  On PASS, press Enter: the PC powers
   off; take the stick away.

The same is in the console menu, as item 5, for a stick booted with a rescue
entry (or with "safe graphics", whose screen problems the backup entry
would share).  Since RT13 (rescue-tui.md, "What RT13 built") a rescue
entry's console starts bko-rescue, and the menu is a word away: `menu` in
bko-rescue's shell (its `s` key), and it comes up by itself after the
boot's own backup, when bko-rescue is left, or when it keeps failing.

## The design

### GRUB entries (make-img.sh)

After the three rescue entries, before the firmware's:

- "Back up this PC to this stick": the plain rescue entry's line plus
  `bko.stick-backup`.
- "Back up this PC to this stick (serial console ttyS0)": the serial
  entry's line plus `bko.stick-backup` (ttyAMA0 on arm64).

The default stays entry 0, the plain rescue entry: a stick never starts a
backup unless someone chose it.  Each entry gets an `--id`
(`bko-rescue`, `bko-rescue-nomodeset`, `bko-rescue-serial`, `bko-backup`,
`bko-backup-serial`).  After `set default`, the menu takes one hook:
`if [ -n "$bko_entry" ]; then set default="$bko_entry"; set timeout=1; fi`.
Nothing in an image sets `bko_entry`; the QEMU tests set it at the top of
their stick copy's ESP grub.cfg to pick an entry (UEFI only: a BIOS boot
doesn't read the ESP's menu).  Anyone who can write the ESP could already
change the whole menu, so the hook opens nothing new.

### The console (`console`)

`console` is what agetty runs on every console, and rescue-tui.md keeps
it as the launcher when the TUI lands, so the start goes there, before
anything else it shows:

- **When:** `bko.stick-backup` is on `/proc/cmdline`.
- **Once per boot:** `mkdir /run/backotter/boot-backup` succeeds only for
  the first console to try it, and only once (agetty restarts `console`
  whenever it exits).
- **On one console only:** the kernel's primary one, the last name in
  `/sys/class/tty/console/active` (`tty0` there means tty1).  The serial
  entry has `console=tty0 console=ttyS0`, so both tty1 and ttyS0 run
  `console`.  The other console shows the menu with "The backup is running
  on ttyS0".  bko-stick-backup's own lock would refuse a second run
  anyway.
- **How:** in the foreground on that tty, so it reads the password and
  `YES` from the person.  Ctrl-C reaches it; its signal guard already
  covers the sector-0 restore.
- **The result screen** (from its exit status):
  - PASS: `Enter: power off   r: reboot   m: menu`.
  - Anything else: its last lines stay on screen, then
    `Enter: menu   r: reboot   p: power off`.  No power-off by default,
    so the person can read the reason or open a shell.
- **The menu** gets `5) Back up this PC to this stick`, which runs the same
  thing, and the prompt becomes `Choose [1-5]`.  The other images'
  consoles keep `[1-4]`: bko-stick-backup is Linux-only.
  Since 2027-01-01 items 3 and 4 ask first while a run goes on elsewhere
  (rescue-tui.md, "Reboot and Power off ask first").

### What doesn't change

- **bko-stick-backup itself:** every check, refusal and screen as built,
  the two-stick guard included.  The GRUB choice is not consent: the
  confirm screen and `YES` still are.
- **Scope:** plain partitions only (the spec's v1), the Linux images only.
- **No countdown before the start (D4):** the person just chose the entry.
- **The other boots:** SSH key access, ro-boot's read-only boot (nothing is
  written before `YES`), and the BACKOTTER promise.

## Decisions for the user

| | Question | Recommended | Other choices |
|---|---|---|---|
| D1 | Where the option is | **Both** a GRUB entry and console menu item 5 | GRUB entry only; menu item only |
| D2 | Which GRUB entries | **Plain + serial console** (5 entries in all); safe graphics through the menu item | Also a safe-graphics backup entry (6 entries); one "Back up" submenu holding all three |
| D3 | After PASS | **Wait for Enter, then power off** | Power off by itself after 60 s; back to the menu |
| D4 | A countdown before starting | **None** | "Starting in 10 s, any key cancels" |
| D5 | Keyboard layout for the password | **As today** (the image's US layout), named on the password screen | A `keyboard` key in settings.json (a later change) |

On D5: the restore types the password into a file on the same stick's
console, so one person with one keyboard gets the same characters both
times.  The layout matters only when the password is later typed on
another system.

## Tests

1. **The menu** (test_arm64_image.py's `MakeImgMenu`, both arches):
   - the two entries exist;
   - each linux line is its rescue twin's plus `bko.stick-backup`;
   - the default and timeout are unchanged, and the hook is there.
2. **boot-test.py:**
   - `MENU` takes `[1-4]` or `[1-5]`;
   - the Linux check script sees item 5;
   - `bko.stick-backup` is absent on every normal boot.
3. **stick-backup-qemu.py** (UEFI, entry picked through the hook, input
   typed over the serial console):
   - **Q21:** a first run from `bko-backup-serial`: the password twice,
     `YES`, PASS, Enter powers the VM off. Then Q1's checks and a
     restore. Exactly one run started (one log dir), though tty1 also ran
     `console`.
   - **Q22:** a later run from menu item 5 after a rescue-entry boot: a
     snapshot added; `m` returns to the menu.
   - **Q23:** a refusal at boot (Q6's 4 GiB stick, refused for room): the
     reason, then Enter shows the menu; nothing written.
   - **Q24:** `no` at the confirm screen: "YES wasn't typed", the menu;
     agetty's restart doesn't start a second run.
4. **Real hardware:** after the image round, the user on the Thinkpad
   picks the entry at the GRUB menu and types the password and `YES` at
   the keyboard. This is the only attended step, so it goes first in
   that day's tests.

## Order of work

- **SB1:** `console`: the start, the once-per-boot and primary-console
  rules, the result screen, item 5.
- **SB2:** make-img.sh: the two entries, ids, the hook, the header comment.
- **SB3:** the tests in 1-3, run on the farm (Q21-Q24 under `cmp-run.sh
  --reserve`).
- **SB4:** docs:
  - stick-backup.md's "What the user does";
  - one line each in ro-boot.md and rescue-tui.md (the start comes before
    the TUI).
- **SB5:** the next Linux image round, so the stock image has it (the tests
  digest changes, so Linux is retested everywhere). Then the Thinkpad run.

SB1-SB3 are source changes, done by High-effort subagents and reviewed.
They are small: a few dozen lines of bash in `console`, a dozen in
make-img.sh.

## As built (2026-12-06)

SB1-SB4 and D5's prompt placement: 56503500, 7e37072e, 309003bb, e69b0113,
f5b205e9.  QEMU: Q21-Q24 and every boot mode PASS (stick-backup.md).
SB5: image round round-20261206b, all seven platforms rebuilt and identical
on seven hosts; Linux is backotter-live-linux-dev.20261206.f5b205e.

The Thinkpad run (Lenovo A100, UEFI), that image dd'd over the SanDisk
128 GB that held two earlier backups:

- **The old backups found:** the user picked the entry. The run started
  once, at boot, and refused: the image's tail had taken the old partition
  4's first superblock, and the mirror was found (189cb92c).  Nothing was
  written.  The printed copy-off, run as printed into a tmpfs, gave both
  old snapshots back in 9 s; `check --read-data` passed.  Then the mirror
  superblock was zeroed by hand (the user agreed to lose those backups).
- **Another BackOtter disk:** mybig512 is one now (rescue-disk.md).  The
  firmware started its loader (an older image, no ESP menu) instead of the
  SanDisk's.  That GRUB searched, found the SanDisk's menu, and the user's
  backup entry came up with no `live-media=`.  The guard refused ("another
  BackOtter stick is plugged in: /dev/sda"), nothing written.
- **PASS** with mybig512 unplugged: pinned boot, the user's entry, a first
  run (partition 4 made, a new password typed twice, `YES`), backed up and
  checked by reading it all back, then "Enter: power off".  40 s from start
  to PASS, the typing included.
- Not checked on hardware: the US-layout note's place above the password
  prompt (seen in QEMU on a VT, Q22).
