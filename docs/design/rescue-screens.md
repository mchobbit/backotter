# bko-rescue: the restore screens (mock-ups)

Status: Approved 2026-12-09 by the user as it stands, with that day's answers
(holt-json.md's open questions 36, 37's later step, 38 and 40, and open
question 5's dry-run figures) to be folded in as they are built.  36, 38,
40 and 5's figures are built and folded in (2026-12-09: "Too small for the
data", "Commands", "9. Restore", "Cancel?", "10a. Done", "10b. Failure");
37's later step ("A much bigger disk: grow an LV too") is built
(2026-12-10).  Draft
2026-11-24, revised after review on 2026-11-23 and after the user's decisions
of 2026-11-24.
Mock-ups for RT11 and RT12 of rescue-tui.md.

Every screen of the stick's restore program, drawn at 80x24 with the
widgets of `rescue-tui.md` ("Widgets"), in the flow of `ui.md` ("The stick's
restore program", "Screens") and `stick-config.md` ("Finding the config at
boot").  It adds what was decided in conversation from 2026-11-19 to
2026-11-24 and isn't in those docs yet: the snapshot screen, the password
hint, the recovery key, a help screen per problem, the bug report and its
unredacted Advanced form, the size-mismatch offer, the decision for a
bigger shrink, the grow choice for a much bigger disk, the keyboard
offers, times in the machine's own zone, the Advanced reformat screen and
plain mode's transcripts.  Where a screen
needs something bko-holt doesn't do yet, it says so, and "What the screens
need from bko-holt" lists it for RT10.

The sample machine is `lovelace` (Debian 13, UEFI, GRUB, LUKS), backed up on
22 November 2026 and restored onto a new computer, so no machine on the
stick was backed up from this one.  Its two old disks were a Samsung SSD 870
EVO 500 GB (the system) and a WD Red 2 TB (`/srv`).  The new computer has a
Crucial P3 1 TB, the same WD Red moved over, a Kingston A400 480 GB that
holds someone's photos, and the stick, a SanDisk Ultra 32 GB.  Disks are
named on screen by model, size and serial, as the plan reports them; kernel
names (`sda`, `nvme0n1`) appear only in the command plan and the log, since
the old machine's `sda` and this computer's `sda` are different disks.

## The flow

1. Machine, or Type a location (then "Which machine?" when the repository
   holds more than one and none is known).  The keyboard is US English
   until changed.
2. Network (only when wired DHCP found no route)
3. Repository: the host key and a login where needed, the keyboard offer
   (when the machine's backup names another layout), then the password,
   the hint after two wrong ones, or the recovery key
4. Snapshot
5. Disks: the overview, then a list per old disk.  A disk up to 10 %
   smaller or bigger opens an offer.  A bigger shrink, where the data
   still fits, opens a screen where the user decides.  A disk much bigger
   opens a choice: keep the old sizes, or grow / to fill it.  A disk the
   data doesn't fit can't be chosen.
6. Passphrases (only when the layout has encryption), after a second
   keyboard offer when the machine's start-up prompt uses another layout
7. Resume offer (only when `status` finds bko-holt's work on these disks)
8. Review, with Commands and Advanced
9. Restore, with the log (`l`) and Cancel
10. Done, or Failure

The Keyboard screen isn't a step: it opens from `k` or < Keyboard > on the
first screen, on Type a location, on the keyboard offers and on the
password screens, and goes back to the screen that opened it.

A problem at any step opens its help screen.  Back goes one step up this
list, to the last screen that was shown: screens that were skipped (Network,
Passphrases, Resume) are skipped going back too.  The exceptions: Machine
has no Back, being first; Type a location goes back to Machine, and has no
Back when it came up by itself; "Which machine?" goes back to Type a
location; Restore, Done and Failure have no Back.

## Conventions

- **The grid.**  The canvas is 80 columns by 24 rows, whatever the
  terminal's size; a bigger terminal gets it centred.  Row 1 is the title
  line: `BackOtter rescue` at the left, the screen's name at the right,
  ending in column 80.  There's no step count: Network, Passphrases and
  Resume come and go, so "step 4 of 10" would often be wrong.  Row 24 is
  the key line.  Rows 2 to 23 hold one dialog box, centred both ways.  The
  box is 76 columns wide (columns 3 to 78), with one space of padding each
  side, so text runs 72 columns.  Lists inside the box have their own frame
  and 66 columns of text.  Each mock below is the whole screen, all 24
  rows, blank ones included.
- **The box** has its title in the top border.  In colour it's Whiptail's:
  grey box, blue background, a black shadow one column right and one row
  down.  The shadow is colour only, so the mocks don't draw it.
- **Buttons** sit in a row at the bottom of the box, centred, each in angle
  brackets with the label padded: `<  OK  >   < Back >`.  A button that
  can't be pressed yet isn't drawn greyed: it says why in the body, and
  Enter on it shows that reason again.
- **Focus** is reverse video, with bold, on one list row, field or button.
  Code blocks can't show that, so the first bullet under each mock says
  where the focus starts.  Tab moves it between the body and each button in
  turn; Enter presses what has it; Esc is Back.
- **Choosing from a list.**  In a list of one choice, the choice follows
  the focus: the row with the focus is the one marked `(*)`, and Enter on
  it confirms it, as OK does.  There's no separate Space to select, so the
  row seen is always the row chosen.  (This changes `rescue-tui.md`'s radio
  list, whose Space selects; Space still does nothing harmful.)
- **The key line** lists the keys the screen takes, in plain ASCII in
  every console profile, so it reads even when the box characters don't.
  The keys are arrows, Tab, Enter, Esc, Space, Backspace and letters, never
  function keys or Alt.  Letters work when the focus isn't in a text field;
  in one, they're typed.  Letters are commands only, never a jump to a list
  row, and either case works.  Every button with a letter shows it on the
  key line, the same letter everywhere: `s` Shell, `h` Help, `r` Report,
  `o` Raw output, `c` Commands, `l` log, `v` View it, `k` Keyboard,
  `w` Warnings.
- **Lists** show as many rows as fit; a longer one scrolls with the focus,
  and shows `^ more above` and `v more below` as its first or last row,
  only when there is more that way.  An item of several rows (a disk)
  scrolls whole, and its list is high enough to show any one of them whole
  between the two: the lines under the list give way.
- **Text** wraps at word boundaries to the box's 72 columns.  A long
  word (a path, a serial) never breaks: it goes on a line of its own.  Text
  views (Commands, the log, raw output, the report) never wrap: a long line
  is cut with `>` at the edge, and Left and Right scroll sideways.  The
  text under a list or fields, and a message's or a question's, is never
  cut: where it doesn't fit, it scrolls as a list does.  The focus never
  starts on it.  Tab reaches it, the arrows and Space move it, and Enter
  goes on, without pressing it, to the button the focus starts on, or
  else the first.  On a message's buttons Up and Down move the text too,
  and Enter still presses the button.  Sizes are in GB or TB, decimal,
  with three significant figures, as disks are sold; serials are always
  shown whole.
- **Times** are UTC until a machine is chosen.  From then on they are in
  that machine's own time zone, as its backup recorded it, and always
  carry the zone: `22 Nov 2026 02:00 CET`.  The Machine screen shows each
  row in its own machine's zone.  Logs, file names and the bug report
  stay UTC, marked `Z`.  This is the proposed behaviour (decided
  2026-11-24, with open question 6 left on the fallbacks).
- **Plain words on the screens, technical ones in the text views.**  A
  screen says "backup", "network port", "Copy your files back"; the
  commands, kernel names and snapshot IDs are a key away (`c`, `l`, `o`).
- **Colour never carries meaning alone.**  What will be erased says ERASED
  in words; done stages say `[x]`; problems and failures say "Problem" in
  their title.  An offer with a safe fix (a disk a little smaller) isn't a
  problem, and its title says what it is.
- **Line style.**  UTF-8 box drawing as here, DEC special graphics where
  the console has it (NetBSD, OpenBSD), ASCII elsewhere (see "The ASCII
  fallback").  `L` and `C` on the first screen (Machine, or Type a
  location when it comes up by itself) change line style and colour (D4),
  and `P` there switches to plain mode.
- **Secrets** show as one `*` per character (D8).  The one exception is the
  recovery key's words, shown in clear (see "Recovery key").  Text fields
  take typing and Backspace only (D9).
- **Your backup is safe.**  Every Failure and help screen says, in one
  line, that nothing in the backup has been changed.  bko-rescue only ever
  reads the repository.

## Too small a terminal

Drawn instead of any screen when the terminal is smaller than 80x24, here
an ssh window of 60x14.  It uses only the space it has, so it's 14 rows,
not 24.

```text
 BackOtter rescue

  ┌────────────── This window is too small ──────────────┐
  │                                                      │
  │ bko-rescue needs 80 columns and 24 rows.             │
  │ This one has 60 columns and 14 rows.                 │
  │                                                      │
  │ Make the window bigger, or press p for plain mode:   │
  │ the same questions, one line at a time.              │
  │                                                      │
  └──────────────────────────────────────────────────────┘


 p: plain mode | s: shell | Enter: check again
```

- No focus; the screen waits for a key or a resize.  A resize to 80x24 or
  more draws the screen that was due (D10).
- `p` restarts in plain mode (`--plain`) at the same step; `s` opens a
  shell; Enter measures the window again.
- Below 40x10 it's three plain lines with no box.
- Fed by `TIOCGWINSZ` at start and on each poll tick.

## 1. Machine

The first screen.  The keyboard starts as US English: nothing is typed on
this screen, and by the first password the machine is known, so its own
layout can be offered then (see "The keyboard offer").  This changes
`ui.md`'s "Screens", where Keyboard is step 1.

```text
 BackOtter rescue                                                        Machine


  ┌───────────────────────── Which machine is this? ─────────────────────────┐
  │                                                                          │
  │ The stick knows these machines.  None of them was backed up from this    │
  │ computer.  Pick the one you are restoring.                               │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ ( ) lovelace   Debian 13      newest backup 22 Nov 2026 02:00 CET  │  │
  │  │ ( ) babbage    Fedora 45      newest backup 21 Nov 2026 03:00 EST  │  │
  │  │ ( ) hopper     FreeBSD 15.0   newest backup 18 Nov 2026 01:00 UTC  │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ The one you pick is restored onto this computer, so check the name:      │
  │ it is the computer's name from when it was backed up.                    │
  │                                                                          │
  │ Keyboard: English (US).  k changes it.                                   │
  │                                                                          │
  │       <  OK  >    < Type a location >    < Keyboard >    < Shell >       │
  └──────────────────────────────────────────────────────────────────────────┘


 Arrows | Enter: OK | k: keyboard | s: shell | L: lines | C: colour | P: plain
```

- When a machine on the stick was backed up from this very computer, its
  row ends "backed up from this computer", it has the focus, and the first
  line says so instead.  That's the case of restoring onto the same
  hardware.  Here, on a new computer, no row has it, nothing is chosen at
  first, and OK says "Pick a machine first" until an arrow moves the focus
  onto a row.
- With one machine on the stick it's still shown, so the name is seen.
- Each row's time is in that machine's own zone, from its `system.json`
  (the new `time` section), and says which.  A `system.json` without one
  shows UTC.
- Fed by `bko-holt stick --json` (D11): each machine's hostname, OS,
  `system.json`'s `written` and `sequence`, `dmi.system_uuid` (compared
  with this computer's), the checksum state, its `keyboard` and `time`
  sections, and whether its system.json carries the disk layout (the
  row's `layout`, holt-json.md's open question 18; below).
- A machine whose checksum fails or whose schema the stick doesn't know is
  listed with that reason in words and can't be chosen.
- `s` or < Shell > opens a shell; leaving it comes back here.  `L` cycles
  UTF-8, DEC and ASCII lines; `C` turns colour on or off; `P` restarts in
  plain mode at this step.  They're on the first screen only, so they
  never fire by accident later.
- The boot menu says the same for anyone who can't see the screen: its
  entry "BackOtter rescue, plain text (for screen readers)" starts plain
  mode from the outset.
- < Type a location > opens the screen below.  There's no Back: this is
  the first screen.  Esc does nothing here.
- Over ssh, serial and on Haiku the keyboard line and < Keyboard > aren't
  drawn (see "Keyboard layout").
- Two sticks from one image on illumos: a message box asks for the other
  one to be removed (`stick-config.md`, step 1), with Retry and Shell.
  On Linux (since 2026-12-09) the same box for `bko-holt stick`'s
  two-stick guard (ro-boot.md, "Two sticks"), with bko-holt's reason, and
  a restart from the stick to use when Retry doesn't clear it
  (`strings::two_sticks_linux`, golden `app-two-sticks-linux.txt`).

### No disk layout on this stick

When the machine chosen has a row whose `layout` is `left_out` or
`none`, this comes before the password (holt-json.md's open question 18).
Here babbage's was left out for the stick's room:

```text
 BackOtter rescue                                                        Machine



  ┌────────────────────── No disk layout on this stick ──────────────────────┐
  │                                                                          │
  │ This stick holds no disk layout for babbage: the backup tool left it     │
  │ out, as the stick had no room for it at the machine's last backup (with  │
  │ it, the file was 20.0 MiB).                                              │
  │                                                                          │
  │ A backup can hold its own copy of the layout, and bko-rescue reads it    │
  │ from the backup you choose.  A backup that holds none (one made before   │
  │ backups kept it) can't be restored with this stick.                      │
  │                                                                          │
  │ To keep it on this stick: while the machine still runs, make room on the │
  │ stick, or write a newer image to it, then back the machine up again.     │
  │                                                                          │
  │                    < Go on >    < Shell >    < Back >                    │
  └──────────────────────────────────────────────────────────────────────────┘




 Tab: next | Left/Right: button | Enter: Go on | s: shell | Esc: back
```

- First why, from the row: the code (`stick_full`, `system_too_big`) and
  the whole file's size, or that the file carries none and doesn't say
  why.
- Then what the backup gives.  With a bko-holt that reads a backup's own
  layout (`snapshot_layout` in its api document), the paragraph above.
  Without one: this stick can't restore the machine's disks; restore
  with another stick that holds its layout, or write a newer image.  For
  `system_too_big` no stick can hold it, so it says only: restore with a
  stick that has a newer image.
- Then the advice for that code alone: `stick_full`, make room or write a
  newer image, then back up again; `system_too_big`, no stick can hold
  it, so room won't help; none, back up again with this stick plugged
  in; a code bko-holt doesn't name, nothing.
- < Go on > (Enter) goes to the password: the machine can still be
  chosen, since the backup may hold its own layout.  < Back > (Esc)
  returns to Machine, the focus still on the machine picked.  `s` or
  < Shell > opens a shell, then Machine again.
- A row without `layout` (an older bko-holt) shows nothing here.  The
  Disks screen's `no_layout` problem gives the same advice later.

### Type a location

When the stick's BACKOTTER partition (its settings) is missing or damaged,
or by choice.  Before it's drawn, bko-rescue looks for backups on this
computer's other disks (each filesystem mounted read-only, looking for a
rustic-bko repository), so typing is the fallback.

```text
 BackOtter rescue                                                        Machine
  ┌────────────────────────── Where is the backup? ──────────────────────────┐
  │                                                                          │
  │ This stick can't tell which machine to restore: its BACKOTTER            │
  │ partition, which holds its settings, is missing.                         │
  │                                                                          │
  │ Backups found on this computer's disks:                                  │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) WD Elements 25A3, 4.00 TB: backups of lovelace and babbage     │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Or type the address of your backup, as written on the sheet from when    │
  │ the backups were set up:                                                 │
  │                                                                          │
  │ [                                                                   ]    │
  │                                                                          │
  │ For example:  sftp://nas.local/backotter/lovelace                        │
  │               rest:http://10.0.0.5:8000/lovelace                         │
  │ Keyboard: English (US).  Change it before typing: < Keyboard >.          │
  │                                                                          │
  │                  <  OK  >    < Keyboard >    < Shell >                   │
  └──────────────────────────────────────────────────────────────────────────┘

 Arrows: choose | Tab: next | Enter: OK | k, s: keyboard, shell (not in field)
```

- Focus starts on the list when something was found, else in the field.
  The first lines say why this screen came up (missing, checksum failed,
  unknown schema), or nothing when chosen.  The field starts empty: with
  no settings, nothing could know the address.
- A disk found this way is "the backup drive" from here on, and Disks
  never offers it as a target.
- OK goes to Network if the address needs one and there's no route, else
  to Repository.  A malformed address is answered in the body, in words.
- With no machine known, the repository may hold several.  After the
  password, a "Which machine?" list of the hostnames it has (the Machine
  screen's look, without the "this computer" check) comes before Snapshot;
  with one hostname it's skipped.
- < Shell > is here for a backup drive that needs mounting by hand.
- Nothing listed because the search failed or took too long: the screen
  says so and why, never that there are no backups.  Nothing found, but
  filesystems it couldn't look in: they are named (three, then how many
  more).  Both have < Look again >, which unmounts what the search left
  and searches once more.  An image without the search program says
  nothing, as before (2026-12-22, the user).
- Drawn by itself, as here, it's the first screen: no Back, and `L`, `C`
  and `P` work as on Machine.  Chosen from Machine, it has < Back > after
  < Shell >, and Back goes to Machine.
- No machine is known yet, so there's no keyboard offer: a German keyboard
  set to US English types `&` for `/` (Shift+7), and the address would
  come out wrong.  The keyboard line asks for the layout first.  After
  the password, "Which machine?" makes the machine known, and the keyboard
  offer before the passphrases still applies.
- **Built 2026-12-10** (backup-store.md's review of 2026-12-09, approved
  2026-12-09 by the user: this design, not the two screens first built).
  One dialog, one row per disk that holds a store, the first row chosen
  (`ui::Choose`).  OK, or Enter, takes the address when the field holds
  one and the focus isn't on the list, else the row; a malformed address
  comes back with the focus in the field.  The disk's password screen
  says "The backups on WD Elements 25A3, 4.00 TB are kept in this
  folder", and that each machine there has its own password: the one
  typed is tried on each machine's repository (backup-store.md's open
  question 1), and "Which machine?" ("The password opens the backups of
  2 machines on this disk") lists those it opens, by README.txt's
  hostname, skipped when it opens one only.  It opens none: a wrong
  password, tried again as on any repository.  Plain mode numbers the
  rows (Enter takes the one chosen) and `t` asks for the address.  An
  old stick's folder is read read-only (backup-store.md's open question
  2; built 2026-12-10).

### The backup drive

A machine whose backups bko-backup keeps on a local drive is named by
that drive's file system, not a path (bko-backup.md, "Targets and
repository layout", 2026-12-22): its row's `repository.drive`.  Chosen on
Machine, it goes to this step before the password.  The disks are
scanned as for Type a location (read-only, nothing replayed) and the
drive is looked for by its file system's UUID, else by its label and
serial.  Found: no screen of its own, straight to the password, which
names the disk:

    lovelace's backups are on WD Elements 25A3, 4.00 TB, read without
    being changed, in this folder:
      /run/bko-store/tty1/sdb4/backotter/machines/0b7e3c52-.../repo

"read without being changed" only when its mount is read-only; a drive
mounted read-write before (from the shell) is said to be.  A drive found
by its label and serial, its UUID not the one the stick names, says it
may be a copy or a drive formatted since.  Back from the password is
Machine.

Not found, "The backup drive" says why, with < Look again > (the scan's
mounts released and the disks looked at anew), < Type a location >,
< Shell > and < Back > (Machine):

- it isn't plugged in, or this computer can't read it (one its settings
  give no disk's serial may be in a LUKS container they don't name, being
  from before 2026-12-23: how to unlock one is added);
- it is plugged in, but locked: the LUKS container its settings name is
  here, its file system isn't.  How to unlock it, read-only, from the
  shell, which comes back to a fresh look at the disks (the keyboard
  offer first, as its passphrase is typed there):

      lovelace's backups are on the drive labelled BKO (encrypted, ext4).
      It is plugged in (/dev/sdb1), but locked.

      To unlock it, choose Shell and type these, then its passphrase or
      recovery key:
        blockdev --setro /dev/sdb1
        cryptsetup open --readonly /dev/sdb1 bko-sdb1

  Unlocked so, its file system still not here (it is on an LVM volume,
  which nothing on the stick starts by itself): how to start the group;
- it is plugged in, but the machine's backups aren't on it where the
  stick's settings say;
- it is plugged in, but can't be mounted read-only (bko-store's reason);
- it and copies of it (the same file system UUID) are plugged in, listed:
  unplug all but the one to restore from (bko-rescue never guesses which
  holds the newest backups);
- several drives fit its label and serial;
- this stick has no bko-store (no Look again).

## 2. Network

Only when the repository isn't local and wired DHCP, tried before any
screen, found no route to it.  The images are wired only (decided
2026-11-08).

```text
 BackOtter rescue                                                        Network



  ┌─────────────────────────────── No network ───────────────────────────────┐
  │                                                                          │
  │ lovelace's backups are on nas.local, which this computer can't reach.    │
  │ This stick uses wired networks only: plug a network cable from this      │
  │ computer into your router or network.                                    │
  │                                                                          │
  │  ┌── Network ports ───────────────────────────────────────────────────┐  │
  │  │ Port 1   no cable plugged in                       (enp3s0)        │  │
  │  │ Port 2   cable in, but no address after 30 s       (enp4s0)        │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Wi-Fi can't be used from the rescue stick.                               │
  │                                                                          │
  │        < Try again >    < Set by hand >    < Shell >    < Back >         │
  └──────────────────────────────────────────────────────────────────────────┘




 Tab: buttons | Enter: press | s: shell | Esc: back
```

- Focus starts on < Try again >, which asks every port with a cable for
  an address (DHCP) and shows a gauge of the 30 s wait.  It also tries by
  itself when a cable is plugged in.
- < Set by hand > is a form: port, address/prefix, gateway, DNS server,
  each a text field.
- Once there's a route, it goes on to Repository without a key press.
- Back goes to Machine.  The `repo_unreachable` help screen offers this
  screen as its fix.

## 3. Repository

The repository is where the backups are kept: here, a folder on nas.local.
The screens say "your backups" and name the place.

```text
 BackOtter rescue                                                     Repository



  ┌────────────────────────── The backup password ───────────────────────────┐
  │                                                                          │
  │ lovelace's backups are kept on nas.local, at                             │
  │   sftp://nas.local/backotter/lovelace                                    │
  │                                                                          │
  │ Type the backup password:                                                │
  │                                                                          │
  │ [**************                                                     ]    │
  │                                                                          │
  │ It's the password chosen when the backups were set up, not the           │
  │ password for this computer.                                              │
  │                                                                          │
  │ Keyboard: German (de, nodeadkeys), from lovelace's backup.               │
  │                                                                          │
  │    <  OK  >   < Keyboard >   < Use recovery key instead >   < Back >     │
  └──────────────────────────────────────────────────────────────────────────┘



 Type the password | Tab: buttons | Enter: OK | Esc: back
```

- Focus starts in the field.  Enter tries it: the password goes to a 0600
  file in RAM, and `rustic-bko snapshots --json` runs with
  `--password-file`.  A gauge shows while it works.
- It checks the repository's ID against the stick's (`stick-config.md`,
  "Which copy wins").  A mismatch is the `repo_id_mismatch` help screen,
  never a silent switch.
- The keyboard line says which layout is set and where it came from
  ("from lovelace's backup", "chosen by you", or "the stick's default").
  < Keyboard > opens the Keyboard screen; `k` would be typed in the field.
- < Use recovery key instead > opens the recovery key screen.  Back goes
  to Machine (or Network, when it was shown).
- Before this screen, for sftp: a host key the stick doesn't know is shown
  (below).  Keys only in version 1 (approved 2026-12-09 by the user, built
  2026-12-10): there is no password form for the server.  A server that
  refuses the login is `repo_login_failed` with the "use a key" words, and
  its < Use a key file > opens "Log in to nas.local", one field: the path
  of the private key file that logs in (as the address's user, else
  root), one without a passphrase.  The key is copied 0600 into the
  session's directory in RAM (a key on a FAT stick is 0755, which ssh
  refuses), checked with `ssh-keygen -y -P ""` (a key with a passphrase,
  a public key or another file gets a notice there), passed to rustic-bko
  as opendal's `key`, and wiped when the session ends; OK tries the
  password kept again at once.  An empty field drops it: root's own keys
  only.  The path typed goes in the bug report's strip file; the key's
  bytes go nowhere else.  The keyboard offer comes before the password.

### A server that wants a login

Built 2026-12-22 (bko-backup.md, BB12).  A REST address with a user's name
in it (`rest:https://NAME@nas.local/lovelace`: system.json's, or typed)
gets a screen of its own before the backup password's: "Log in to
nas.local", one unseen field, "Type the server's password:" (golden
`app-rest-login`).

- The address with the password in it (percent-encoded) is `repo-url` in
  the session's directory (0600), one of the secret files: wiped at
  bko-holt's `--wipe-secret` and when the session ends.  bko-holt gets its
  path (`--repo-file`), rustic-bko its text in `RUSTIC_REPOSITORY`.  It is
  never in an argument, a log, the bug report or on the stick, which keep
  the address with the user's name only.
- rustic-bko says no more of a refused login (401) than that nothing is
  there, so it is `repo_not_found` ("no backups at that address"), whose
  words name both, with < Log in again > (golden `app-problem-rest-login`).
- An address without a user's name on a server that wants one ends in the
  same problem, which says to type `NAME@` in it.  A typed address with a
  password in it is still refused.
- Another address drops the login.

### The keyboard offer

Shown once, before the first password is typed (the login for nas.local
when there is one, else the backup password), when the machine's
`system.json` names a layout and it isn't the one set now.

```text
 BackOtter rescue                                                     Repository





  ┌─────────────────────── Keyboard for the password ────────────────────────┐
  │                                                                          │
  │ lovelace used a German keyboard (de, nodeadkeys) when it was backed      │
  │ up.  This stick is set to English (US).                                  │
  │                                                                          │
  │ Switch to German for the password?                                       │
  │                                                                          │
  │ On a German keyboard set to English (US), Y and Z are swapped and most   │
  │ symbols move, so the password would come out wrong.                      │
  │                                                                          │
  │    < Switch to German >   < Keep English (US) >   < Another layout >     │
  └──────────────────────────────────────────────────────────────────────────┘





 Tab: buttons | Enter: press | Esc: keep English (US)
```

- Focus starts on < Switch to German >: the backup's layout is the likely
  one.  Nothing is switched until a button is pressed, and the password
  screen then says which layout is set.  Esc keeps the layout set now.
  < Another layout > opens the Keyboard screen.
- The layout offered is `keyboard.canonical` from the machine's
  `system.json`: the one in use when the backups were set up (`at_setup`,
  when set-up recorded it), else the first of the users' desktop layouts,
  else the system's XKB layout, else the console map.  When the desktop
  had more than one (`de`, then `us`), the body adds "Its desktop also had
  English (US)", and the Keyboard screen lists those first.
- The physical keyboard may not be the old one (a new computer, a laptop
  with another keyboard), so this is an offer, never applied by itself.
- A layout this stick has only without its variant is offered as the
  base layout, with a line: "This stick has German, but not its 'no dead
  keys' variant: the accent keys wait for the next key."  A layout this
  stick can't load at all, or none recorded (an older `system.json`, or
  nothing found at backup time): no offer, and the password screen's
  keyboard line says "English (US).  lovelace's backup names Dvorak,
  which this stick can't load" or "lovelace's backup doesn't say which
  layout it used".  The stick's mapping table decides (open question 11).
- Not shown over ssh (the layout is the ssh client's) or on a serial
  console (the terminal's).  On Haiku, where the stick can't change the
  layout, there's no offer and no < Keyboard >; the keyboard line names
  the backup's layout, so it can be set in Haiku's Keymap preferences.
- Shown once per machine: Back and forward again doesn't repeat it.
  Picking another machine on Machine can show it again, for that one.

### Keyboard layout

The screen behind `k`, < Keyboard > and < Another layout >.  It's no
longer the first screen (it was step 1 of `ui.md`'s "Screens").

```text
 BackOtter rescue                                                       Keyboard

  ┌──────────────────────────── Keyboard layout ─────────────────────────────┐
  │                                                                          │
  │ Which keyboard is this?  Pick the layout printed on its keys.            │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) us              English (US)                                   │  │
  │  │ ( ) de nodeadkeys   German, no dead keys            lovelace's     │  │
  │  │ ( ) de              German                                         │  │
  │  │ ( ) uk              English (UK)                                   │  │
  │  │ ( ) fr              French (AZERTY)                                │  │
  │  │ ( ) be              Belgian                                        │  │
  │  │ ( ) es              Spanish                                        │  │
  │  │ v more below                                                       │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Try it here:  [                                        ]                 │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘


 Arrows: choose | Tab: buttons | Enter: OK | Esc: back, as it was
```

- Focus starts on the layout set now.  The machine's own layouts, once a
  machine is known, come next and say whose they are; then the rest.
- The layout is applied as the focus moves, with each system's own tool
  (`loadkeys`, `kbdcontrol`, `wsconsctl`, `kbd`), so the "Try it here"
  field tests it.  What's typed there is thrown away.  OK keeps it; Back
  and Esc put back the layout there was, and both return to the screen
  that opened this one.
- A layout that can't be loaded leaves the one there was too, here and at
  both offers: it is loaded again when the console has another by then.
  When that fails as well, the message and the keyboard lines name the
  layout the keyboard has now, or say "an unknown layout": a `loadkeys`
  that failed may have changed some of the keys.
- Rows are XKB names (layout and variant), the same names the dump
  records.  The Linux stick compiles any of them with `ckbcomp | loadkeys`;
  the BSD and illumos sticks use their mapping table, and a row it can't
  map isn't listed there.
- Letters don't jump in the list (see Conventions), so pressing `s` for
  Swedish or `l` for Lithuanian can't be misread: those are reached with
  the arrows.
- A default from the stick's `settings.json` waits on D4 (its schema 1 has
  no keyboard key; stick-config.md's "settings.json, and editing by
  hand"); until then the default is `us` (decided 2026-11-24).
- Never drawn over ssh, serial or on Haiku.

### A server seen for the first time

```text
 BackOtter rescue                                                     Repository



  ┌─────────────────────────── Is this nas.local? ───────────────────────────┐
  │                                                                          │
  │ This computer has never talked to nas.local before.  nas.local says      │
  │ its fingerprint is:                                                      │
  │                                                                          │
  │   SHA256:Xm3q9V0b6kTq2r1cJ8YwZ4hL5dN7pF0sA2uE9gK1oRw                     │
  │                                                                          │
  │ To check it, run this on nas.local itself, or ask whoever runs it:       │
  │                                                                          │
  │   ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub                       │
  │                                                                          │
  │ If the two match, answer Yes.  If they don't, something may be           │
  │ pretending to be nas.local: answer No, and nothing is sent to it.        │
  │                                                                          │
  │                     < Yes, they match >    <  No  >                      │
  └──────────────────────────────────────────────────────────────────────────┘



 Tab: buttons | Enter: press | Esc: no
```

- Focus starts on < No >: trusting is never the default.
- Yes goes on (the keyboard offer, then the password); the key is kept for
  this session only.  No goes back to Machine (Type a location when the
  stick knows no machine), where < Type a location > or another machine
  can be chosen; nothing is kept.
- When set-up stored the server's key on the stick, this screen isn't
  shown, and a key that differs from the stored one is a problem screen
  (`repo_login_failed`), not a question.
- **Built 2026-12-10 (approved 2026-12-09 by the user; no fork patch).**
  rustic-bko's ssh checks host keys strictly and never asks
  (`known_hosts_strategy` strict).  Once a session per server, before the
  password, bko-rescue runs `ssh-keyscan -T 10 -p PORT HOST` (20 s at
  most, a gauge "Asking the server"), looks the keys up with `ssh-keygen
  -F` in root's `~/.ssh/known_hosts` (the home the passwd file gives, as
  ssh's own) and `/etc/ssh/ssh_known_hosts`, and shows the screen only
  when neither knows the server.  The fingerprint is `ssh-keygen -l -E
  sha256` of the best key it offers (ed25519, then ECDSA, then RSA), and
  the server file named is that type's.  Yes appends that one key's line
  (`[host]:port` off port 22) to root's known_hosts on the live system
  (RAM), making `~/.ssh` 0700 and the file 0600 if they aren't there; a
  link there is refused.  At the session's end only the bytes bko-rescue
  added are taken out: the file's other lines, its mode and its
  modification time as they were, and a file or `~/.ssh` it made is
  removed.  (A newline it had to put before its line stays if another line
  now follows.)  ssh's UpdateHostKeys (on by default) lets rustic-bko's ssh
  add the server's other keys once it logs in, rewriting the file and
  keeping the one before as `known_hosts.old`: so the record also names
  the server's other keys (ssh-keyscan's) and the lines that held any of
  them before, and the end takes out every line with one of them that
  wasn't there before, and removes a `known_hosts.old` that wasn't there
  before and holds the accepted key (one that was is cleaned the same
  way; review fix, 2026-12-10).  A record of each addition is in the session's directory, so
  a detached restore keeps the key while it runs and a later bko-rescue
  that wipes that session takes it out.  A key the files know for the
  server that isn't one it offers is the problem screen "the server's key
  has changed" (Type a location, Shell, Report, Back to Machine).
  Without ssh-keyscan or ssh-keygen, or no key from the server, nothing is
  shown, and rustic-bko's own refusal is the problem "the server's key
  couldn't be checked", whose Try again asks for the key again.

### After two wrong passwords

```text
 BackOtter rescue                                                     Repository



  ┌────────────────────────── The backup password ───────────────────────────┐
  │                                                                          │
  │ That password didn't open the backups either.  Check Caps Lock, and      │
  │ the keyboard: it is set to German (de, nodeadkeys).                      │
  │                                                                          │
  │ Your hint, saved when the backups were set up:                           │
  │   "the boat's name, then the year we moved"                              │
  │                                                                          │
  │ Type the backup password:                                                │
  │                                                                          │
  │ [                                                                   ]    │
  │                                                                          │
  │ Tries so far: 2                                                          │
  │                                                                          │
  │    <  OK  >   < Keyboard >   < Use recovery key instead >   < Back >     │
  └──────────────────────────────────────────────────────────────────────────┘



 Type the password | Tab: buttons | Enter: OK | Esc: back
```

- After the first wrong password, the same screen says "That password
  didn't open the backups", without the hint lines.  The hint shows from
  the second wrong one on, never before (decided 2026-11-24).  It is
  readable by anyone who has the stick, since two wrong passwords show
  it, so set-up says it mustn't give the password away.
- The hint comes from the machine's `system.json` on the stick (a new
  `password_hint` field, open question 2), or from beside the repository
  when the stick has none.  Without one, those three lines aren't shown.
- < Keyboard > opens the Keyboard screen, and OK there comes back here
  with the hint kept.  Over ssh the line reads "The keyboard layout is
  your own computer's" and there's no button.
- The field is cleared.  No limit on tries; from the third, the body adds
  "a layout with Y and Z swapped is a usual cause".
- rustic-bko's "wrong password" is told apart from other failures by its
  exit and text; each other failure has its own code (see "Problems and
  their help").

### Recovery key

```text
 BackOtter rescue                                                     Repository


  ┌────────────────────────────── Recovery key ──────────────────────────────┐
  │                                                                          │
  │ Type the 12 words printed on the recovery sheet when the backups were    │
  │ set up, in the sheet's order.  After four letters, the rest of a word    │
  │ is filled in for you.                                                    │
  │                                                                          │
  │    1 [harvest  ]      2 [orbit    ]      3 [velvet   ]                   │
  │    4 [candle   ]      5 [noble    ]      6 [tiger    ]                   │
  │    7 [quantum  ]      8 [elbow    ]      9 [ribb     ]                   │
  │   10 [         ]     11 [         ]     12 [         ]                   │
  │                                                                          │
  │ Word 9: ribb -> ribbon.  Space takes it and moves to word 10.            │
  │                                                                          │
  │ The last word holds a check, so most typing mistakes are caught here.    │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘



 Letters type | Space: take the word | Tab: buttons | Enter: OK | Esc: back
```

- Focus starts in word 1.  The fields run across, in rows of three, as
  the recovery sheet prints them (set-up's sheet is to use this order).
- After four letters the completion shows on its own line below the
  fields (`ribb -> ribbon`), never inside the field, so it can't be taken
  for typed letters with colour off or in ASCII.  The first four letters
  of a BIP39 word are unique.  Space takes the completion, or the letters
  as typed when they already make a whole word (`act`, `add`, `zoo`: the
  three-letter words, which are also the start of longer ones), and moves
  on.  Tab keeps its usual job: it leaves the fields for the buttons.
- A word that can't be on the list is named at once: "Word 7 isn't one of
  the recovery words".  Backspace in an empty field goes back a word.
- On OK the checksum is checked before the repository is tried.  It can
  name a word only when it isn't on the list; otherwise it says "The 12
  words don't add up: one is wrong, or two are swapped.  Check each
  against the sheet" (open question 1).
- Each word is shown in clear, not as `*`: the key is read off paper, and
  checking it against the paper matters more.  The words are kept in a
  `Secret` like a password.
- Back goes to the password screen.

## 4. Snapshot

```text
 BackOtter rescue                                                       Snapshot

  ┌───────────────────────────── Which backup? ──────────────────────────────┐
  │                                                                          │
  │ lovelace's backups, newest first:                                        │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) 22 Nov 2026 02:00 CET    61.2 GB   newest       a7f3c901       │  │
  │  │ ( ) 21 Nov 2026 02:00 CET    61.0 GB                3be04d2a       │  │
  │  │ ( ) 20 Nov 2026 02:00 CET    60.9 GB                d1185e77       │  │
  │  │ ( ) 15 Nov 2026 02:00 CET    60.4 GB   weekly       4e6f1d08       │  │
  │  │ ( ) 01 Nov 2026 02:00 CET    59.8 GB   monthly      c03a77b2       │  │
  │  │ ( ) 01 Oct 2026 02:00 CEST   58.9 GB   monthly      5d2e90af       │  │
  │  │ v 8 more below                                                     │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Times are in lovelace's own time zone, Europe/Berlin: CET in winter,     │
  │ CEST in summer.  The newest is usually the one you want.                 │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘


 Arrows: choose | Tab: buttons | Enter: OK | Esc: back
```

- Focus starts on the newest backup, unless it is unchecked (below).
  Each row's snapshot ID comes last, for anyone matching it against a
  log; nothing asks for it.
- Times are shown in the machine's zone, each with its own abbreviation,
  so a summer backup says CEST.  Which zone, in this order: the `time`
  section's `zone`, when the image has zoneinfo for it (the TUI runs with
  `TZ=Europe/Berlin`, for its own process only); else its `posix_rule`
  (`CET-1CEST,M3.5.0,M10.5.0/3`), worked out by the TUI itself; else each
  snapshot's own offset, as rustic-bko stored it (`2026-11-22T02:00+01:00`),
  shown as "02:00 UTC+01:00".  The last line names what is used: "Times
  are lovelace's offset from UTC, as each backup recorded it" in the
  third case.  Open question 6 is on these fallbacks.
- Fed by `rustic-bko snapshots --json`, filtered to the machine's
  hostname (and its install ID tag), or to the hostname picked on "Which
  machine?".  Tags such as `weekly` are shown.  A backup the backup tool
  tagged `bko-unchecked` (its check after the backup failed; holt-json.md's
  open question 22) shows "unchecked" there instead, before "newest", and
  a line under the list says what it means.  One that lacks something
  shows "incomplete" or "degraded" there ("A backup that lacks
  something", below).
- The layout comes from the chosen backup's `system.json` (built:
  holt-json.md's open question 15).  On Disks, once the backup is chosen,
  `bko-holt snapshot-layout` reads it from that backup, the newest too.
  If it differs from the stick's copy (`bko-holt stick --copy` into a
  second file, compared as JSON, then wiped), Disks' first line under
  the disks says "This backup's disk layout differs from the stick's
  copy; the backup's is used."  A backup from before the backup tool
  kept one (`no_system_json`) uses the stick's copy, and the line says
  "This backup holds no disk layout of its own (it was made before
  backups kept one): the stick's copy is used, written 20 Nov 2026 03:00
  CET." (the stick's `written`, in the machine's zone).  But a backup
  tagged `bko-unchecked`, or one at or after the machine's
  `layouts_since` (when its backups began to hold their own), that holds
  none stops on the problem screen "this backup's layout is missing"
  (Back, Report): the stick's copy is another backup's (open question
  22).  A stick's bko-holt that doesn't pass `layouts_since` on (no
  `layouts_since` in its api's `features`: images whose bko-holt is
  older than 385dda00, round-20261206 among them) can't say which
  backups are "since": when
  the machine's row has none, the stick's copy is still used, and the
  line says "This backup holds no disk layout of its own: the stick's
  copy is used, written 20 Nov 2026 03:00 CET.  This stick's bko-holt
  can't say when this machine's backups began to keep one, so this
  backup may have been made since then and lost its own, and the
  stick's copy may be another backup's layout.  A newer image on the
  stick can tell." (open question 32).  A row with `layouts_since` null
  is from a bko-holt that passes the time on (from 26a79e4a), so it gets
  the usual line.  Every other failure is a problem screen, never the
  stick's copy.
  A bko-holt that can't read a backup's own layout (no `snapshot_layout` in its api), or
  a typed address, says nothing.  Until the backup tool exists, every
  backup is from before.
- A machine with one backup still gets this screen, so the date is seen.
- Back goes to Repository, with the password kept.

### The newest backup unchecked

```text
 BackOtter rescue                                                       Snapshot

  ┌───────────────────────────── Which backup? ──────────────────────────────┐
  │                                                                          │
  │ lovelace's backups, newest first:                                        │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) (none: choose a backup)                                        │  │
  │  │ ( ) 22 Nov 2026 02:00 UTC+01:00    61.2 GB   unchecked    a7f3c901 │  │
  │  │ ( ) 21 Nov 2026 02:00 UTC+01:00    61.0 GB                3be04d2a │  │
  │  │ ( ) 20 Nov 2026 02:00 UTC+01:00    60.9 GB                d1185e77 │  │
  │  │ ( ) 15 Nov 2026 02:00 UTC+01:00    60.4 GB   weekly       4e6f1d08 │  │
  │  │ ( ) 01 Nov 2026 02:00 UTC+01:00    59.8 GB   monthly      c03a77b2 │  │
  │  │ ( ) 01 Oct 2026 02:00 UTC+02:00    58.9 GB   monthly      5d2e90af │  │
  │  │ v more below                                                       │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Times are lovelace's offset from UTC, as each backup recorded it.  The   │
  │ newest is marked unchecked, so none is chosen for you.                   │
  │ "unchecked": the check after that backup failed.  Its files may still be │
  │ good, but it may hold no disk layout of its own.                         │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘


 Arrows: choose | Tab: buttons | Enter: OK | Esc: back
```

- holt-json.md's open question 28, the user's design (built 2026-12-07,
  4c472ad1).  When the newest backup is tagged `bko-unchecked`, the
  first row is "(none: choose a backup)" and the focus starts on it.
- Enter or OK there chooses nothing.  The line above the buttons says
  "This row chooses no backup.  Pick one of the backups under it.", each
  time, and the screen stays.
- Every backup stays listed and can be chosen, the unchecked newest too.
  Its tag column says "unchecked", as above.
- The words under the list say "The newest is marked unchecked, so none
  is chosen for you." in place of "The newest is usually the one you
  want."
- When the newest is checked there is no such row, even if an older one
  is unchecked: the focus starts on the newest, as above.
- A machine whose one backup is unchecked gets the row too.
- Plain mode lists the row as 1) and the newest as 2).  Typing 1 says
  the same line and asks again.
- Back from Disks starts on the row again (as it starts on the newest
  otherwise).
- backup-store.md's one layout (approved 2026-12-07, not built) keeps
  "checked" as no `bko-unchecked` tag, so this row stays as it is there.

### A backup that lacks something

```text
 BackOtter rescue                                                       Snapshot

  ┌──────────────────────── This backup isn't whole ─────────────────────────┐
  │                                                                          │
  │ The backup of 22 Nov 2026 02:00 CET:                                     │
  │ - Paths that couldn't be read whole when it was made: 3.  They are       │
  │ missing, or come back without their owner and permissions.               │
  │ - Left out of it, so empty after a restore: /home.                       │
  │                                                                          │
  │ Choosing it erases nothing yet.  Use this backup all the same?           │
  │                                                                          │
  │                < Use this backup >    < Choose another >                 │
  └──────────────────────────────────────────────────────────────────────────┘
```

- 2026-12-22, the user: a mark, one question, and the mark again in
  Review.  bko-stick-backup's tags say what a backup lacks: `partial:N`,
  `excluded:PATH` (a folder, or a raw volume as `VG/LV`), `degraded:NAME`,
  `restore-refused` and `restore-asks` (`Snap::gaps`).
- Its tag column says "incomplete", or "degraded" when a degraded array or
  pool is all, after "unchecked" and before "newest"; a
  line under the list says to choose it to see what it lacks.  The newest
  keeps the focus: the question is what stops a hurried Enter.
- Choosing it names every gap (three names of a kind, then how many more)
  and asks, the focus on < Choose another >, Esc the same.  No disk has
  been chosen yet.  The backup in use isn't asked about again.
- For a degraded array or pool it names "Restore this PC", which gives each
  missing disk a new one (stick-stacks.md); bko-rescue doesn't, so an array
  comes back degraded, and load refuses a pool in its plan.  (The tag is
  there for a failing disk too, which is in the layout and comes back whole.)
- Review's heading then says "from the INCOMPLETE backup of" or "from the
  DEGRADED backup of".

## 5. Disks

`plan --json` with no `--map`, run once on entry.  Disks matched by
identity come chosen and say so.

```text
 BackOtter rescue                                                          Disks
  ┌────────────────────────── Where each disk goes ──────────────────────────┐
  │                                                                          │
  │ lovelace had 2 disks.  Choose a disk of this computer for each one.      │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system          │  │
  │  │   -> CT1000P3PSSD8, 1.00 TB, serial 2318E6F3A9C1                   │  │
  │  │      will be ERASED, then filled from the backup    chosen by you  │  │
  │  │ Old disk 2: WDC WD20EFRX-68EUZN0, 2.00 TB, /srv                    │  │
  │  │   -> the same disk, found by its serial WD-WCC4M5XK7HPL            │  │
  │  │      will be ERASED, then filled from the backup                   │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Old disk 2 is lovelace's own /srv disk.  It will be erased and refilled  │
  │ from the 22 Nov 2026 backup: anything saved on it after that is lost.    │
  │                                                                          │
  │ Not used:     KINGSTON SA400S37480G, 480 GB, serial 50026B7782A1F3C4     │
  │               has data: 1 partition, ext4 "photos", 312 GB used          │
  │ Not offered:  SanDisk Ultra, 32 GB: this stick, never a target           │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘
 Arrows: old disk | Enter: change where it goes | Tab: buttons | Esc: back
```

- Focus starts on the first old disk with no target, else on OK.  Enter
  on an old disk opens its list (below).
- Fed by `plan --json`'s `disks` (with `matched_by`) and `candidates`
  (with `refused`), and what each candidate holds: its partitions, their
  filesystem types and labels and the space used, or "blank".  bko-rescue
  reads that itself (`lsblk`, `blkid`, a read-only mount for "used"),
  unless the plan grows a field for it.
- Every row that goes to a disk says ERASED in words.  A disk matched by
  serial (the same disk moved over) gets the line under the list, and
  Review repeats it, several of them in one sentence.
- Refused disks are always listed with the reason in words: this stick,
  the backup drive ("holds the backup being restored, never a target"),
  the running root, in use, read-only, too small, sector size.
- OK is pressed only when every old disk has a target; otherwise it says
  which one is missing.  A plan with a `not_mapped` problem comes back
  to this screen.
- Back goes to Snapshot.

### One disk

```text
 BackOtter rescue                                                          Disks
  ┌─────────────────── Old disk 1 of 2: where does it go? ───────────────────┐
  │                                                                          │
  │ From the backup of lovelace:                                             │
  │   Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system              │
  │   serial S6PXNM0T412345A                                                 │
  │                                                                          │
  │ Put it on this disk of this computer.  The disk you pick is ERASED.      │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) CT1000P3PSSD8           1.00 TB  serial 2318E6F3A9C1           │  │
  │  │       blank: nothing on it                                         │  │
  │  │       500 GB bigger: left free, or / grows (you choose)            │  │
  │  │ ( ) KINGSTON SA400S37480G    480 GB  serial 50026B7782A1F3C4       │  │
  │  │       has data: 1 partition, ext4 "photos", 312 GB used            │  │
  │  │       20 GB smaller: / would shrink from 465 GB to 445 GB          │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Already used:  WDC WD20EFRX-68EUZN0, for old disk 2                      │
  │ Not offered:   SanDisk Ultra, 32 GB: this stick, never a target          │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘

 Arrows: choose | Enter: OK | Tab: buttons | Esc: back
```

- Focus starts on the current target or the first candidate.  The row
  with the focus is the one chosen (Conventions), and Enter takes it, so
  arrowing to the KINGSTON and pressing Enter puts old disk 1 there.
- Each row has the whole serial, to check against the disk's label, and
  what's on the disk now, so the one with the photos is told from a blank
  one.
- A candidate that is smaller (the `too_small` refusal says how much)
  shows what a shrink would do, in words.  The percentage is the one
  bko-holt uses: how much the largest partition changes, here / by
  4.3 %.  Whether the data fits decides, not the percentage (decided
  2026-11-24).  Three cases:
  - up to 10 % and the data fits: taking it opens "This disk is a little
    smaller", the offer, so the shrink is agreed to, not implied;
  - more than 10 % and the data fits with the margin: the row says "much
    smaller: / would shrink from 465 GB to 285 GB, 38.7 %", and taking
    it opens "This disk is much smaller: you decide", where nothing is
    chosen at first;
  - the data doesn't fit: the row says "too small: / uses 41.7 GB; the
    most it could get is 29 GB", and it can't be taken.  Enter on it
    shows the figures in a sentence: "/ holds 41.7 GB; the most it could
    get on this disk is 29 GB" (drawn below, "Too small for the data").
- The data fits when the space used on the partition at the backup, and
  the margin, are no more than the most the partition could get on the
  new disk.  The margin proposed is 10 % of the space used plus 2 GiB
  (open question 15).  Where the space used comes from is below.
- A candidate a little bigger (10 % or less) says what the same flag
  would do the other way: "/ would grow from 465 GB to 488 GB", and
  taking it opens the same offer, worded for growing.
- A disk more than 10 % bigger, like this CT1000P3PSSD8, has no upper
  limit (decided 2026-11-24).  Its row says the extra is left free or /
  grows, and taking it opens "This disk is much bigger" (below), where
  keeping the old sizes is chosen at first.  (A shrink chosen for another
  disk no longer grows it: each disk gets its own `--fit SRC=PCT`, since
  RT10n.)
- Enter or OK goes back to the overview, which runs `plan --json` with the
  new `--map`.  Back goes to the overview with nothing changed.

### Too small for the data

A variant: this computer has, in place of the Crucial and the Kingston, a
WDC WD3200AAKX 320 GB and a Transcend 64 GB SSD.

```text
 BackOtter rescue                                                          Disks

  ┌─────────────────── Old disk 1 of 2: where does it go? ───────────────────┐
  │                                                                          │
  │ From the backup of lovelace:                                             │
  │   Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system              │
  │   serial S6PXNM0T412345A                                                 │
  │                                                                          │
  │ Put it on this disk of this computer.  The disk you pick is ERASED.      │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) WDC WD3200AAKX           320 GB  serial WD-WCAV2K318842        │  │
  │  │       blank: nothing on it                                         │  │
  │  │       much smaller: / would shrink from 465 GB to 285 GB, 38.7 %   │  │
  │  │ ( ) TS64GSSD370S              64 GB  serial F431270087             │  │
  │  │       too small: / uses 41.7 GB; the most it could get is 29 GB    │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ Already used:  WDC WD20EFRX-68EUZN0, for old disk 2                      │
  │ Not offered:   SanDisk Ultra, 32 GB: this stick, never a target          │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘

 Arrows: choose | Enter: OK | Tab: buttons | Esc: back
```

- The row that can't be taken stays in the list, so the user sees why.
  With the focus on it, OK and Enter don't take it: they show, under the
  list, "/ holds 41.7 GB; the most it could get on this disk is 29 GB.
  It needs 48 GB, with room to spare.  Choose another disk."
- The most is the disk's size less the other partitions as they were,
  rounded down to bko-holt's alignment: 64 GB less 35 GB here.  It needs
  the space used and the margin: 41.7 GB, 4.2 GB and 2 GiB.
- The figures come from bko-holt's refusal (`data_wont_fit`, "What the
  screens need from bko-holt"), not from the stick's own sums, so the
  stick and bko-holt can't disagree.
- A disk bko-holt can't resize at all (a ZFS pool, another system's
  layout, a partition type fit doesn't know) says so instead
  (`cant_resize`), with the space used at the backup where the plan gives
  it (`sizes[].used_bytes`, holt-json.md's open question 36, built
  2026-12-09): the row "too small: / can't be made smaller here; 41.7 GB
  in use at the backup" (wrapped, never cut), and, with the focus on it,
  bko-holt's why and "/: 41.7 GB in use at the backup.  Choose another
  disk."  Where `used_bytes` is null nothing is added.  The much bigger
  row stays as it is.

### Where the space used comes from

The space used is the file system's own figure, recorded by `dump` at the
backup.  The snapshot's size is a second source, but it counts the files,
not the file system's overhead, so it is never used without the margin.

- Linux: `storage.mounts` gives `size_bytes`, `used_bytes` and
  `available_bytes` for every mounted file system that isn't a pseudo one
  (statvfs on 64-bit, `df -Pk` on 32-bit; `report.rs` around line 1514,
  `mounts.rs`, `sys.rs`).  That covers ext2/3/4, XFS, btrfs, f2fs, JFS
  and NILFS2, under LUKS and LVM too.  A btrfs mount gives the whole file
  system's figure, whichever subvolume it mounts.  The swaps' `used_bytes`
  (line 1626) is swap in use, not data.
- An ext file system not mounted at the backup: fit falls back to the
  superblock's free blocks.  Any other one not mounted has no figure, and
  fit refuses the shrink ("the dump doesn't say how much of it is used").
- ZFS on Linux: each mounted dataset has its own figure (statvfs: what
  the dataset itself refers to, not its children or snapshots).  Since
  RT10m each imported pool has `size`, `allocated` and `free` too, beside
  its properties (which still leave out `allocated` and `free`).  A pool
  on one partition gives that partition's space used (its `allocated`).
  bko-holt doesn't resize a pool, so a ZFS disk keeps its sizes: a smaller
  one is refused, a bigger one isn't grown.
- FreeBSD, DragonFly, NetBSD, OpenBSD, illumos and Haiku
  (`holt/src/other/`): since RT10m each mount has the same three figures
  (`df -Pk` on the BSDs and illumos, `df MOUNT` on Haiku), but kernel,
  memory, autofs and nullfs/null/lofs mounts.  A partition holding a
  disklabel gives the space used on its label's mounts, added up.
  bko-holt doesn't resize their layouts: a smaller disk is refused ("a
  smaller target is still refused"), a bigger one keeps the old sizes
  (holt-json.md's open question 35).  Their `cant_resize` row and text
  show that space used (open question 36, built 2026-12-09: "Too small for
  the data").

### A much bigger disk: keep or grow

Old disk 1 put on the CT1000P3PSSD8, 500 GB bigger.

```text
 BackOtter rescue                                                          Disks


  ┌──────────────────────── This disk is much bigger ────────────────────────┐
  │                                                                          │
  │ Old disk 1 (Samsung SSD 870 EVO 500GB) was 500 GB.  The disk you chose,  │
  │ CT1000P3PSSD8, is 1.00 TB: 500 GB bigger.                                │
  │                                                                          │
  │ The partitions can stay as they were, with the extra 500 GB left free at │
  │ the end of the disk.  Or the system partition (/) can grow to fill it:   │
  │   Old size:    465 GB                                                    │
  │   New size:    965 GB                                                    │
  │ The other partitions stay as they were either way.                       │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) Keep the old sizes, and leave 500 GB free                      │  │
  │  │ ( ) Grow / to 965 GB, to fill the disk                             │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │                  <  OK  >    < Raw output >    < Back >                  │
  └──────────────────────────────────────────────────────────────────────────┘


 Arrows: choose | Tab: buttons | Enter: OK | o: raw output | Esc: back
```

- The list row says "500 GB bigger: left free, or / grows (you choose)"
  when bko-holt's `sizes[].grow` says it can grow, else "500 GB bigger:
  left free" only.
- Keeping the old sizes is chosen at first, as bko-holt does without a
  flag: nothing is lost either way, and space left free can be used
  later.  Enter alone keeps them.
- Growing has no upper limit (decided 2026-11-24): `--fit SRC=fill`
  (built RT10n, 2026-12-07).  The new size is `sizes[].grow.to_bytes`.
- Grow runs a second `plan --json` with `--fit SRC=fill` and keeps the
  mapping with it; Review says "/ grows from 465 GB to 965 GB, to fill
  the disk, as you chose".  The second plan runs only when Grow is
  chosen; if it refuses, the grow row goes, the body says why, and the
  screen is shown again.
- When bko-holt can't grow the layout (`sizes[].grow.why`: a ZFS pool,
  another system's layout, an MBR entry's limit), the grow row isn't
  there and the body gives the reason in words.
- Where only the partition grows and what is mounted keeps its size
  (`sizes[].grow.mount_stays`: LVM, whose new extents stay free in the
  volume group; a thin pool; a filesystem that didn't fill its
  partition), every line names the partition, not the mount: the list
  row "500 GB bigger: left free, or sda3 grows (you choose)", the body
  "Or the largest partition (sda3) can grow to fill it:" then "The
  system partition (/) keeps its size: bko-holt says ...", the row "Grow
  sda3 to 965 GB, to fill the disk", and Review "sda3 grows from 465 GB
  to 965 GB, to fill the disk, as you chose.  / keeps its size: the new
  room is left inside sda3."  (holt-json.md's open question 37: the
  later step that grows the LV too is "A much bigger disk: grow an LV
  too" below, built 2026-12-10.)  The little bigger offer is worded the same
  way.
- Where an MBR entry's reach stops the grow short of the disk's end
  (`grow.unused_bytes`), the body says "can grow as far as an MBR
  partition reaches, leaving N unused:", the row "Grow / to N, as far as
  it reaches", and Review "as far as an MBR partition reaches"; never "to
  fill the disk".
- A stick whose bko-holt lacks `fit_per_disk` (no `--fit`) offers Keep
  alone, the body saying "this stick's bko-holt can't change partition
  sizes (it has no --fit).  A newer stick image can."; a little bigger
  disk gets this screen too, under its own title.
- A disk 10 % bigger or less gets the offer instead, worded for growing.
- OK takes the choice and goes back to the overview, as Enter on the disk
  list does.  Esc and Back go to the disk's list with nothing changed.

### A much bigger disk: grow an LV too

Phase A text, 2026-12-09 (holt-json.md's open question 37, "Fill that
grows one LV too"): approved 2026-12-10 by the user (37a to 37g as
recommended); built 2026-12-10 (below the list).  The same
screen as above, where sda3 holds LVM and `/` is the linear LV vg/root,
450 GB at the backup:

```text
 BackOtter rescue                                                          Disks


  ┌──────────────────────── This disk is much bigger ────────────────────────┐
  │                                                                          │
  │ Old disk 1 (Samsung SSD 870 EVO 500GB) was 500 GB.  The disk you chose,  │
  │ CT1000P3PSSD8, is 1.00 TB: 500 GB bigger.                                │
  │                                                                          │
  │ The partitions can stay as they were, with the extra 500 GB left free at │
  │ the end of the disk.  Or the largest partition (sda3) can grow to fill   │
  │ it, and the system partition (/, LVM's vg/root inside sda3) with it:     │
  │   sda3:  465 GB -> 965 GB                                                │
  │   /:     450 GB -> 950 GB                                                │
  │ Grown alone, sda3 leaves / its size: the new room stays free in vg.      │
  │ The other partitions stay as they were either way.                       │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ (*) Keep the old sizes, and leave 500 GB free                      │  │
  │  │ ( ) Grow sda3 to 965 GB, to fill the disk                          │  │
  │  │ ( ) Grow sda3 and / (vg/root) to fill the disk: / to 950 GB        │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │                  <  OK  >    < Raw output >    < Back >                  │
  └──────────────────────────────────────────────────────────────────────────┘


 Arrows: choose | Tab: buttons | Enter: OK | o: raw output | Esc: back
```

- The third row is there only where `sizes[].grow.lv.possible` is true
  and the stick's bko-holt has `fit_fill_lv`; its new size is
  `grow.lv.to_bytes`, the mount and LV `grow.lv.mount` and
  `grow.lv.name` (`/home (vg/home)` where the group holds no `/` and
  bko-holt took the largest).  Where the PV is inside LUKS on the
  partition (encrypted Mint, Pop!_OS, Kali, Fedora), the body's
  "(/, LVM's vg/root inside sda3)" reads "(/, LVM's vg/root inside LUKS
  on sda3)".  Without it the screen is the one above,
  word for word.  Where `grow.lv.possible` is false, the body adds
  bko-holt's `grow.lv.why` after "keeps its size" ("/ is on thin LV
  ...", "the ext4 on vg/root was 40 GB in a 50 GB LV ..."): as built,
  it is the sentence's reason in place of `mount_stays` ("The system
  partition (/) keeps its size: bko-holt says the ext4 on vg/root was
  ..."), its leading "--fit sda=fill-lv: " left out, so the body stays
  in the box.
- Keep is still chosen at first; the partition-only row keeps its text.
  The body's two "old -> new" lines replace "Old size / New size" when
  the third row is there; "Grown alone, ..." is `grow.mount_stays` put
  short.
- Choosing it runs the second `plan --json` with `--fit SRC=fill-lv`
  and keeps the mapping with that flag (`Fit::FillLv` beside
  `Fit::Fill`); refused there, that row goes, the body says why, and the
  screen is shown again with Keep and partition-only Grow.
- Review: "sda3 grows from 465 GB to 965 GB, to fill the disk, and /
  (vg/root) from 450 GB to 950 GB with it, as you chose."  Where an MBR
  entry's reach stops it: "as far as an MBR partition reaches" in place
  of "to fill the disk", and the row "Grow sda3 and / (vg/root) as far as
  it reaches: / to N".
- The list row, once chosen or while open: "500 GB bigger: left free, or
  / grows (you choose)", as where the partition's filesystem grows; with
  `mount_stays` and no third row it stays "or sda3 grows", and so it says
  again once the third row's second plan refused it (`lv_refused`, the
  list's rows made anew: review of 2026-12-10).
- A row is cut at the list's width (62 columns of text), never wrapped:
  where the third row would be longer (ubuntu-vg/ubuntu-lv, nvme0n1p3) it
  drops "(vg/lv)", then how far, never the new size ("Grow nvme0n1p3 and /
  as far as it reaches: / to 2.10 TB").  A body longer than the screen's
  11 rows beside three rows (long disk models, the MBR wording) drops
  "The other partitions stay as they were either way.", then the "Grown
  alone" sentence; the figures stay (review of 2026-12-10).
- The little bigger offer (10 % or less) stays partition-only
  (holt-json.md's 37e).
- Tests (phase B): strings' `a_grow_says_how_far_and_what_stays` gains the
  LV sentences; disks' branches: the third row offered, refused by its
  second plan, `grow.lv` absent (an older bko-holt), `fit_fill_lv`
  absent, `grow.lv.possible` false with its why; app-test.py's screens
  with a new fixture app-lovelace-lv (its goldens), pty-test.py and
  demo-test.py as they stand; the czerny build (cargo 1.85.1).

Built 2026-12-10: `Fit::FillLv` (holt_args.rs), `FIT_FILL_LV_FEATURE`
and `fit_fill_lv` (mod.rs, only with `fit_per_disk`), plan.rs's
`Size.grow_lv` (`GrowLv`, with bko-holt's `luks` for the "inside LUKS on
sda3" wording) and `Fitted.lv` (`fit[].lv`, Review's figures), disks.rs's
third row, its second plan and refusal, and the list row (strings.rs
`much_bigger_lv_text`, `grow_lv_row`, `grows_lv`); the little bigger
offer unchanged.  The old -> new labels are padded to the longer one
("sda3:  " and "/:     ", "/home:  " beside "sda3:   ").  Tests:
strings' `a_grow_says_how_far_and_what_stays`; app tests
`the_crucial_grown_with_its_lv_then_review_says_so` (goldens
`app-much-bigger-lv`, `app-review-grow-lv`) and `the_lv_rows_branches`
(partition-only Grow still `fill`, a third row refused by its second
plan, `grow.lv.possible` false, no `fit_fill_lv`), and app-lovelace-stays
(no `grow.lv`: no third row); app-test.py's `test_disks_fill_lv` (golden
`app-much-bigger-lv.utf8-colour`); the fixture app-lovelace-lv
(make-disk-fixtures.py), holt_schema.py's `grow.lv` and `fit[].lv`.

## 6. Passphrases

One screen per `keys` entry whose `unlock` is `passphrase`.  Before it,
`status --json` with the chosen map tells a fresh disk from one bko-holt
has already partitioned (see "Resume offer").

```text
 BackOtter rescue                                                    Passphrases



  ┌─────────────────────────── Passphrase 1 of 1 ────────────────────────────┐
  │                                                                          │
  │ This passphrase opens both encrypted disks: the system disk              │
  │ (CT1000P3PSSD8) and the /srv disk (WDC WD20EFRX-68EUZN0).                │
  │                                                                          │
  │ You will type it every time the computer starts.  It may be the old one  │
  │ or a new one.  If it is forgotten, nothing can open these disks: write   │
  │ it down.                                                                 │
  │                                                                          │
  │ Passphrase:     [****************                                ]       │
  │ Type it again:  [****************                                ]       │
  │                                                                          │
  │ Keyboard: English (US), as at lovelace's start-up prompt.                │
  │                                                                          │
  │                           <  OK  >    < Back >                           │
  └──────────────────────────────────────────────────────────────────────────┘



 Type | Tab: next field and buttons | Enter: next field, then OK | Esc: back
```

- Focus starts in the first field; Enter there moves to the second.  OK
  checks the two match; if not, both are cleared and the body says so.  An
  empty passphrase isn't taken.
- Each passphrase goes to a 0600 file in RAM, passed as `--key-file` for
  each container in the group; `plan --json` then no longer reports
  `key_needed` for it.
- When the backup kept the disk's own encryption header (`dump
  --keep-luks-header`, as on Ubuntu Core), only the old passphrase opens
  it: the screen asks once, for "the passphrase this disk had", and says
  why.  The plan's `keys` entry is to say whether a new one is possible
  (RT10).
- When the first `status` finds bko-holt's partitions already on these
  disks (a resume), the containers exist: the screen asks once, for "the
  passphrase given the first time", with no second field.  A wrong one
  shows when `assemble` opens them (`wrong_passphrase`), and its help
  screen asks again.
- TPM2, FIDO2 and clevis unlocking can't be restored; Done says how to set
  it up again.
- The keyboard line says which layout is set, and whether it is the one
  lovelace's start-up prompt uses (below).  When the dump doesn't know
  that prompt's layout, the line says so: "Which layout lovelace's
  start-up prompt uses isn't known; plain letters and digits are the
  safest".  When one passphrase is asked at two prompts in different
  layouts (GRUB's US, then the initramfs's German), the line names both
  in order (holt-json.md's open question 34).  When no start-up prompt
  asks it (a `noauto` container, a ZFS key loaded later), the line says
  it is typed later, in whichever layout is set then.
- When a new passphrase is asked at prompts in different layouts and it
  has characters on other keys in them, it is warned of, never refused
  (below, "Keys that differ at start-up").
- Back goes to the previous passphrase, then to Disks.

### Keys that differ at start-up

Shown after OK on a passphrase screen, when that passphrase is asked at
start-up prompts in different layouts (holt-json.md's open question 47:
GRUB's cryptodisk prompt in US, then the initramfs's German one) and
some of its characters are on other keys in them.  Typed with the same
keys at both prompts, it unlocks at one and not the other.

```text
 BackOtter rescue                                                    Passphrases





  ┌────────────────────── Keys that differ at start-up ──────────────────────┐
  │                                                                          │
  │ lovelace asks for this passphrase at start-up in English (US), then in   │
  │ German (de).  These characters in it are on other keys in one than in    │
  │ the other: @ and Z.                                                      │
  │                                                                          │
  │ Typed with the same keys each time, it unlocks at one prompt and not at  │
  │ the other.  Keep it only if you know where each is at every prompt.      │
  │                                                                          │
  │                  < Type another >    < Keep this one >                   │
  └──────────────────────────────────────────────────────────────────────────┘






 Tab: buttons | Enter: press
```

- Focus starts on < Type another >: back to the passphrase screen, its
  fields empty, with "Type another passphrase, or the same one again and
  then Keep this one."  < Keep this one > takes it.  Esc does nothing
  here.
- Only the characters that move are named, each once, in Unicode's
  order, at most 12; the passphrase itself is never shown.  Any
  character but printable ASCII is named by its code too, `ä (U+00E4)`,
  or by its code alone where a screen can't draw it (`U+20AC`).
- A character US has no key for (ä, ß, €) is named apart, first: "These
  characters in it have no key in English (US): ...  These others are
  on other keys ...", then "At the English (US) prompt it can't be typed
  at all, so it never unlocks there: type another without them."  Still
  a warning: Keep this one stays.
- With three or more layouts it says "another" for "the other", and
  "there may be more" when one of them isn't a layout this stick knows.
- Only the pairs this stick knows: US against German, Austrian and
  Swiss (the start-up keyboard's "Y and Z are swapped" pairs).  Against
  German, Y, Z and every symbol but `! $ % , .` move; against Swiss
  German `!` and `$` too.  Any other pair: the passphrase line alone.
- Not for an old passphrase (a kept header, a resume): it was typed at
  those prompts before.

### The keyboard at start-up

Shown before a passphrase screen, once for each passphrase, when the
layout set now isn't the one the machine's start-up prompt takes that
passphrase in (holt-json.md's open question 34: two prompts may take
two layouts, the initramfs's US for / and the running system's German
for /home).  With more than one passphrase the text names what this one
opens: "When lovelace starts, it asks for the passphrase for /srv with
the keyboard acting as German (de)."  The passphrase typed
here is typed again at every start, at that prompt, so what matters is
that the same keys give the same characters there.

```text
 BackOtter rescue                                                    Passphrases




  ┌──────────────────── Keyboard for the disk passphrase ────────────────────┐
  │                                                                          │
  │ When lovelace starts, it asks for the disk passphrase before its German  │
  │ layout is loaded, so the keyboard acts as English (US) there.            │
  │                                                                          │
  │ Switch to English (US) now?  Then the passphrase you type here is typed  │
  │ the same way at each start.                                              │
  │                                                                          │
  │ With English (US) on a German keyboard, Y and Z are swapped and most     │
  │ symbols move.  A passphrase of the other letters, digits and spaces      │
  │ types the same with either layout.                                       │
  │                                                                          │
  │              < Switch to English (US) >    < Keep German >               │
  └──────────────────────────────────────────────────────────────────────────┘




 Tab: buttons | Enter: press | Esc: back
```

- Focus starts on < Switch to English (US) >, the choice that makes the
  start-up prompt take what is typed here.  Esc is Back (to Disks
  before the first passphrase, to the previous passphrase before a later
  one), not Keep, since keeping is the choice that can lock the disks.
- Fed by `keyboard.prompts` (open question 34): the entries of this
  passphrase's containers, by name or device, give where it is typed at
  start and with which map; a dump without `prompts` (or with null) by
  `keyboard.boot_prompt`, the machine's one answer.  A list that names
  none of them: no start-up prompt asks it, so no offer.  lovelace is Debian
  without console-setup: cryptsetup-initramfs asks for the console map
  (`KEYMAP=y`, over `initramfs.conf`'s default `n`), but setupcon, which
  compiles it, isn't there, so the prompt is US (`us_fallback`).  On a
  system whose prompt loads the map (Debian and Ubuntu with
  console-setup, dracut's i18n module, mkinitcpio's
  `keymap` or `sd-vconsole` hook, booster's `vconsole: true`, mkinitfs's
  keymap feature) the offer is to switch to that map.  FreeBSD's loader
  (GELI), OpenBSD's boot (softraid) and GRUB's own prompt without a GRUB
  keymap (Manjaro's LUKS1) are always US.
- Not shown when the layouts already agree, when the dump doesn't know the
  prompt's layout (nor does one made before 2026-12-23 that says US
  because of Debian's `initramfs.conf KEYMAP=n`, unless the machine's own
  layout is US) or the passphrase is asked at prompts of different
  layouts (the Passphrases line says so instead), over ssh or serial, or
  on Haiku.
- The same holds for an old passphrase typed here (a kept header, a
  resume): it was set up at that prompt.
- The layout stays as chosen afterwards.  Review's serial fields show
  what is typed, so a swapped Y and Z there shows at once.

## 7. Resume offer

Shown only when `status` finds bko-holt's work on these disks: this
session's records, or after a reboot a disk that holds an earlier
restore of this layout (its table and identifiers, not the old
computer's own disk).  `status` can't see inside encrypted containers or
an unmounted tree, so bko-rescue first gets the passphrases, then runs
`status --json` with them.  After a reboot Go on opens what is there
first (`--only open`, which never makes anything anew: holt-json.md's
J14, built at RT10o), then mounts it.  A stage still "unknown" is never
taken as done.

```text
 BackOtter rescue                                                         Resume


  ┌─────────────────── A restore was started here before ────────────────────┐
  │                                                                          │
  │ These disks already hold part of a restore of lovelace:                  │
  │   CT1000P3PSSD8, 1.00 TB, serial 2318E6F3A9C1                            │
  │   WDC WD20EFRX-68EUZN0, 2.00 TB, serial WD-WCC4M5XK7HPL                  │
  │                                                                          │
  │   [x] Make partitions           [x] Set up encryption                    │
  │   [x] Make filesystems          [x] Ready the filesystems                │
  │   [ ] Copy your files back      started, not known to be finished        │
  │   [ ] Make it bootable          [ ] Finish                               │
  │                                                                          │
  │ Go on: nothing is erased.  Your files are copied back again, over what   │
  │ is there, then the rest is done.                                         │
  │ Start again: everything on these disks is erased first.                  │
  │ Either way, Review comes next and asks for the serials.                  │
  │                                                                          │
  │                 < Go on >    < Start again >    < Back >                 │
  └──────────────────────────────────────────────────────────────────────────┘


 Tab: buttons | Enter: press | Esc: back
```

- Focus starts on < Go on >, except as the next point says.  The disks
  are named, model and serial, so they can be checked against what was
  meant.
- Go on is only for the backup the disks were being filled from: the copy
  deletes nothing, so another's would leave both backups' files there.
  `status` names that backup (`marks.snapshot`) until a reboot.  When it
  names none, and Go on wouldn't make the file systems anew, Go on's line
  is "Go on: only for a restore of the same backup, the one of 22 Nov 2026
  02:00 UTC+01:00.  Which backup it was isn't known here.  Nothing is
  erased, so files of another would stay on these disks.", and the focus
  starts on < Back >.
- "Copy your files back" counts as done only when load has marked it
  complete (a mark written when the archiver exits 0; RT10).  `status`
  today calls it done once `/etc/fstab` and `/etc/os-release` exist, which
  a stopped copy has too, so until that mark exists the copy always runs
  again.
- Go on leads to Review, which says "Nothing is erased: the restore goes
  on from "Copy your files back"" (after a reboot, from "Open the disks")
  and still asks for the serials.  It then runs `load --only STAGE
  --commit` once per stage, the stages `status` names for Go on
  (`resume.stages`: from its `next` to `close`, or after a reboot `open`,
  then mount, the copy, boot and close), with a fresh `status --json`
  between runs (load has no `--from`; `--through` always starts at
  `partition`).
- After a reboot, on the old computer's own disks, or when a container's
  only key was a temporary one the reboot lost, there is no Go on: only
  Start again, with bko-holt's reason.  Nor when the copy on the disks is
  known to be of another backup than the one chosen, or made by hand.
- Start again goes to Review as for new disks.
- Back goes to Passphrases (or Disks, with no encryption).

## 8. Review

`plan --json` again, with the full argument list (below).  The only
confirmation before anything is written.

```text
 BackOtter rescue                                                         Review

  ┌──────────────────────────── Ready to restore ────────────────────────────┐
  │                                                                          │
  │ Restore lovelace (Debian 13) from the backup of 22 Nov 2026 02:00 CET,   │
  │ 61.2 GB.  Backed up from a different computer.                           │
  │                                                                          │
  │ These disks will be ERASED, then filled from the backup.  Type the last  │
  │ six characters of each serial.  Check it against the label on the disk   │
  │ if you can: that's how you know it is the right disk.                    │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ ERASED  1.00 TB  CT1000P3PSSD8          2318E6F3A9C1     [F3A9C1]  │  │
  │  │ ERASED  2.00 TB  WDC WD20EFRX-68EUZN0   WD-WCC4M5XK7HPL  [XK7H  ]  │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │ The WDC WD20EFRX-68EUZN0 is lovelace's own /srv disk: anything saved     │
  │ on it after 22 Nov 2026 is lost.                                         │
  │ Changes: none.  No problems found.                                       │
  │ Not touched: this stick, the KINGSTON SA400S37480G.                      │
  │ No disk is changed before you go on from here.  Back is safe.            │
  │                                                                          │
  │         < Restore >    < Commands >    < Advanced >    < Back >          │
  └──────────────────────────────────────────────────────────────────────────┘

 Type the serials | Tab: next | Enter on Restore: start | c: commands | Esc
```

- Focus starts in the first serial field.  Enter in a field moves to the
  next one; Enter after the last moves to < Restore >.  Only Enter on
  < Restore > starts.  `c` works when a button has the focus, so a serial
  with a C in it is typed, not taken as a key.
- < Restore > presses only when every field matches, case-insensitive;
  otherwise it says which disk doesn't.  A disk with no serial asks for its
  size and model instead.
- The last line says nothing of what was: an earlier run may have changed
  the disks (Resume, a failed restore's fix that leads back here).
- "Backed up from this computer" or "from a different computer" comes
  from comparing `dmi.system_uuid` with this computer's.
- Fed by `plan --json`: `source`, `erase`, `disks`, `candidates`,
  `problems`, `notes`.  Any problem left replaces "No problems found" with
  its line and blocks < Restore >; Enter on that line opens its help screen.
- The erase list scrolls when there are more disks than fit, and so does
  the text under it (Conventions), so all of it can be read with any
  number of disks.  Two or more of the machine's own disks share one
  warning, which names each with what it held: "Anything saved after 22
  Nov 2026 on lovelace's own disks is lost: the WDC WD20EFRX-68EUZN0
  (/srv) and the Samsung SSD 980 1TB (/home)."  "Changes:"
  lists, one per line, what differs from the old machine: a partition that
  shrinks or grows on any disk (from the plan's `fit`), a filesystem made as another type, a new
  passphrase.  The fullest case is drawn below.  A shrink of more than
  10 %, chosen on the decision screen, says so: "/ shrinks by 38.7 %, from
  465 GB to 285 GB, as you chose", and a disk it grows says by how much.
  A grow chosen for a much bigger disk says "/ grows from 465 GB to
  965 GB, to fill the disk, as you chose".  The old sizes kept on a bigger
  disk aren't a change: Review says nothing of the space left free.
- The typed confirmation is the only one: bko-rescue passes each erased
  disk as `--erase` with `--commit`, and load doesn't ask again.
- Every disk listed here is passed `--only-disk` too, from Review's plan
  on (approved 2026-12-09 by the user, holt-json.md's open question 48):
  every other disk attached ("Not touched") is one bko-holt never writes.
  A plan that would still touch one (`bystander_touched`: an md array, a
  LUKS container or a VG of the layout's names already open on it;
  `target_bystander`, `erase_bystander`) blocks < Restore >; its help,
  "a disk left alone is in the way", names the disk, quotes bko-holt's
  why, and offers Go back and change it (Disks), Try again (Review plans
  again, once the disk is disconnected) and Back.  Where that disk holds
  the backup or is this stick (bko-holt refuses it as `backup_drive`,
  `boot_disk` or `running_root`), the help says to stop or close what is
  open on it from Shell instead of disconnecting it (review fix,
  2026-12-10).
- On a resume the first line says "Nothing is erased: the restore goes on
  from ..." and the list's ERASED becomes "goes on"; the serials are still
  asked for.
- < Advanced > opens the reformat screen.  Back goes to Resume, or
  Passphrases, or Disks, whichever was last shown, and the fields are
  cleared.

### Review at its fullest

A variant to show the space suffices: lovelace with a third old disk
(`/home`, a Samsung 980 1 TB, put on the CT1000P3PSSD8), the system disk on
the KINGSTON with a shrink, and `/srv` made XFS.

```text
 BackOtter rescue                                                         Review
  ┌──────────────────────────── Ready to restore ────────────────────────────┐
  │                                                                          │
  │ Restore lovelace (Debian 13) from the backup of 22 Nov 2026 02:00 CET,   │
  │ 61.2 GB.  Backed up from a different computer.                           │
  │                                                                          │
  │ These disks will be ERASED, then filled from the backup.  Type the last  │
  │ six characters of each serial; check it on the disk's label if you can.  │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ ERASED   480 GB  KINGSTON SA400S37480G  50026B7782A1F3C4 [      ]  │  │
  │  │ ERASED  1.00 TB  CT1000P3PSSD8          2318E6F3A9C1     [      ]  │  │
  │  │ ERASED  2.00 TB  WDC WD20EFRX-68EUZN0   WD-WCC4M5XK7HPL  [      ]  │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │ Changes:  / (the system partition) shrinks by 4.3 %, 465 to 445 GB.      │
  │           /srv is made as XFS, not ext4.                                 │
  │           The encrypted disks open with the passphrase you chose.        │
  │ The WDC WD20EFRX-68EUZN0 is lovelace's own /srv disk: anything saved     │
  │ on it after 22 Nov 2026 is lost.                                         │
  │ Not touched: this stick.  No problems found.                             │
  │ No disk is changed before you go on from here.  Back is safe.            │
  │                                                                          │
  │         < Restore >    < Commands >    < Advanced >    < Back >          │
  └──────────────────────────────────────────────────────────────────────────┘
 Type the serials | Tab: next | Enter on Restore: start | c: commands | Esc
```

- Four disks still fit with one fewer "Changes" line; more than that, the
  list scrolls (`v 1 more below`) and stays three rows high, or four where
  a disk's serial has a row of its own.
- The passphrase line doesn't say "new": bko-rescue can't tell whether
  the one typed is the old one.  It names the disks it opens instead.

### The full argument list

Review's plan and Restore's load share one argument list, so the plan
reviewed is the run made.  For the sample:

```text
bko-holt load /run/bko-rescue/layout.json
  --repo sftp://nas.local/backotter/lovelace
  --password-file /run/bko-rescue/pw
  --snapshot a7f3c901
  --map sda=/dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1
  --map sdb=/dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL
  --erase /dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1
  --erase /dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL
  --only-disk /dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1
  --only-disk /dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL
  --key-file cryptroot=/run/bko-rescue/k/0
  --key-file cryptsrv=/run/bko-rescue/k/0
  [--fit SRC=PCT|SRC=fill ...] [--reformat MOUNT=TYPE ...] [--removable --no-nvram]
  --json
```

- Review adds `--through plan`; Restore adds `--through close --commit`;
  a resume or a retry adds `--only STAGE --commit`, one stage at a time.
- `--only-disk` (approved 2026-12-09 by the user): each disk Review lists,
  on Review's plan and every load after it (a retry's status and plan
  too); Disks' plans name none, every disk there being a candidate.
- `--snapshot` is the ID chosen on Snapshot.  Without it load restores
  `latest`, which may not be the backup the user picked.
- The layout file is the dump the chosen backup's `system.json` carries,
  which `bko-holt snapshot-layout` writes to the session's `layout.json`;
  the stick's copy (`bko-holt stick --copy`'s, the same file) only for a
  backup that holds none, or with a bko-holt that can't read it (Snapshot,
  above).

### Commands

< Commands > or `c` from Review: the plan's `stages` as text.  The mock is
illustrative: the real text is what `bko-holt load --through plan` prints,
with each `why` as `#` lines above its command and each table as a
heredoc.

```text
 BackOtter rescue                                                         Review
  ┌──────────────────────── Every command, in order ─────────────────────────┐
  │ # == partition (2 disks)                                                 │
  │ # GPT, 4 partitions, as lovelace's sda                                   │
  │ wipefs --all /dev/nvme0n1                                                │
  │ sfdisk --wipe always --wipe-partitions always /dev/nvme0n1 <<'EOF'       │
  │ label: gpt                                                               │
  │ label-id: 7D2B4E10-3C9A-4F6B-9E21-5A8C0D4F3B77                           │
  │ first-lba: 2048                                                          │
  │ /dev/nvme0n1p1 : start=2048, size=1048576, type=C12A7328-F81F-11D2-BA4>  │
  │ /dev/nvme0n1p2 : start=1050624, size=2097152, type=0FC63DAF-8483-4772->  │
  │ EOF                                                                      │
  │ # == assemble                                                            │
  │ # cryptroot: LUKS2, the source's UUID and cipher, a new key              │
  │ cryptsetup luksFormat --batch-mode --type=luks2 --uuid=6f1c2a9e-4b7d-4>  │
  │ cryptsetup open --key-file /run/bko-rescue/k/0 /dev/nvme0n1p3 cryptroot  │
  │ # == format                                                              │
  │ mke2fs -F -q -t ext4 -O none,has_journal,ext_attr,dir_index,filetype,e>  │
  │ v more below                                                             │
  │                                                                          │
  │                               <  Close  >                                │
  └──────────────────────────────────────────────────────────────────────────┘

 Arrows: line | Left/Right: sideways | Space: page down | Enter/Esc: close
```

- A text view; focus on the text.  Lines are cut with `>` and scroll
  sideways (Conventions).  `^ more above` shows once the text has scrolled.
- Close and Esc go back to Review with its fields as they were.
- On a Go on that opens first (status's `resume.stages` begin with `open`,
  after a reboot or a close), open's commands come first, under their own
  heading, from the plan document's `open` (holt-json.md's open question
  38, built 2026-12-09), each as a stage's are shown (its `why` as `#`
  lines, a read-back as a `# check:` line); then a line, and the plan's
  text as above (Go on runs only the stages not done yet):

  ```text
  │ # ---- open: Go on runs it first (bko-holt load --only open) ----        │
  │ # check: /dev/vdb2, read back before it is opened                        │
  │ # check: /dev/vdc2, read back before it is opened                        │
  │ # md array 0: assembled from its members as they are, nothing made (unl> │
  │ sh -c '[ -e /dev/md/0 ] || { for m in /dev/vdb2 /dev/vdc2; do b=$(basen> │
  │ ...                                                                      │
  │ # ---- then the plan: Go on runs only the stages not done yet ----       │
  ```

  A plan from a bko-holt before it has no `open`: two `#` lines say Go on
  opens the disks first and this stick's bko-holt doesn't list those
  commands.  A fresh restore's and Start again's Commands are as above.

### Advanced: another filesystem

From Review.  `--reformat MOUNT=TYPE` (`reformat.md`).

```text
 BackOtter rescue                                                         Review

  ┌─────────────── Advanced: restore onto another filesystem ────────────────┐
  │                                                                          │
  │ A filesystem can be made as ext4, XFS or btrfs instead.  Files, owners   │
  │ and permissions stay the same; fstab and the boot setup follow.          │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ /          ext4    ->  ext4     as it was                          │  │
  │  │ /srv       ext4    ->  XFS      changed                            │  │
  │  │ /boot      ext4    ->  ext4     can't change: see below            │  │
  │  │ /boot/efi  vfat                 can't change: see below            │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │ /boot: GRUB reads /boot from it; under GRUB, --reformat makes ext4       │
  │ only.                                                                    │
  │                                                                          │
  │ Changing a filesystem clears the serials typed on Review, since what     │
  │ will be written has changed.                                             │
  │                                                                          │
  │                   <  OK  >    < Undo all >    < Back >                   │
  └──────────────────────────────────────────────────────────────────────────┘

 Arrows: row | Space: next type | Tab: buttons | Enter: OK | Esc: back
```

- Focus starts on the first row that can change; the mock shows it moved
  to `/boot`.  Space cycles ext4, XFS and btrfs; Enter is OK, as
  everywhere.
- Each change runs `plan --json` with the `--reformat` flags so far.  The
  focused row's refusal, if any, is shown in full below the list, and the
  row says "can't change".  Every text is bko-holt's own, from `problems`
  (`reformat.rs`): GRUB reading the filesystem allows ext4 only (that
  includes `/` when there's no separate `/boot`); a type other than ext4,
  XFS or btrfs isn't converted (here the EFI partition's vfat); the mount
  point is that type already; a btrfs on more than one device; the same
  filesystem mounted elsewhere too; the source lacks the new type's
  fsck or repair tool; the oldest installed kernel is older than 4.19
  (for XFS); hibernation into a swap file there.
- OK goes back to Review, with its serials cleared and its "Changes:"
  updated ("/srv is made as XFS, not ext4").  < Undo all > clears them.
- On a source that isn't Linux, and on ostree, ABRoot, NixOS and Guix
  sources (whose boot setup comes from their own tools), < Advanced > isn't
  drawn, and Review's "Changes:" line says "Another filesystem: not for
  this system".
- Back discards changes made on this visit.

## 9. Restore

The argument list with `--through close --commit`, started detached;
bko-rescue follows its events file.  In the mocks, `=` stands for a
reverse-video space: the bar is reverse-video spaces in every profile
(`rescue-tui.md`), needing no block glyphs and no colour.

```text
 BackOtter rescue                                                        Restore

  ┌─────────────────────────── Restoring lovelace ───────────────────────────┐
  │                                                                          │
  │   [x] Make partitions           2 s                                      │
  │   [x] Set up encryption         9 s                                      │
  │   [x] Make filesystems          4 s                                      │
  │   [x] Ready the filesystems     1 s                                      │
  │   [>] Copy your files back      running for 21 min                       │
  │   [ ] Make it bootable                                                   │
  │   [ ] Finish                                                             │
  │                                                                          │
  │ Now: copying your files back.                                            │
  │                                                                          │
  │ [=======================================                        ] 62 %   │
  │ 38.2 of 61.2 GB   184,233 files   about 14 min left                      │
  │                                                                          │
  │ Leave the computer on, with the stick and the network cable in, until    │
  │ this says Done.  You can walk away.                                      │
  │                                                                          │
  │                                < Cancel >                                │
  └──────────────────────────────────────────────────────────────────────────┘

 l: log | Tab: to Cancel | Enter on Cancel: stop (asks first) | Esc: nothing
```

- No focus at first: Enter does nothing until Tab reaches < Cancel >, so
  pressing Enter "to continue" never asks to stop.  Esc does nothing here.
- The stage labels are plain: partition, assemble, format, mount, restore,
  boot and close are "Make partitions", "Set up encryption" (or "Set up
  RAID and volumes", or both, from what the stage does), "Make
  filesystems", "Ready the filesystems", "Copy your files back", "Make it
  bootable", "Finish".  The log keeps bko-holt's names.
- Fed by the events: `stage`, `skip`, `cmd` (the "Now" line, in plain
  words per program, with the command itself in the log), `cmd_done`,
  `progress` (the bar and figures), `stage_done`, `failed`, `end`.  Time
  left is worked out from the rate over the last minute of `progress`
  (`bytes`, `total_bytes`); the event has no time-left field.
- Without `progress` events the bar is a timer only ("running for 21
  min").  A skipped stage shows `[-]` and "nothing to do".
- `l` shows the log's last 200 lines in a text view; Esc there comes back.
- `end` with exit 0, or with 7 (snapshots missing), goes to Done, once no run
  is left to start;
  `failed`, or `end` with any other exit, goes to Failure.  If bko-rescue
  restarts, it finds load still running and carries on here; a run it
  only followed goes to Done when it was the restore's last ("10d. A
  followed step's end").  While the bko-rescue that started the restore is
  still open, this one only looks on ("10e. A restore another bko-rescue
  still runs").  If it can't tell whether load runs, it keeps the restore's
  files and says so ("A restore may still be running"): with Look again, Go
  on and Shell, or, where systemd was asked to start it, 10b's screen.
- A dry run keeps its title ("What restoring lovelace would do"); each
  stage shows `[~]` and "would run N commands" once through.  Since
  holt-json.md's open question 5 (built 2026-12-09) its restore stage's
  archiver runs read-only (`runs_dry`): the "Now" line reads "reading the
  backup for what would be copied back", any `progress` fills the bar and
  figures as in a restore, and at `stage_done` its row shows
  `would_restore`'s figures, "would restore 184,233 files, 61.2 GB" (a
  figure the archiver didn't print is left out).  The line under the
  gauge reads "Nothing is written: commands are shown, and the backup is
  only read."  A stick's bko-holt before it gives no figures: the row says
  "would run 2 commands" as before.

### Cancel?

```text
 BackOtter rescue                                                        Restore





  ┌─────────────────────────── Stop the restore? ────────────────────────────┐
  │                                                                          │
  │ Your files are being copied back.  Stop interrupts the copy now; at      │
  │ any other step, the command running is let finish first.                 │
  │                                                                          │
  │ The disks are then half written: lovelace won't start from them.  The    │
  │ next screen can go on from where it stopped while this computer stays    │
  │ on; after a restart, the restore may have to start again from the        │
  │ beginning.                                                               │
  │                                                                          │
  │ Your backup is safe: nothing in it has been changed.                     │
  │                                                                          │
  │                        < Keep going >    < Stop >                        │
  └──────────────────────────────────────────────────────────────────────────┘





 Tab: buttons | Enter: press | Esc: keep going
```

- Focus starts on < Keep going >, and Esc means the same.
- Until the partition stage that Review confirmed has ended, its second
  paragraph is "When this question opened, this attempt had not erased the
  disks yet.  On the next screen, Try again starts again and erases them."
  Once that stage has begun, its first sentence is "The disks may be erased
  by then."  After Shell the second is "On the next screen, Try again asks
  you to confirm the disks again."
- < Stop > sends load a stop request: SIGTERM, which load honours between
  commands and passes to the archiver as SIGINT, so rustic-bko ends
  cleanly within seconds rather than at the end of the copy.  load has no
  such handler today; RT10 adds it.  The restore screen shows
  "Stopping..." until `end`, and Failure then says "Stopped by you"
  instead of an error.
- The copy runs again in full on a resume (see "Resume offer").
- "May have to" (holt-json.md's open question 40, built 2026-12-09):
  after a restart, Go on opens and copies again where it can (RT10o);
  only on the machine's own disk, or with a temporary key lost with the
  power, does the restore start again from the beginning.  Power off's
  question on Failure says the same: "After a restart, the restore may
  have to start again from the beginning: what this session knows of them
  goes with the power."

## 10a. Done

```text
 BackOtter rescue                                                           Done
  ┌────────────────────────── lovelace is restored ──────────────────────────┐
  │                                                                          │
  │   [x] Make partitions           [x] Set up encryption                    │
  │   [x] Make filesystems          [x] Ready the filesystems                │
  │   [x] Copy your files back      [x] Make it bootable                     │
  │   [x] Finish                                       in 36 min             │
  │                                                                          │
  │ At the next start, type the passphrase you chose for the disks.          │
  │                                                                          │
  │ After the first start:                                                   │
  │   - To have the disks unlock by themselves again (TPM2), run as root:    │
  │       systemd-cryptenroll --tpm2-device=auto /dev/nvme0n1p3              │
  │     Until you do, the computer asks for the passphrase at each start.    │
  │   - /srv is XFS now: check anything that relied on ext4 there.           │
  │                                                                          │
  │ The log is on the stick, in lovelace's folder.                           │
  │                                                                          │
  │ Remove the stick, then press Enter to restart into lovelace.             │
  │                                                                          │
  │                < Restart >    < Shell >    < Power off >                 │
  └──────────────────────────────────────────────────────────────────────────┘

 Tab: buttons | Enter: press | s: shell
```

- Focus starts on < Restart > (or < Warnings >, below).  Each "after the
  first start" line comes from `tokens` and `notes` (TPM2 or FIDO2 to
  enrol again, a renamed pool, a reformat, a new UUID).
- The log is written to the config partition (read-write only for this,
  then flushed and read-only again), as
  `backotter/machines/<install id>/restore-logs/<time>.log.gz`, and to the
  repository if reachable.
- A log whose stamp isn't later than every other log there removes none
  (holt-json.md's open question 26).  Done and Failure then say, after
  "The log is on the stick, in lovelace's folder.", in place of the path:
  "A clock looks wrong: another log there is stamped 2026-12-10 09:00:00
  UTC, later than this one (2026-11-23 14:26:30 UTC), so none was
  removed.  If that time is still to come, copy that log off."  When the
  text would pass the box's 17 rows (a token's note, a long hostname, a
  long error), the words go short: "A clock looks wrong, so no old log
  was removed."; and when that doesn't fit either, they go.  The
  screen's last line is never cut for them.
- What bko-holt warned of during the restore (its `warning` events, from
  every run; close's name each md member that isn't there, 2027-01-02)
  comes after the stages, each in its own words and whole: "the
  restored system may not find its root" is the end of a long one.  The
  commands' come first, then the archiver's.  When the 17 rows don't hold
  them all, the archiver's are left out first, then the clock's long
  words, then the commands'.  The line over those shown then says "There
  were 303 warnings (Warnings shows more):"; with none shown it is "There
  were 2 warnings.  Warnings shows them."
- < Warnings > (`w`) is there only when some aren't on the screen, and has
  the focus at first when a command's is one of them: Enter restarts, and
  it may be about that start.  Its text view lists up to 64 of the
  commands' and 64 of the archiver's from each run, then "And 238 more,
  not listed here."
- A warning given again as a stage runs again (Try again) counts once.
  The plain text mode shows five, and all under `w`.
- A dry run's Done and the screens of 10c, 10d and 10e show them the same
  way.  For a followed restore they are read from the events of its runs,
  as far as those are still there.  A stopped restore's (10b) are at the
  end of Raw output, under < Help >.
- If the stick is still in when < Restart > is pressed, a message says
  "Remove the stick first, or the computer may start from it again", with
  < Restart anyway >.
- No Back: nothing is left to go back to.
- `end` with exit 7, or its `snapshots_missing` (btrfs-snapshots.md, "When a
  snapshot fails"): the title says "lovelace is restored, but not all its
  snapshots", the warnings name them, and the text says that the system itself
  is complete, how many weren't restored completely, and that the backup still
  has them.  One that the backup hasn't got is only a warning.  If something was
  left of one, < Warnings > says how to get to it.  < Try again > runs the
  stages that `status` gives; it asks for the backup's password again, as the
  secrets are gone by then.
- A dry run's Done ("The dry run of lovelace is done") says "Nothing was
  written: 92 commands would have run, and none did.  Your disks are as
  they were.", then, where the archiver ran read-only (open question 5),
  "Read from the backup, it would restore 31,904 files, 710 MB." (and the
  archiver commands not run, `not_run`, whose files aren't counted).  From
  a stick's bko-holt before it, nothing about figures.  Its buttons are <
  Show the commands >, < Leave bko-rescue > and < Shell >.

With three warnings, one of them a command's:

```text
 BackOtter rescue                                                           Done
  ┌────────────────────────── lovelace is restored ──────────────────────────┐
  │                                                                          │
  │   [x] Make partitions           [x] Set up RAID and encryption           │
  │   [x] Make filesystems          [x] Ready the filesystems                │
  │   [x] Copy your files back      [x] Make it bootable                     │
  │   [x] Finish                                       in 0 s                │
  │                                                                          │
  │ There were 3 warnings (Warnings shows more):                             │
  │   - bko-holt: warning: the disk restored onto needs the mkinitfs feature │
  │     nvme, which /etc/mkinitfs/mkinitfs.conf doesn't name, and this       │
  │     mkinitfs has no such feature: left as it is; the restored system may │
  │     not find its root                                                    │
  │                                                                          │
  │ At the next start, type the passphrase you chose for the disks.          │
  │                                                                          │
  │ The log is on the stick, in lovelace's folder.                           │
  │                                                                          │
  │ Remove the stick, then press Enter to restart into lovelace.             │
  │                                                                          │
  │        < Restart >    < Warnings >    < Shell >    < Power off >         │
  └──────────────────────────────────────────────────────────────────────────┘

 Tab: buttons | Enter: press | s: shell | w: warnings
```

## 10b. Failure

```text
 BackOtter rescue                                                        Failure

  ┌─────────── Problem: the restore stopped at "Make it bootable" ───────────┐
  │                                                                          │
  │   [x] Make partitions           [x] Set up encryption                    │
  │   [x] Make filesystems          [x] Ready the filesystems                │
  │   [x] Copy your files back      [!] Make it bootable                     │
  │   [ ] Finish                                                             │
  │                                                                          │
  │ grub-install failed (exit status 1):                                     │
  │   grub-install: error: efibootmgr failed to register the boot entry:     │
  │   No such file or directory.                                             │
  │                                                                          │
  │ Your backup is safe: nothing in it has been changed.                     │
  │                                                                          │
  │ The log is on the stick, in lovelace's folder:                           │
  │   backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/               │
  │     restore-logs/20261123T141812Z.log.gz                                 │
  │                                                                          │
  │      < Help >  < Try again >  < Shell >  < Report >  < Power off >       │
  └──────────────────────────────────────────────────────────────────────────┘


 Tab: buttons | Enter: press | h: help | r: report | s: shell
```

- Focus starts on < Help >, which opens the stage's help screen (below).
- Fed by `failed` (stage, text, log) and `end`.  The stage's error is
  shown in full: in a text view if it's longer than the space here.
- A load that couldn't be started comes here too.  When systemd doesn't
  say whether it started it, the title is "Problem: the restore may be
  running", and the text says so: don't turn the computer off, don't start
  another restore; bko-rescue started again finds a restore that is
  running, and `systemctl status UNIT` in the shell tells whether it runs.
  It has only < Shell > (the focus) and < Leave bko-rescue >, and the
  session's files stay for the restore.  Started again, bko-rescue asks
  systemd first.  While that still doesn't say, this is its only screen,
  with < Look again > (the focus) before those two: nothing is wiped, and
  no other restore can be started.
- A restore that runs but can't be followed (its events file can't be
  opened) ends < Follow it > on the same kind of screen, "Problem: the
  restore can't be shown": it goes on by itself, why it can't be shown
  here, and not to start another until it has ended.  When no step of it
  runs and only the other bko-rescue is open, it says instead to go on
  there or to close that one, by its pid.
- < Try again > runs `status --json`, then `--only STAGE --commit` per
  stage of its `resume.stages` when it offers Go on, else from `next` to
  `close`.  Where Go on is refused and `next` is `open`, or is `boot` on
  files that this restore didn't copy, nothing runs: the screen "Nothing to
  try again" gives bko-holt's reasons (2027-01-01).  Nor does anything where
  Go on is refused and the plan has the stage `snapshots`, unless `next` is
  `partition`, `assemble` or `format`: the system there may be complete and in
  use.  The reasons are given in the same words for `mount`, `open` and `close`.
- That holds once the partition stage that Review confirmed has ended, and
  after a Go on.  Before, the confirmed erase is still to do: Try again makes
  Review's runs again from the first, whatever `next` is.  For Start again:
  `--only close` while `open` lists anything, `--only partition`, then
  `--through close`; for a first restore `--through close`.  Each has
  Review's `--erase` and other choices, under a new plan's hash.  Following
  `status` would go on with what was on the disks, an earlier restore
  perhaps; and after a partition stage that couldn't let go of what holds
  the disks it has no `next` ("Nothing to try again").
- That erases without asking, so only where the disks are shown to be as
  Review had them.  By `status`: the same marks (`partitioned`,
  `restore_started`, `restore_complete`, `boot`, `snapshot`) and `ours`, and
  nothing open that wasn't; nor nothing at all, where something was and no
  command of our runs ended well.  By the new plan: the same disks, each with
  the same `contents` (`used_bytes` too, where nothing was open: our close
  unmounts).  A partition stage of ours that began takes the marks off
  before its first command, so after one there must be none; and once it ran
  a command, a disk may also hold nothing.
- Otherwise Try again starts nothing.  It goes back to Disks, whose notice
  says "These disks may have changed since you confirmed them: confirm
  again.", and Resume and Review ask anew.  It does so too, with no look at
  the disks, once Shell was opened, or another load held the lock
  (`lock_held`), since Review: a restore may have been made there.  So too
  where `log/load.log` in bko-holt's `run_dir` (by its api document) isn't as
  our last run left it (another file, or another length): every `--commit`
  run that gets past its checks writes there as it begins, text mode's too,
  and a plan or a status never does.  A log that wasn't there and still isn't
  says nothing.  Where the api document names no `run_dir`, Try again always
  goes back to Disks: another load can't be told.
- The partition stage ran a command when its `cmd` event came (bko-holt
  writes it before it runs the command) or its `failed` event names one.
  Where it has LUKS ciphers to try, or something that holds the disks to let
  go of, those commands come first and wipe nothing; else its first is a
  disk's wipefs.
- Where the run's events broke off before that, and before `end`, Try again
  does the same only if `status` has partition `next`; otherwise Disks.
- After a partition stage that ended, `next` may be partition again (a stop
  in assemble or format, then closed).  `--erase` then only if `partitioned`
  has every target, no copy began (`restore_started`, `restore_complete`),
  and neither Shell nor another load came between; else Disks.
- Until the partition stage has ended, the help says of Try again: "Try again
  starts again and erases the disks."  Before it began, also: "This attempt
  has not erased the disks yet."  (Of this attempt alone: an earlier restore
  may have erased them.)  Where it goes to Disks for Shell or another load:
  "Try again asks you to confirm the disks again."
- < Shell > leaves the disks as they are, mounted at `/mnt/bko-target`, for
  a look or `bko-holt load` by hand.  < Report > runs the bug report
  (below).
- < Power off > asks first: "The disks stay as they are, half written.
  After a restart, the restore may have to start again from the beginning:
  what this session knows of them goes with the power." (open question 40).
  Before the erase has begun: "The disks stay as they are.  This attempt
  has not erased the disks yet.  After a restart, the restore has to start
  again from the beginning."  Until the partition stage has ended, or where
  Shell or another load came between, the same with no second sentence, and
  "may have to".
- A followed restore (one an earlier bko-rescue started) can't be tried
  again from here, its arguments were the other's: the text says to start
  again from the first screen, and < First screen >, in < Try again >'s
  place, goes there.  (While that bko-rescue is open: 10e.)
- No Back.

## 10d. A followed step's end

(10c, "Restart to go on", is Haiku's: `rescue-tui.md`, "Haiku: the restart
after partitioning".)

```text
 BackOtter rescue                                                        Restore


  ┌─────────────────── debian13-stack isn't restored yet ────────────────────┐
  │                                                                          │
  │   [x] Make partitions           [x] Set up encryption                    │
  │   [-] Make filesystems          [ ] Ready the filesystems                │
  │   [x] Copy your files back      [ ] Make it bootable                     │
  │   [ ] Finish                                                             │
  │                                                                          │
  │ That was one step of the restore, and not the last.  The bko-rescue that │
  │ ran it is gone, so nothing starts the rest.  Don't restart yet:          │
  │ debian13-stack may not start from these disks.                           │
  │                                                                          │
  │ Go on leads to the first screen.  Choose this machine, the same backup   │
  │ and the same disks there: bko-rescue finds the restore begun here, and   │
  │ offers to go on with it.                                                 │
  │                                                                          │
  │                          < Go on >    < Shell >                          │
  └──────────────────────────────────────────────────────────────────────────┘



 Tab: buttons | Enter: press | s: shell
```

- Go on and Start again are several runs of `bko-holt load`, and only the
  bko-rescue that started them has the ones still to come.  When it is
  gone (a crash, a closed SSH session) and the next one follows the run it
  left, that run's end isn't the restore's: this screen comes then, never
  Done.  `run.json` says how many runs come after the one it names
  (`steps_left`), and which stages those before it did or passed over
  (`done`, `skipped`), ticked here.
- A followed run that was the last goes to Done, and so does an ordinary
  restore, which is one run through every stage.
- An older bko-rescue's `run.json` has none of these.  Unless the run went
  through every stage by itself, the title is then "debian13-stack may not
  be restored yet", and the text says that the bko-rescue that ran it
  "didn't say whether more steps come after it".
- Focus starts on < Go on >, which goes to the first screen.  With the
  same machine, backup and disks, Resume offers to go on from what
  `status` finds.
- No < Restart > and no < Power off >: bko-holt's records of this restore
  are in memory.  No Back, and no log is saved, as the restore isn't over.

## 10e. A restore another bko-rescue still runs

```text
 BackOtter rescue                                                        Restore

  ┌─────────────────────────── Restoring lovelace ───────────────────────────┐
  │                                                                          │
  │   [x] Make partitions                                                    │
  │   [x] Set up encryption                                                  │
  │   [-] Make filesystems          nothing to do                            │
  │   [x] Ready the filesystems                                              │
  │   [x] Copy your files back      21 min                                   │
  │   [ ] Make it bootable                                                   │
  │   [ ] Finish                                                             │
  │                                                                          │
  │ Now: waiting for the next step.  The bko-rescue that runs this restore   │
  │ starts it, and may be waiting for you there (pid 411).  If you can't get │
  │ to it, end it from the shell here:                                       │
  │   kill 411                                                               │
  │                                                                          │
  │                                                                          │
  │                                                                     0:00 │
  │                                                                          │
  │                    < Leave bko-rescue >    < Shell >                     │
  └──────────────────────────────────────────────────────────────────────────┘

 Tab: buttons | Enter: press | s: shell
```

- A bko-rescue started while another is open (on another console, over
  SSH) and has a run going, or one still to start, only looks on.  Its
  first screen is "A restore is still running": "A restore of
  debian13-stack is open in another bko-rescue on this computer (pid 411).
  Follow it shows its steps here too, and changes nothing there.", with
  < Follow it > and < Shell >.
- `run.json` names the bko-rescue that wrote it (`owner`: its pid and, on
  Linux, its start time, so that a pid used again isn't taken for it); an
  older one's is known by the pid in its session's name.  With no start
  time to compare, any process of that pid counts as it: nothing an open
  one needs is wiped on a doubt.
- While it is open, nothing of its session is wiped here, not even at
  `keys_done` (it does that itself): the password, the key files and the
  layout are what its next run reads.  That run is followed by itself,
  from its first event on: `run.json` names it before it is started.
  When none has started after a second or so the screen above comes, and
  stays until one does.
- The restore's end while it is open: Done as below, and a step's end
  ("That was one step of the restore, and not the last.  The next one
  didn't start."), have only < Leave bko-rescue > and < Shell >.  Failure
  has < Help >, < Shell >, < Report > and < Leave bko-rescue >.  Restart,
  Power off, Go on, Try again and the log are the other one's.  Leave
  ends this bko-rescue only.
- Once it is gone, and no run it started goes on, its session's files are
  wiped and the usual end screens come: Done, 10b with < First screen >,
  10d with < Go on >.  Whether it is gone is looked at when a run ends,
  while the next one is waited for, and after a Shell: `kill 411` there
  ends one that can't be got to (an SSH session that hangs, say).  Gone
  while it was starting a run, it leads back to the first screen, which
  asks systemd whether that run is there (10b).

```text
 BackOtter rescue                                                           Done




  ┌─────────────────────── debian13-stack is restored ───────────────────────┐
  │                                                                          │
  │   [x] Make partitions           [x] Set up encryption                    │
  │   [-] Make filesystems          [x] Ready the filesystems                │
  │   [x] Copy your files back      [x] Make it bootable                     │
  │   [x] Finish                                       in 0 s                │
  │                                                                          │
  │ The bko-rescue that ran this restore is still open (pid 411): restart    │
  │ from there.  If you can't get to it, end it from the shell here:         │
  │   kill 411                                                               │
  │                                                                          │
  │                    < Leave bko-rescue >    < Shell >                     │
  └──────────────────────────────────────────────────────────────────────────┘





 Tab: buttons | Enter: press | s: shell
```

## Problems and their help

Every problem has a help screen: what happened, why, and what to do, in
plain words, the "backup is safe" line, and < Raw output > (`o`), which
shows the program's own text in a text view.  A fix is offered only where
it's known and safe, only as a button the user presses, and never with the
focus on it at first.  Otherwise the help screen offers Try again, Shell
and Report.

The codes come from two places.  bko-holt's are for `holt-json.md` (D12):

- `too_small`: a candidate's refusal, with how much smaller.  Fix: shrink
  the system partition (the offer up to 10 %, the decision screen beyond
  that), when the data fits, or another disk.
- `data_wont_fit` (new): a smaller candidate whose largest partition
  can't hold its data, with the figures: the space used at the backup,
  what it needs with the margin, and the most it could get.  No fix but
  another disk.
- `target_too_small` (new): a plan problem, a disk given by `--map` that
  the layout doesn't fit.  Fix: the same.
- `not_mapped`: a plan problem.  Fix: back to Disks.
- `key_needed`: a plan problem.  Fix: back to Passphrases.
- `lv_unread`: a plan problem, an LV whose content the dump couldn't read.
  Fix: < It may come back empty >, which asks about that LV alone ("Come
  back empty?", the focus on No).  A yes passes `--accept-empty VG/LV` from
  then on, Review plans again and lists it under Changes; another such LV
  is asked about in its turn.  Another snapshot or machine asks again.
- `luks_unread` (2026-12-22): a plan problem, a LUKS2 volume whose header
  metadata the backup couldn't read, so how it was encrypted isn't known.
  Fix: < Use the defaults >, which asks about that `dev` alone ("Use the
  default encryption?", the focus on No, Esc no), saying what isn't kept
  and that the files are restored as before.  A yes passes
  `--accept-luks-defaults DEV` from then on; Review plans again and lists
  it under Changes.  Not for a `dev` already accepted, nor where the
  problem says `accept` false (the flag can't make it).  Another snapshot or
  machine asks again, and so does leaving an old disk out.
- `only_copy` and `fs_unrecognised` (audit 2026-12-14 A27 and A18; list
  A, entry 4): plan problems, a filesystem whose files, or some of them,
  aren't in the backup.  `only_copy`: their only copy is on a disk this
  restore wipes.  `fs_unrecognised`:
  bko-holt recognises nothing on it.  Fix: < It may be erased > or < It
  may come back empty >, which asks about that `dev` alone ("Erase its
  only copy?" or "Come back empty?", the focus on No, Esc no), naming the
  device, its type and mount point, and for `only_copy` the disk it is on,
  as the problem carries them, and saying that its files are lost.  Where
  `only_copy` can't say that it is there (2026-12-22), nor does the
  question: with `unread` it is "Erase what can't be read?" and gives the
  reason, with `undated` it says that an earlier restore may have made
  what is there.  With `lvs` (2026-12-25), several LVs in one problem, the
  problem's screen lists them all, and its fix asks about each in turn, until a
  No; it says to mount them, but not where none has a `way` (2026-12-28, beside
  a system backed up as its own partitions).  With `disks` (2026-12-28: beside a
  raw volume on such a system's data disk) there is a second fix, < Leave the
  disk out >, which asks as `disk_not_in_backup`'s does, and the help says that
  the volume's image isn't written then; bko-stick-restore asks the same once
  the disks are chosen, and names `--accept-empty` for the other way.  With
  `partitions`, an md array's, the words say to mount them and back up again
  only where there is a `way` (2026-12-28).  With `datasets` (2026-12-28), a ZFS
  pool's volumes and datasets, it is "Erase what the backup lacks?": why the
  backup lacks them, what a yes erases and the question come first, and then
  the name of each, however many (the text scrolls; past 64 KiB of names, how
  many more there are).  The problem's own screen shows bko-holt's text, or,
  where that is too long for it, how many parts of the pool it is about.  To
  keep them: `way`, "and back up again", or copy them off; with `way` null (a
  volume is among them) only the latter.  With `unrecognised` (2026-12-28), what
  bko-holt knows by its name alone, the question says that the restore erases it
  and puts nothing of it back, never that it is made anew, whatever the `why`;
  Changes says "sda3 is erased: what is on it isn't in the backup", and
  bko-stick-restore heads it "Erased".  With `seed_of`, a btrfs's seed device, it is "Leave the
  seed device empty?": the files are in the backup, and go to the drive
  that was added; where it names several btrfs, the words are of all of
  them, and with `why` those of one this doesn't know, as it may be of one
  of them only.  A yes
  passes `--accept-empty DEV` from then on; Review plans again and lists
  it under Changes.  `only_copy`'s `why` (2026-12-24, plan.rs `Lack`) says
  why the backup hasn't the files, and chooses the words of the question,
  of the help and of the line under Changes:
  - `unmounted`, or no `why` (an older bko-holt): it was mounted nowhere, so
    the backup has none of its files; it is made anew, EMPTY.  To keep them:
    mount it and back up again, or copy off what it holds.  With `way` null
    (a partition beside a system whose backup is its own tree only) a new
    backup wouldn't have them, mounted or not: copy them off, or back them up
    another way.
  - `hidden`: something else was mounted over it and hid it, so the backup
    has none of its files; it is made anew without them (not "empty": it may
    get the files of the one that hid it).  To keep them: `way`, as it is,
    "then back up again, or copy off what it holds"; with `way` null as for
    `own_tree`.
  - `hidden_part`: the backup has only part of its files, as something else
    was mounted over the others; "Erase what the backup lacks?".  To keep
    them: as for `hidden`.
  - `part`: the backup has only part of its files, as only directories of it
    were mounted; the rest as for `hidden_part`.
  - `own_tree`: a backup of this system holds the system's own partitions
    only, and it isn't one, though it was mounted; it is made anew, EMPTY.
    To keep them: copy them off, or back them up another way, as a new backup
    of this system wouldn't have them either.
  - a word bko-rescue doesn't know: the backup has none of its files, or not
    all of them; "Erase what the backup lacks?"; copy them off, or back them
    up another way.

  Changes says "sdb2 comes back empty: its content isn't in the backup", or
  for `hidden`, `hidden_part`, `part` and a word it doesn't know "sdb2 comes back
  without the files the backup doesn't have".  bko-stick-restore says the
  same on its confirm screen, for each `--accept-empty DEV`, and heads those
  four "Comes back without the files the backup doesn't have", not "Comes
  back EMPTY".
  No fix for an `fs_unrecognised` whose `mount` is
  `/`, which bko-holt can't leave out, nor for a `dev` already accepted.
- `zfs_stale_pool` (audit 2026-12-14 list A, entry 6; A14): a plan
  problem, an exported ZFS pool with the backed-up pool's name but another
  GUID, which no backup has, on a disk this restore wipes (an old
  install's leftover pool on a reused disk, say).  Fix: < It may be erased
  >, which asks about that `dev` alone ("Erase an old pool?", the focus on
  No, Esc no), naming the device, the disk it is on, the pool's name and
  both GUIDs, and saying that the backup has none of its data and the
  restore erases it.  For a pool on LUKS or md (review-today P-5), it also
  says what the pool is in and where ("dm-3, in a LUKS container on sdb2,
  on ..."), from the problem's `container` and `container_at`.  With
  `unread` (2026-12-22): "Erase what can't be read?", as `only_copy`'s.  A yes
  passes `--accept-empty DEV` from then on; Review plans again and lists
  it under Changes.  Not for a `dev` already accepted.
- `only_copy` with `left_out` (QA 22): the backup says that bko-backup left
  something out, and a disk this restore erases isn't blank.  One question
  for each such disk ("Erase this disk?", the focus on No, Esc no): what
  isn't in the backup, and that everything on the disk is erased.  A yes as
  for the others, but asked again once another disk is chosen or one is left
  out.
- `zfs_not_imported` (QA 2): a plan problem, a ZFS pool that wasn't
  imported when the backup was made.  Fix: < It may come back empty >,
  which asks about that pool alone ("Restore without a pool?", the focus on
  No, Esc no), naming it, its GUID and the device.  A yes as for the others.
- `boot_area_missing` (2026-12-22): a plan problem, a boot area the backup
  has no copy of, as it couldn't be read or was too big to keep: an EFI
  system partition nothing mounted, a boot partition, or the boot code at a
  disk's start.  Fix: < Go on without it >, which asks about that `dev`
  alone ("Restore without it?", the focus on No, Esc no), saying what it
  holds, whether the restored system starts without it (from `boots` and
  `loader`) and what is left to do (`again`).  A yes passes
  `--accept-empty DEV` from then on; Review plans again and lists it under
  Changes, and Done repeats `again` ("Not in the backup, so still to
  do:"); where that doesn't fit its box, Done has one line and < To do >,
  which shows it ("Still to do").  Not for a `dev` already accepted.  Another snapshot or machine
  asks again, and so does leaving an old disk out or choosing another disk
  for one (`again` names the new disk's partition).
- `disk_not_in_backup` (audit 2026-12-14 A6, 2026-12-18): a plan
  problem, an old disk of which the backup has no files, on a system whose
  backup is its own tree only (KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu
  Core, ZimaOS, SteamOS); restoring it would erase its new disk and leave it
  empty.  Since 2026-12-24 the backup may have the image of a raw volume on
  it (the problem's `images`; none, or an older bko-holt that has no such
  field: it has nothing of that disk).  The question then says that this image
  is all it has of the disk, and would be all that is written back; that,
  left out, the image isn't written either and stays in the backup.  So do
  the help and the line under Changes ("..., and the image of the volume
  nas/blob isn't written"), and bko-stick-restore's question and confirm
  screen.  Disks asks once, when its first plan has it and before a disk
  is chosen for it ("Leave a disk out?", the focus on No, Esc no): a yes
  passes `--leave-out-disk SRC` for each of the problem's `disks` from
  then on, drops their `--map`, and the overview shows the disk "left
  out"; Enter on that row asks again, and No takes it back in.  Review's
  problem has the same fix, < Leave the disk out >, asking the same;
  Review then plans again and lists it under Changes.  Another snapshot
  or machine asks again.
- `unsupported` with `leave_out_vg` (the user, 2027-01-01): a volume group
  that LVM can't make or activate again (an exported one, one of two with the
  same name, one with a PV bigger than its device), where everything else can
  be restored.  bko-rescue offers only what is in that field; it never decides
  which groups are fit.
  - Disks asks once, when its first plan has it ("Leave a volume group out?",
    the focus on No, Esc no): bko-holt's reason (`says`) and each thing that is
    missing without the group (`missing`).  With several ways (two groups with
    one name) a list comes first ("Which volume group?": each one's devices,
    UUID and mounts; Back leaves none out), then the question about that one.
  - A yes passes `--leave-out-vg` with the way's `vgs` on every load from then
    on: the plans, the status, and the run, one gone on with after a restart of
    the computer too.  It answers nothing else.  What was accepted before is
    asked again, and the serials are typed as ever.
  - With No the restore can't start: Review has the problem, and its fix, < Leave the
    group out >, asks the same.  After a yes there the status is read again,
    and a restore that was begun is asked about again (Resume offer).
  - A group that the restored system needs (`needed`) is never offered: the
    help says so, and bko-holt's text says why.
  - Review's Changes and Done say what is missing, from the plan's
    `vg_left_out` note.  Where that doesn't fit Done's box, it has one line and
    < Missing >, which shows it all.
  - If another disk is chosen and bko-holt can make the group after all, it is
    back in, and Disks says so.  Another snapshot or machine asks again.
  - What the group's own disk still holds of it is an `only_copy` with `vg`:
    its question says that the restore erases it and makes nothing there.
  - A bko-rescue that only looks on at another one's restore ("A restore
    another bko-rescue still runs") has no plan, so its Done doesn't say it;
    bko-holt's close writes it to the log.
  - The same program runs on every rescue stick, so Linux, BSD, illumos and
    Haiku don't differ here.  It comes with the next images.
- `raw_image_missing`: a plan problem, the snapshot lacks an image the plan
  needs.  With an `lv` (2026-12-22: a raw volume the backup hasn't): the
  fix `lv_unread` has, saying that the volume isn't in the backup, that
  its only copy may be on a disk this restore erases, and where the
  restored fstab still names it (`mount`).  Without one (a raw partition,
  an image of the wrong size, a listing that failed, a raw volume that load
  makes something on, such as a LUKS container): no fix, another snapshot;
  for the last bko-holt's text says to dump and back up the source again.
- `dump_misread` (audit 2026-12-14 Batch 4): a plan problem, something the
  dump read wrongly that would fail after the wipe or come back as other
  bytes the restored system names (`what`: `fs_type`, `fat_label`,
  `label`, `mount_point`, `root_line`).  No fix: bko-rescue has no screen
  of its own for it yet, so it is shown as a code it doesn't know (below):
  bko-holt's text, which says what to change on the source (an ASCII or
  UTF-8 label, fstab by UUID=) before backing up again, or for `fs_type`
  to dump again, and the restore blocked.
- The reformat refusals: plan problems with `--reformat`.  No fix: shown
  on Advanced, where another type can be chosen.
- `wrong_passphrase`: not bko-holt's code but bko-rescue's reading of a
  `failed` event in `assemble` from `cryptsetup open` (plan opens no
  containers, so it can't know).  Fix: ask for the passphrase again.
- `stage_failed`: any other `failed` event.  Fix: per program where one
  is known (below), else Try again, Shell, Report.
- `bystander_touched`, `target_bystander`, `erase_bystander` (approved
  2026-12-09 by the user): plan problems of a disk `--only-disk` leaves
  alone.  The restore is blocked; the help names the disk and shows
  bko-holt's why.  Fix: Go back and change it (Disks); or disconnect the
  disk and Try again.
- A code bko-rescue doesn't know: its text is shown and the restore is
  blocked.  Try again, Shell, Report.

bko-rescue's own, from its `rustic-bko snapshots` and sftp runs:

- `repo_unreachable`: no route to the server.  Fix: back to Network.
- `repo_not_found`: the server answers, but there's no repository at that
  address.  Fix: Type a location.
- `repo_login_failed`: the sftp login was refused, or the server's key
  isn't the one the stick has.  By ssh's words (built 2026-12-10, approved
  2026-12-09 by the user): refused ("Permission denied"), the "use a key"
  words (bko-rescue logs in with an SSH key only, never a password) and
  < Use a key file > (Log in); the key changed, its own words and Type a
  location; no key known, its own words and Try again; anything else, the
  first words and < Use a key file >.  Shell and Report on each.
- `wrong_password`: rustic-bko's "wrong password".  Fix: ask again, with
  the hint from the second wrong one on.
- `repo_id_mismatch`: the repository's ID isn't the stick's
  (`stick-config.md`, "Which copy wins").  Its own help screen: these
  aren't the backups the stick knows for this machine.  Back to Machine,
  Type a location, Shell, Report; never a silent switch.
- `repo_error`: anything else rustic-bko reports (a damaged repository, a
  crash).  Try again, Shell, Report.
- `holt_no_sftp` (holt-json.md's open question 50, 2026-12-14): an sftp
  address, and the stick's bko-holt has no `ssh_key` in its api (it is
  from before `--ssh-key`, so every restore from the server would fail at
  its first plan).  Shown on Repository before the host key or a
  password.  Fix: Type a location (a copy on a disk or a REST server),
  Another machine; Shell, Report, Back.  No Try again.
- `holt_no_login` (bko-backup.md, BB12): the same for a REST address with a
  login and a bko-holt without `repo_file` in its api.

### With a fix: the disk is a little smaller

```text
 BackOtter rescue                                                          Disks



  ┌───────────────────── This disk is a little smaller ──────────────────────┐
  │                                                                          │
  │ Old disk 1 (Samsung SSD 870 EVO 500GB) was 500 GB.  The disk you chose,  │
  │ KINGSTON SA400S37480G, is 480 GB: 20 GB smaller, so the partitions as    │
  │ they were don't fit.                                                     │
  │                                                                          │
  │ The system partition can be made smaller to fit.  It is shown as /, and  │
  │ holds the operating system and the home folders.                         │
  │   / will shrink from 465 GB to 445 GB, by 4.3 %.                         │
  │   Space used on /: 41.7 GB, so it fits with room to spare, not counting  │
  │   any snapshots.                                                         │
  │   The other partitions stay as they were.                                │
  │                                                                          │
  │ Or choose another disk.                                                  │
  │                                                                          │
  │    < Shrink the system partition >  < Another disk >  < Raw output >     │
  └──────────────────────────────────────────────────────────────────────────┘



 Tab: buttons | Enter: press | o: raw output | Esc: back to the disk list
```

- Focus starts on < Another disk >: a fix is never the default.
- Fed by the `too_small` refusal (how much smaller), and by a second
  `plan --json` with `--fit SRC=PCT`, PCT being the smallest whole
  percentage that fits (here 5; the partition shrinks by 4.3 %).  Its
  notes give the new sizes and its problems say whether the files fit.
- The offer is made up to 10 %, when the data fits (decided 2026-11-24).
  Beyond 10 % the decision screen below is shown instead, when the data
  fits with the margin.  When it doesn't fit, the disk can't be chosen,
  however small the shrink ("Too small for the data").  `--fit` takes up
  to 99 % (`FIT_PCT_MAX`, `load/mod.rs`, since RT10n) and `--fit SRC=fill`
  any shrink past it, so the data decides.  A stick whose bko-holt lacks
  `fit_per_disk` changes no size: a smaller disk's row can't be taken,
  and says "This stick's bko-holt can't change partition sizes (it has no
  --fit) ...".  When bko-holt can't fit the layout at all (fit's
  notes give the reason, for the layouts it doesn't resize), there's no
  shrink button, and the text gives that reason in words.
- `--fit SRC=PCT` fits that disk only, so no other disk grows with it
  (before RT10n, `--fit-largest` grew the others and the screen said so).
- < Shrink the system partition > keeps the mapping with the flag; Review
  then says "/ (the system partition) shrinks from 465 GB to 445 GB".  The
  grow offer for a disk a little bigger is the same screen, worded "This
  disk is a little bigger" and "/ will grow".
- Esc and < Another disk > go to the disk's list.

### A bigger difference: the user decides

A variant: old disk 1 put on a 320 GB disk, a WDC WD3200AAKX.  The
system partition would lose 38.7 %, more than the offer's 10 %, and the
41.7 GB it uses fits in 285 GB with room to spare.

```text
 BackOtter rescue                                                          Disks
  ┌───────────────── This disk is much smaller: you decide ──────────────────┐
  │                                                                          │
  │ Old disk 1 (Samsung SSD 870 EVO 500GB) was 500 GB.  The disk you chose,  │
  │ WDC WD3200AAKX, is 320 GB: 180 GB smaller.                               │
  │                                                                          │
  │ To fit, the system partition (/) would shrink by 38.7 %:                 │
  │   Old size:    465 GB                                                    │
  │   New size:    285 GB                                                    │
  │   Space used:  41.7 GB at the backup, so it fits with room to spare, not │
  │   counting any snapshots                                                 │
  │ The other partitions stay as they were.                                  │
  │                                                                          │
  │ This stick offers a shrink of up to 10 % with a button.  This is more,   │
  │ so you decide, and nothing is chosen for you.                            │
  │                                                                          │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ ( ) Shrink / to 285 GB and restore onto WDC WD3200AAKX             │  │
  │  │ ( ) Choose another disk                                            │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │                                                                          │
  │                  <  OK  >    < Raw output >    < Back >                  │
  └──────────────────────────────────────────────────────────────────────────┘

 Arrows: choose | Tab: buttons | Enter: OK | o: raw output | Esc: back
```

- No row is chosen at first, as on Machine: OK says "Choose one first"
  until an arrow moves the focus onto a row.  Neither answer is the
  default, and Enter before an arrow has moved the focus does nothing.
- The sizes are stated plainly: the old and new disk, the partition's old
  and new size, the percentage, and the space used at the backup.  There
  is no upper limit on the percentage: the data decides.  A disk the data
  wouldn't fit never gets this screen ("Too small for the data").
- Fed as the offer is: `too_small`, then `plan --json` with
  `--fit SRC=39`, the smallest whole percentage that fits.
- Shrink keeps the mapping with the flag; Review says "/ shrinks by
  38.7 %, from 465 GB to 285 GB, as you chose".  Choose another disk,
  Back and Esc go to the disk's list.
- A shrink of 51 to 99 % whose data fits gets this screen like any other
  (since RT10n), and so does one past 99 % whose data fits (since its
  review fixes): bko-holt says `smaller` with `fill`, and Shrink passes
  `--fit SRC=fill`.  Only an older bko-holt's `beyond_limit` (a shrink
  the data would allow but its `--fit` couldn't take) still gets the
  screen with the sizes and the space used, "This stick's bko-holt can't
  shrink a partition this far, though the data would fit: this disk
  can't be used here.  A newer stick image can.", and only the Choose
  another disk row.

### A stage's command failed

```text
 BackOtter rescue                                                        Failure



  ┌───────────── Problem: the boot loader couldn't be installed ─────────────┐
  │                                                                          │
  │ What happened: your files are all back, but grub-install couldn't add    │
  │ lovelace to this computer's list of things to start (its boot menu).     │
  │                                                                          │
  │ Why: the stick was started in UEFI mode, so the list can be written,     │
  │ but this computer refused the new entry.  Some computers do.             │
  │                                                                          │
  │ What can be done: put the boot loader where every UEFI computer looks    │
  │ for it by itself, with no entry in the list.  It starts the same way.    │
  │                                                                          │
  │ Your backup is safe: nothing in it has been changed.                     │
  │                                                                          │
  │   < Install without an entry >  < Shell >  < Report >  < Raw output >    │
  └──────────────────────────────────────────────────────────────────────────┘




 Tab: buttons | Enter: press | s: shell | r: report | o: raw output | Esc: back
```

- Focus starts on < Shell >: the fix is offered, not chosen.  Esc goes
  back to Failure.
- < Install without an entry > runs `--only boot --removable --no-nvram
  --commit`, then `--only close --commit`, after the user's OK in a
  yes/no box that says what it does.
- The text is chosen by the stage, the program and what bko-rescue sees:
  started in UEFI mode or not (`/sys/firmware/efi`, or each system's own
  test).  Started in BIOS mode, it says instead: "Why: the stick was
  started in the older BIOS mode, where that list can't be written.  What
  to do: restart, and press F12, F11, F8 or Esc while the maker's logo
  shows.  Pick the stick's entry with UEFI in its name.  You will be asked
  again for the machine, the keyboard, the backup password, the backup,
  the disks and the passphrase; then bko-rescue offers to go on."  It
  promises the files aren't copied again only once load marks the copy
  complete (RT10); until then it says "the files are copied again".
- An unknown failure gets a general text ("a command bko-holt runs
  failed"), the command's output, and Try again, Shell and Report.
- `o` shows the command line, its exit status and its last output, from
  the `failed` event and the log.
- Nothing here changes the disks without the user's OK.

## The bug report

`r` or < Report > on Failure or any help screen.  It runs `bko-holt
report-bug --output FILE` (redacted by default), saves the file to the
stick's config partition, flushes, then says where it is.

```text
 BackOtter rescue                                                         Report
  ┌────────────────────────────── Report saved ──────────────────────────────┐
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░                                            │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░   The report is on this stick, in its      │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░   BACKOTTER partition:                     │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░     backotter/reports/                     │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░       bko-report-20261123-142630.txt       │
  │ ░░░                       ░░░                                            │
  │ ░░░      QR CODE          ░░░   Plug the stick into another computer,    │
  │ ░░░    placeholder        ░░░   open an issue at                         │
  │ ░░░  version 2, 29 x 15   ░░░     github.com/mchobbit/backotter/issues   │
  │ ░░░                       ░░░   and attach the file, or scan the code    │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░   with a phone to open that page.          │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░                                            │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░   You need a free GitHub account.  If      │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░   you have none, send the file to          │
  │ ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░   whoever set up your backups.             │
  │                                                                          │
  │ No passwords or keys are in it.  The hostname, serials, UUIDs and user   │
  │ names are replaced by stand-ins.  Advanced makes one that keeps them.    │
  │                                                                          │
  │                 <  OK  >    < View it >    < Advanced >                  │
  └──────────────────────────────────────────────────────────────────────────┘
 Tab: buttons | Enter: press | v: view the report | Esc: back
```

- Focus starts on OK, which goes back to the screen that asked.
- The file goes to `/backotter/reports/bko-report-YYYYMMDD-HHMMSS.txt`
  (UTC), report-bug's own default name, on the config partition, mounted
  read-write for this only, then `fsync` and a read-only remount.
- The QR code holds the issue URL in upper case
  (`HTTPS://GITHUB.COM/MCHOBBIT/BACKOTTER/ISSUES`), since a version 2 code
  holds upper case only in alphanumeric mode; the text shows it in lower
  case, as people type it.  Both open the same page (to be tested: open
  question 4).  bko-holt's own link (`ISSUES`, `/issues/new/choose`) is to
  change to `/issues` to match.
- The code is drawn with `▀▄█` where the profile has half-blocks (UTF-8
  consoles); elsewhere the box is the text alone, full width.
- No config partition: it goes to the backup drive when that's a local
  disk (`report/` beside the repository), else it stays in RAM at
  `/run/bko-rescue/` and the screen says "It's in this computer's memory
  only: it's lost when the computer is turned off", with < Shell > to
  copy it somewhere.
- < View it > opens the text view on the file, so the user sees what
  would be shared.
- < Advanced > opens the screen below.  It has no letter, so it is never
  pressed by a stray key.  The redacted report stays the default: it is
  made first, every time, and is the only one the QR code and the issue
  link are for.
- Nothing is sent from the stick: it only saves files.

### Advanced: a report that isn't redacted

```text
 BackOtter rescue                                                         Report
  ┌───────────────── Advanced: a report that isn't redacted ─────────────────┐
  │                                                                          │
  │ The report you saved replaces these with stand-ins.  This one keeps      │
  │ them as they are:                                                        │
  │  ┌────────────────────────────────────────────────────────────────────┐  │
  │  │ lovelace's hostname and machine-id                                 │  │
  │  │ disk serials and WWIDs, such as 2318E6F3A9C1                       │  │
  │  │ the UUIDs and GUIDs of disks, partitions and filesystems           │  │
  │  │ partition and filesystem labels, such as "photos"                  │  │
  │  │ user names, and MAC, IP and e-mail addresses                       │  │
  │  │ ZFS GUIDs, hostids, disk signatures and FAT serials                │  │
  │  │ the backup's address (sftp://nas.local/...) and key-file paths     │  │
  │  └────────────────────────────────────────────────────────────────────┘  │
  │ Neither report holds a password, a passphrase or a key.                  │
  │                                                                          │
  │ GitHub issues are public: anyone can read them.  Don't attach this       │
  │ report to an issue.  Share it privately: with whoever set up your        │
  │ backups, or with the developer if they ask for it.                       │
  │ To make it, type YES:  [     ]                                           │
  │                                                                          │
  │                         < Make it >    < Back >                          │
  └──────────────────────────────────────────────────────────────────────────┘
 Type YES | Tab: buttons | Enter: make it, once YES is typed | Esc: back
```

- Focus starts in the field.  < Make it > and Enter do nothing until the
  field holds YES (either case); until then they say "Type YES to make
  it, or Esc to go back".  So the unredacted report is never made by
  Enter alone.
- The list is what `redact.rs` hides (its `Kind`s): hostnames,
  machine-ids, UUIDs and GUIDs, serials and WWIDs, labels, user names,
  MAC, e-mail and IP addresses, other identifiers, key-file paths, and the repository
  and password-file paths.  The stand-ins are listed by kind, with the
  examples taken from this machine.
- It runs `bko-holt report-bug --no-redact --output FILE`, with FILE the
  redacted report's name plus `-UNREDACTED`, beside it:
  `backotter/reports/bko-report-20261123-142630-UNREDACTED.txt`.  The
  file's own first line already says "NOT redacted".
- Then "Report saved" is shown again, naming both files, without the QR
  code, and with "The UNREDACTED file is for sharing privately: don't
  attach it to an issue" in place of the GitHub lines.
- The stick's BACKOTTER partition already holds these identifiers (each
  machine's `system.json` has them), so the file adds no new kind of
  data to the stick.  It is kept with the other reports, as one pair with
  the first (open question 9, settled).
- Back and Esc go to "Report saved" with nothing made.

## The ASCII fallback

The Restore screen as it looks on DragonFly's syscons, illumos in VGA
text mode, every serial console (`vt100`, `vt220`) and ssh with a locale
that isn't UTF-8.  Box characters become `+`, `-` and `|`; the bar stays
reverse-video spaces (`=` here, as above).  NetBSD and OpenBSD wscons draw
the UTF-8 lines with DEC special graphics instead.  On a serial console
colour is off unless asked for (D3).

```text
 BackOtter rescue                                                        Restore

  +--------------------------- Restoring lovelace ---------------------------+
  |                                                                          |
  |   [x] Make partitions           2 s                                      |
  |   [x] Set up encryption         9 s                                      |
  |   [x] Make filesystems          4 s                                      |
  |   [x] Ready the filesystems     1 s                                      |
  |   [>] Copy your files back      running for 21 min                       |
  |   [ ] Make it bootable                                                   |
  |   [ ] Finish                                                             |
  |                                                                          |
  | Now: copying your files back.                                            |
  |                                                                          |
  | [=======================================                        ] 62 %   |
  | 38.2 of 61.2 GB   184,233 files   about 14 min left                      |
  |                                                                          |
  | Leave the computer on, with the stick and the network cable in, until    |
  | this says Done.  You can walk away.                                      |
  |                                                                          |
  |                                < Cancel >                                |
  +--------------------------------------------------------------------------+

 l: log | Tab: to Cancel | Enter on Cancel: stop (asks first) | Esc: nothing
```

- Focus, keys and events as on the UTF-8 screen; only the glyphs differ.
- The byte budget, with the figures line counted: a second's update is
  the bar's changed cells (a move and one attribute run, under 20 bytes)
  plus the figures' changed runs (the GB, the file count, now and then the
  percentage and time left: three or four runs of a move and a few
  digits, 30 to 50 bytes).  That's 50 to 70 bytes a second, over the
  40-byte gauge step of `rescue-tui.md`'s "Byte budget", which counts the
  bar alone, but 5 to 7 % of a 9600-baud line.  On a slow serial line (19200
  baud or less, by the speed the line is set to, as the profile's slow
  refresh goes: an older DragonFly stick's 9600-baud console; images since
  rescue-tui.md's open question 2 run it at 115200) the figures are updated
  every 5 s, the bar every second.
- The QR code is never drawn in ASCII; the report screen shows its text
  full width.

## Plain mode

`--plain` (from the boot menu's plain entry, `P` on the first screen, or
`p` on the too-small notice): the same questions, one line at a time, as
`rescue-tui.md` ("Plain mode") draws them, for a screen reader or a serial
log.  No escape sequences; nothing rewrites a line.  Choices are numbered
or lettered, and every screen ends with a `Choose [...]:` prompt.  The
transcripts below show the screens that lean most on looks.

The keyboard offer and the password, with two wrong tries.  Nothing typed
for the password is echoed.  An empty line shows the other choices, so no
password can be mistaken for a command.

```text
Keyboard for the password
lovelace used a German keyboard (de, nodeadkeys) when it was backed up.
This stick is set to English (US).
  1) switch to German for the password   2) keep English (US)
  3) another layout
Choose [1-3]: 1
Keyboard set to German (de, nodeadkeys).
The backup password
lovelace's backups are kept at sftp://nas.local/backotter/lovelace.
Type the backup password, or press Enter alone for other choices:
That password didn't open the backups.  Check Caps Lock and the keyboard.
Type the backup password, or press Enter alone for other choices:
That password didn't open the backups either.  Tries so far: 2.
Your hint, saved when the backups were set up:
  "the boat's name, then the year we moved"
Type the backup password, or press Enter alone for other choices:
  k) keyboard   r) use the recovery key instead   b) back
  t) type the password again
Choose [k, r, b, t]:
```

Disks:

```text
BackOtter rescue (plain mode)
Disks
lovelace had 2 disks.
Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system.
  Goes to: CT1000P3PSSD8, 1.00 TB, serial 2318E6F3A9C1.  Chosen by you.
  It will be ERASED, then filled from the backup.
Old disk 2: WDC WD20EFRX-68EUZN0, 2.00 TB, /srv.
  Goes to: the same disk, found by its serial WD-WCC4M5XK7HPL.
  It will be ERASED.  Anything saved on it after 22 Nov 2026 is lost.
Not used: KINGSTON SA400S37480G, 480 GB, serial 50026B7782A1F3C4.
  It has data: 1 partition, ext4 "photos", 312 GB used.
Not offered: SanDisk Ultra, 32 GB: this stick.
  1) change where old disk 1 goes   2) change where old disk 2 goes
  o) these are right   b) back   s) shell
Choose [1-2, o, b, s]:
```

Review: each erased disk is read out with its serial spelled one character
at a time, so a screen reader says each letter, then the last six are
asked for one disk at a time.

```text
Review
Restore lovelace (Debian 13) from the backup of 22 Nov 2026 02:00 CET.
Backed up from a different computer.
No disk is changed before you go on from here.  Back is safe.
These disks will be ERASED, then filled from the backup:
  Disk 1: CT1000P3PSSD8, 1.00 TB, serial 2 3 1 8 E 6 F 3 A 9 C 1
  Disk 2: WDC WD20EFRX-68EUZN0, 2.00 TB,
          serial W D - W C C 4 M 5 X K 7 H P L
Disk 2 is lovelace's own /srv disk: anything saved on it after
22 Nov 2026 is lost.
Changes: none.  No problems found.
Type the last six characters of disk 1's serial, or b to go back: f3a9c1
Disk 1 confirmed.
Type the last six characters of disk 2's serial, or b to go back: xk7hpl
Disk 2 confirmed.
  r) restore now   c) show every command   a) advanced   b) back
Choose [r, c, a, b]:
```

Recovery key: one line of 12 words, or of their first four letters, then
the words read back numbered.

```text
Recovery key
Type the 12 words from the recovery sheet on one line, with spaces.
The first four letters of each word are enough.
> harv orbi velv cand nobl tige quan elbo ribb zone kitc moun
You typed:
  1 harvest    2 orbit      3 velvet     4 candle
  5 noble      6 tiger      7 quantum    8 elbow
  9 ribbon    10 zone      11 kitchen   12 mountain
  y) these are right, try them   n) type them again   b) back
Choose [y, n, b]:
```

A word that can't be on the list is named ("Word 7, quax, isn't the start
of any recovery word"), and a failed checksum says "The 12 words don't add
up: one is wrong, or two are swapped".

Restore: a line per stage, and a percentage line at most every 10 % or
60 s.

```text
Restore
Restoring lovelace.  Leave the computer on, with the stick and the
network cable in, until this says Done.
[x] Make partitions: done in 2 s
[x] Set up encryption: done in 9 s
[x] Make filesystems: done in 4 s
[x] Ready the filesystems: done in 1 s
[>] Copy your files back: started
    10 %: 6.1 of 61.2 GB, about 32 min left
    20 %: 12.3 of 61.2 GB, about 27 min left
    30 %: 18.4 of 61.2 GB, about 24 min left
Type c and Enter to stop (it asks first), or l and Enter for the log.
```

Failure and its help:

```text
Problem: the restore stopped at "Make it bootable".
grub-install failed (exit status 1): efibootmgr failed to register the
boot entry: No such file or directory.
Your backup is safe: nothing in it has been changed.
  h) help   t) try again   s) shell   r) report   p) power off
Choose [h, t, s, r, p]: h
What happened: your files are all back, but grub-install couldn't add
lovelace to this computer's list of things to start.
Why: this computer refused the new entry.  Some computers do.
What can be done: put the boot loader where every UEFI computer looks
for it by itself, with no entry in the list.
  1) install without an entry (asks first)   o) raw output
  s) shell   r) report   b) back
Choose [1, o, s, r, b]: r
```

A disk much smaller (the decision screen).  Nothing is the default: an
empty line asks again.

```text
This disk is much smaller: you decide
Old disk 1 (Samsung SSD 870 EVO 500GB) was 500 GB.  The disk you chose,
WDC WD3200AAKX, is 320 GB: 180 GB smaller.
To fit, the system partition (/) would shrink by 38.7 %:
  old size 465 GB, new size 285 GB, space used 41.7 GB at the backup.
It fits with room to spare.  That is more than the 10 % this stick offers
by itself, so you decide.
  1) shrink / to 285 GB and restore onto WDC WD3200AAKX
  2) choose another disk   o) raw output   b) back
Choose [1, 2, o, b]:
Choose [1, 2, o, b]: 1
/ will shrink by 38.7 %, as you chose.
```

A disk much bigger.  An empty line keeps the old sizes.

```text
This disk is much bigger
Old disk 1 (Samsung SSD 870 EVO 500GB) was 500 GB.  The disk you chose,
CT1000P3PSSD8, is 1.00 TB: 500 GB bigger.
  1) keep the old sizes, and leave 500 GB free
  2) grow / from 465 GB to 965 GB, to fill the disk
  o) raw output   b) back
Choose [1, 2, o, b]:
The old sizes are kept.  500 GB stays free.
```

A disk the data doesn't fit, on the disk list ("Too small for the data").

```text
Old disk 1 of 2: where does it go?
Old disk 1: Samsung SSD 870 EVO 500GB, 500 GB, the system.
Put it on this disk of this computer.  The disk you pick is ERASED.
  1) WDC WD3200AAKX, 320 GB, serial WD-WCAV2K318842: much smaller
  2) TS64GSSD370S, 64 GB, serial F431270087: too small
  b) back
Choose [1-2, b]: 2
/ holds 41.7 GB; the most it could get on this disk is 29 GB.
It needs 48 GB, with room to spare.  Choose another disk.
Choose [1-2, b]:
```

The report, then its Advanced form:

```text
Report saved on this stick, in its BACKOTTER partition, as
backotter/reports/bko-report-20261123-142630.txt
Open an issue at https://github.com/mchobbit/backotter/issues
(github dot com, slash mchobbit, slash backotter, slash issues)
and attach the file.  You need a free GitHub account; without one, send
the file to whoever set up your backups.
  o) OK   v) view it   a) advanced: a report that isn't redacted
Choose [o, v, a]: a
A report that isn't redacted keeps lovelace's hostname and machine-id,
disk serials, UUIDs, labels, user names, MAC, IP and e-mail addresses,
other IDs, the backup's address and key-file paths.  It holds no password
or key.
GitHub issues are public: don't attach it to an issue.  Share it
privately, with whoever set up your backups or the developer.
To make it, type YES, or press Enter alone to go back: yes
Saved beside the first, as
backotter/reports/bko-report-20261123-142630-UNREDACTED.txt
```

## What the screens need from bko-holt

For RT10 and `holt-json.md` (D12), each named above where it's used:

1. **A stop request.**  SIGTERM to load, honoured between commands and
   passed to the archiver as SIGINT; `end` then says it was stopped.
2. **A copy-complete mark.**  load writes it (on the target or in its run
   directory) only when the archiver exits 0, and `status` checks it
   instead of `/etc/fstab` and `/etc/os-release`.
3. **Safe re-runs of `assemble` and `mount`** on disks bko-holt has already
   partitioned: open what exists, never format it again.  To be confirmed
   in `layload.md`'s stages, or added.
4. **Codes**: `target_too_small` as a plan problem, `data_wont_fit` with
   its figures (8 below), and the codes above in `problems`; whether a
   group's `keys` entry can take a new passphrase (false when the header
   was kept).
5. **`ISSUES`** in `bugreport.rs` changes to `/issues`, to match the QR
   code.  `report-bug --no-redact` exists already; its first line ("NOT
   redacted: it holds this machine's hostnames, UUIDs, serials and
   labels") is to name every kind the Advanced screen lists.
6. **The keyboard layout, in the dump.**  A `keyboard` section in
   `system.json`, so the stick can read it before any password.  The
   dump writes it since RT10l (`holt/src/keyboard.rs`; holt-json.md,
   "What RT10l built").  The shape, for lovelace:

   ```text
   "keyboard": {
     "console": {"source": "/etc/default/keyboard", "native": null,
                 "cmdline": null},
     "boot_prompt": {"where": "initramfs", "builder": "initramfs-tools",
                     "native": null, "us_fallback": true,
                     "why": "conf-hooks.d/cryptsetup KEYMAP=y, but console-setup isn't installed (vda3_crypt)",
                     "xkb": {"layout": "us", "variant": null}},
     "prompts": [{"kind": "luks", "name": "vda3_crypt",
                  "uuid": "6c1e…", "device": "vda3",
                  "where": "initramfs",
                  "xkb": {"layout": "us", "variant": null}}],
     "xkb": {"source": "/etc/default/keyboard", "model": "pc105",
             "layout": "de", "variant": "nodeadkeys", "options": null},
     "desktop": [{"source": "kxkbrc", "layouts": [
       {"layout": "de", "variant": "nodeadkeys"},
       {"layout": "us", "variant": null}]}],
     "at_setup": null,
     "canonical": {"layout": "de", "variant": "nodeadkeys",
                   "from": "xkb"},
     "notes": ["the start-up prompt uses US: conf-hooks.d/cryptsetup KEYMAP=y, but console-setup isn't installed (vda3_crypt)"]
   }
   ```

   - `console`: what the console loads at boot, in the platform's own
     name (`native`), and a keymap argument the boot entries put on the
     kernel command line (not /proc/cmdline, the running kernel's).
     On Debian the console map is compiled from the XKB values by
     `setupcon`, so `native` is null and `xkb` holds the layout.
   - `boot_prompt`: where an encrypted root's passphrase is typed
     (`initramfs`, `grub`, `loader`, `boot`, `system`, `plymouth`,
     `none`), by which builder, with which map, `us_fallback` when no map
     is loaded there, and `xkb`, the prompt's layout in XKB's names.
     `system`: a container the running system opens after switch-root,
     with the console's map.  Two prompts in different layouts give no
     layout here.
   - `prompts`: each container at each prompt that asks its passphrase
     (holt-json.md's open question 34, built 2026-12-08): `kind` (the
     plan key's), `name`, `uuid`, `device`, `where`, `xkb`.  bko-rescue
     finds a passphrase's layout there by its containers.
   - `xkb`: the system default; `desktop`: the users' own layouts, in
     order, deduplicated and with no user names (`system.json` is readable
     before the password, `stick-config.md`).  A `/home` that isn't
     mounted or is encrypted gives `desktop: null`, not an error.
   - `at_setup`: filled once by the set-up UI, not the dump: the layout
     active when the repository password was typed, or `"ssh"`.  It is
     the best guess for that password, and needs its own hook in set-up.
   - `canonical`: the dump's own XKB (layout, variant), using systemd's
     `kbd-model-map` rules for console names.  The stick maps it to its
     platform's names (open question 11).
   - Every field may be null.  The dump's schema stays 1 (holt-json.md,
     J15: new keys, which load ignores); a stick that doesn't know the
     section uses `us`, as before.

   Where each system keeps it:

   - systemd Linux: `/etc/vconsole.conf` `KEYMAP=` (and `XKBLAYOUT=`
     and the like in newer systemd), `/etc/X11/xorg.conf.d/
     00-keyboard.conf`, `vconsole.keymap=` on the command line
     (vconsole.conf(5), localectl(1)).  The prompt: dracut's i18n
     module, mkinitcpio's `keymap` or `sd-vconsole` hook, booster's
     `vconsole: true` (dracut.cmdline(7), mkinitcpio(8)).
   - Debian family and Chimera: `/etc/default/keyboard` (keyboard(5));
     the prompt has it only with `KEYMAP=y` (initramfs.conf(5)), which
     cryptsetup-initramfs's and ZFS's `conf-hooks.d` files say last, and
     console-setup installed.
   - OpenRC: `/etc/conf.d/keymaps`; Alpine `/etc/conf.d/loadkmap` (a
     `.bmap.gz` path, the name read from the file name).  Void
     `/etc/rc.conf` `KEYMAP=`; Slackware `/etc/rc.d/rc.keymap`.  NixOS
     through its generated `vconsole.conf`; Guix's `keyboard-layout` in
     `config.scm` (where it lands at run time is unchecked).
   - Desktops, per user: KDE `~/.config/kxkbrc`, GNOME and the like
     `org.gnome.desktop.input-sources` in dconf (a binary GVDB file),
     Xfce's xfconf `keyboard-layout.xml`, sway and Hyprland configs,
     COSMIC's `xkb_config`.
   - FreeBSD `/etc/rc.conf` `keymap=` (vt names, `de.noacc.kbd`;
     rc.conf(5), kbdcontrol(1)); DragonFly the same with syscons names
     (`german.iso`); NetBSD `/etc/wscons.conf` `encoding`
     (wscons.conf(5)); OpenBSD `/etc/kbdtype` (kbd(8)); illumos the
     `svc:/system/keymap:default` property `keymap/layout`, or `eeprom
     keyboard-layout` (kbd(1), unchecked on a guest); Haiku
     `~/config/settings/Key_map` (binary).
   - US by nature: FreeBSD's loader (GELI), OpenBSD's boot (softraid),
     GRUB's prompt without a GRUB keymap.
7. **The time zone, in the dump.**  A `time` section beside `keyboard`.
   Today the dump records only `storage.sys_tz_minuteswest` (the kernel's
   `sys_tz`, `sys.rs`), which is Linux only, gives minutes and no name,
   and is for FAT's `time_offset`; it stays, for that.  The shape:

   ```text
   "time": {
     "zone": "Europe/Berlin", "zone_from": "symlink",
     "zone_file": "/etc/localtime",
     "posix_rule": "CET-1CEST,M3.5.0,M10.5.0/3",
     "utc_offset_seconds": 3600, "abbreviation": "CET",
     "measured_at": "2026-11-22T01:00:00Z",
     "rtc": "utc", "rtc_from": "/etc/adjtime"
   }
   ```

   - `zone`: an Olson name, or null.  `zone_from`: `symlink`,
     `hint-file`, `content-match` (a copied `/etc/localtime` compared
     with the zoneinfo tree, preferring `zone1970.tab` names) or `none`.
   - `posix_rule`: the TZif file's last line, so the stick can work out
     DST without zoneinfo.  `utc_offset_seconds` and `abbreviation`: at
     backup time, the last resort only (wrong across a DST change).
   - `rtc`: `utc`, `local` or `unknown`, from the files below, never from
     `sys_tz`.
   - Linux: the `/etc/localtime` link target after `zoneinfo/`
     (localtime(5)); hints `/etc/timezone`, Slackware's
     `/etc/localtime-copied-from`; RTC `/etc/adjtime` (hwclock(8)), Void
     `HARDWARECLOCK`, OpenRC `/etc/conf.d/hwclock`.  FreeBSD and
     DragonFly: `/var/db/zoneinfo` (tzsetup(8)) and `/etc/wall_cmos_clock`
     (adjkerntz(8)).  NetBSD and OpenBSD: the link, `rtclocaltime` or
     `kern.utc_offset`.  illumos: `TZ=` in `/etc/default/init` (init(8))
     and `/etc/rtc_config` (rtc(8)).  Haiku: `~/config/settings/Time
     settings` (low confidence; check Haiku's source first).
   - rustic-bko already stores each snapshot's time with its offset, so
     the stick can show that with no zone at all.  bko-holt must not run
     rustic-bko under `TZ=UTC0`; only the test rigs do.
8. **A disk of another size** (decided 2026-11-24; "One disk", "Too
   small for the data", "A much bigger disk: keep or grow"):
   - Built at RT10n (2026-12-07), the first three below: `--fit
     SRC=PCT|fill`, per disk, 1 to 99 or no cap, and `sizes[].grow`.
   - Growing beyond 50 %.  `--fit-largest` takes 1 to 50 (`FIT_MAX` in
     `load/mod.rs`, checked when the option is read), and fit grows the
     largest partition by at most that share of it (`cap` in `fit.rs`),
     so 465 GB reaches 697 GB, never 965 GB.  Either allow more, or add a
     separate grow-to-fill option, such as `--grow-largest DISK`.
   - Per disk, if it can be.  `--fit-largest` applies to every mapped
     disk, so a shrink on one disk grows the largest partition of another
     bigger one.  The screens say so; an option per disk would end it.
   - A shrink checked by space used, not by a percentage cap: any shrink
     whose data fits with the margin.  Or `FIT_MAX` raised (to 99), with
     fit's data check (`data_fits`) deciding.  That check is there today:
     the shrink and max(1 GiB, 5 % of the space used) must be free
     (`SPARE_BYTES`, `SPARE_PCT`), and fit refuses in words.
   - A refusal code with the figures, `data_wont_fit`: the partition, the
     space used, what it needs with the margin and the most it could get,
     in bytes, so the stick says "/ holds 412 GB; the most it could get on
     this disk is 380 GB" without reading fit's sentence.  The most is
     wanted for a smaller disk without the flag too, in `plan --json`, so
     the list can say it before a second plan.
   - Space used for every supported file system and platform.  Built at
     RT10m (2026-12-07): each mount's size, used and available in every
     platform's dump (statvfs on Linux, `df -Pk` on the BSDs and
     illumos, `df MOUNT` on Haiku) and each imported pool's `size`,
     `allocated` and `free`.  A file system not mounted at the backup
     still has none but ext's free blocks.  Fit resizing those layouts is
     later work (holt-json.md's open question 35); the figure on a disk
     that can't be resized is shown since open question 36 (built
     2026-12-09, "Too small for the data").

The mapping from XKB names to each rescue platform's names belongs on the
stick, not in the dump, so it can be fixed without a new backup.

The run itself uses `--only` and `--through` as they are: no `--from`.

## Open questions

Answered on 2026-11-24:

- **3. What counts as "a little", and how far a disk may differ.**  10 %,
  offered by itself, either way.  Growing has no upper limit: a much
  bigger disk keeps the old sizes with the rest free (the default), or
  the largest partition grows to fill it, as the user chooses ("A much
  bigger disk: keep or grow").  Shrinking is decided by whether the data
  fits, not by a percentage: beyond 10 %, with the data fitting with a
  margin, it is the user's decision on its own screen ("A bigger
  difference: the user decides"), never a default; when the data doesn't
  fit, the disk is refused with the figures ("Too small for the data").
  bko-holt's 50 % was a code limit, not a safety rule (`--fit` takes 99
  since RT10n).  This replaces the
  earlier rule that over 50 % is refused.
- **5. The stick's keyboard default.**  US English.  bko-holt's dump
  records the machine's layout, and the stick offers it before the first
  password, and again before the passphrases when the start-up prompt's
  layout differs ("The keyboard offer", "The keyboard at start-up").
- **6. Snapshot times (in part).**  UTC until a machine is chosen, then
  the machine's recorded zone, always named; logs stay UTC.  The
  fallbacks are still open (6 below).
- **8. The bug report's redaction.**  Redacted by default.  < Advanced >
  on "Report saved" makes an unredacted one, after the list of what it
  keeps, the warning that GitHub issues are public and a typed YES, saved
  beside the other as `...-UNREDACTED.txt`.
- The password hint shows after two wrong passwords, not one.

Still open:

- **1. The recovery key's check.**  A BIP39 checksum of 12 words is 4 bits:
  it catches most mistakes but can't say which word is wrong, and a wrong
  word that is on the list passes it one time in 16.  The screen can name
  a word only when it isn't on the list, and the user is told that.  Is
  "the 12 words don't add up" enough for the other case?
- **2. Where the password hint lives.**  In the machine's `system.json` on
  the stick (its schema gains a `password_hint` field; `stick-config.md`
  says it holds no secret, and a hint isn't one), beside the repository
  (a file readable without the password), or both?  Either way it's
  readable by anyone with the stick or the repository, which is what a
  hint is.
- **4. The QR code.**  Version 2 (25 x 25 modules) holds 47 alphanumeric
  characters at error correction level L, so the 44 of
  `HTTPS://GITHUB.COM/MCHOBBIT/BACKOTTER/ISSUES` fit there and at no
  higher level.  Drawn with half-blocks, a 2-module quiet zone makes it
  29 x 15; the standard asks for 4 (33 x 17).  Is 2 enough for phones
  (to be tried), and does GitHub take the upper-case path (to be tested
  before relying on it)?
- **6. Times, when the zone can't be used.**  Is the order on Snapshot
  right: the zone name with the image's zoneinfo, else the recorded
  POSIX rule worked out by the TUI, else each snapshot's own offset
  ("UTC+01:00")?  Should rows say `CET` or `Europe/Berlin`?  And is
  showing the machine's zone right at all, or would UTC with the zone
  named be clearer?  The user wasn't sure (2026-11-24).
- **7. The problem codes** not yet in `ui.md` and the help texts per
  failing program: bko-holt's in `holt-json.md` (D12), bko-rescue's own in
  `app/strings.rs`?
- **9. `stick-config.md`'s layout** gains `/backotter/reports/` for bug
  reports, beside each machine's `restore-logs/`.  Settled 2026-11-26 by
  holt-json.md's open question 17: the stick keeps the 5 newest, a
  report and its UNREDACTED twin counted as one pair, and refuses a
  report that would leave under 22 MiB free (stick-config.md, "Room on
  the partition").
- **10. Plain mode's step line.**  `rescue-tui.md`'s example says "Step 2 of
  9"; these screens have dropped the count.  Drop it there too?
- **11. The mapping table.**  XKB (layout, variant) is the key.  The Linux
  stick needs no table (`ckbcomp | loadkeys`).  FreeBSD's vt, DragonFly's
  syscons, wscons and illumos need one, about 50 to 70 rows (`de
  nodeadkeys` is `de.noacc.kbd`, `german.iso`, `de.nodead`, `German`).
  Who writes it, where on the stick does it live, and what does a
  variant with no counterpart do: fall back to the base layout with a
  warning, as drawn, or not be offered?
- **12. Desktop or console layout.**  The repository password was typed at
  set-up, most likely on the desktop, in one of maybe several layouts;
  the dump runs as root at each backup, not then.  Is `at_setup` (a
  set-up hook) worth adding, and until it exists, is the first desktop
  layout the right guess?  Reading users' `kxkbrc` and dconf (binary
  GVDB) means new paths under `/home`: is that wanted, given they may
  be encrypted or not mounted?
- **13. The start-up prompt's layout.**  Which map each initramfs builder
  and boot loader really uses at the passphrase prompt is known with
  medium confidence only (initramfs-tools' `KEYMAP`, Plymouth reading
  `XKBLAYOUT` itself, Void's dracut, Guix).  Each needs checking on a
  guest before the second offer relies on it.  Should Passphrases also
  always suggest a passphrase of plain letters and digits?
- **14. Zoneinfo on the images.**  It looks present on all seven (the
  illumos keep list has `/usr/share/lib/zoneinfo`; the Linux slimming
  keeps tzdata; the BSD images are whole release sets), but nothing
  checks it.  Add a check to each `stick/*/checks.sh` (`test -f
  /usr/share/zoneinfo/Europe/Berlin`, illumos' own path) so a later
  slimming can't drop it?  Haiku has no zoneinfo tree: is the POSIX
  rule enough there?
- **15. The margin, and the snapshot's size.**  Proposed: the space used
  at the backup, plus 10 % of it, plus 2 GiB, must fit in the partition's
  new size (a proposal, not decided).  bko-holt's fit asks less today:
  the shrink and max(1 GiB, 5 % of the space used) free (`SPARE_BYTES`,
  `SPARE_PCT`).  One rule should serve both, and bko-holt's verdict is
  what the stick shows: which?  And where the dump has no figure (a
  file system not mounted at the backup), should the snapshot's size of
  the files under the mount point stand in, with the same margin, or is
  the disk refused as now?
- **16. A much bigger disk, every time?**  Taking a disk more than 10 %
  bigger opens "This disk is much bigger", whose default keeps the
  sizes: one more Enter in the most common case.  Or should the row take
  it with the old sizes, and only Review offer the grow?
