# Restoring a computer from an old Mondo Rescue backup

`bko-stick-mondo` is a command in BackOtter's Linux rescue image.  It restores a whole computer from a
backup that Mondo Rescue made.  It asks one question after the other, and erases nothing until
you type the word `ERASE`.

**Status, 2026-12-29: version 1 is built, and has only been tested with stand-ins for its programs and
for the disks.** It hasn't run in a rescue image yet, and not on a real computer.  Until it has, don't
use it on a computer that matters.  What hasn't been tried is listed at the end.

## What you need

- A stick with BackOtter's Linux rescue image.
- The backup: a USB disk with its ISO files, or its disc.  If the backup is on several discs, copy
  them to a USB disk first.  All of them have to be there.
- The disk to restore onto, inside the computer.  It must be at least as large as the old one.
  **Everything on it will be erased.**

If the old computer's disk is still in the computer, think first: it may have newer files than the
backup.  To keep them, switch the computer off and unplug that disk.

## How to start it

1. Start the computer from the stick.
2. In the text menu, type `m`.  Or choose Shell, and type `bko-stick-mondo`.

`bko-stick-mondo --systems` lists the systems that it can restore.  `bko-stick-mondo --help` lists what
it can't restore.

## What it asks

| Step | You type |
|---|---|
| It says what you need | Enter |
| It searches all disks, and shows the backups that it found | a number, if there is more than one |
| It shows the old computer: its name, its system, its disks | `y`, if this is the right one |
| It shows what Mondo didn't write down, and what happens if BackOtter's guess is wrong | `accept` |
| It shows the disks that it can restore onto | the number of the disk |
| If that disk is larger than the old one: what should get the new room? | a number |
| It reads the whole backup.  This can take hours, and you needn't stay | nothing |
| If part of the backup is damaged: do you want the rest? | `damaged` |
| It shows the disk that will be erased, with its model, serial number and content | `ERASE` |
| It restores.  This takes about as long as the reading | nothing |
| It says what to unplug | Enter, to start the restored system |

A wrong answer does no harm: it asks again.  `q` stops, and so does Ctrl-C.

## If something goes wrong

- **Before you typed ERASE**, nothing has changed on any disk.  You can stop, and start again.
- **After ERASE**, the disk is erased.  If the restore fails, that disk doesn't start.  Your backup is
  as it was.  Press Enter to run it again; it starts from the beginning.
- **If only the last steps fail**, all files are copied, and it offers to try that step again.
- **To ask for help**, press `l` on the last screen.  It saves one file with the logs on the stick, or on
  another USB disk.  The logs have the names of files from your backup, and no contents of files.
  They are gone when you switch the computer off, so save them before that.

## What it will do and won't do

Each line names its tests.  M is `test_stick_mondo.py`, G `test_mondo_guide.py`, S
`test_store_scan_mondo.py`, L `test_stick_lib_shared.py`, C `test_console_launcher.py`, all in
`testvm/test2/tests/`.  After every run of the whole command, M also looks at each call that it made
(`Run.audit`).

**Before anything is erased**

| | Tests |
|---|---|
| It won't write to a disk before you type `ERASE`.  The one exception: it closes what an earlier run left open | M `NothingWithoutTheWord`, `AnEarlierRun`, `Run.audit` |
| It won't take `erase`, `yes` or Enter for `ERASE`, or what you typed while it was reading | M `test_wrong_words_then_the_right_one`, `test_keys_of_a_long_wait_are_no_answer` |
| It will ask again after a wrong answer | M `test_wrong_words_at_the_other_questions` |
| It will stop, and change nothing, at `q`, Ctrl-C, or a closed terminal | M `test_q_at_every_question`, `test_ctrl_c_at_every_question`, `test_the_terminal_goes_away` |
| It will show every guess, and what happens if it is wrong | G `Guesses` |
| It will read the whole backup before it asks for `ERASE` | M `test_a_usual_run` |
| It will show the model, serial number, size and content of the disk that it erases | G `Confirm` |
| It won't choose a disk for you | M `TheDisks` |

**Which disks it uses**

| | Tests |
|---|---|
| It won't offer the BackOtter stick, or any disk that has a Mondo backup on it | G `Disks`, M `test_two_backups`, `Run.audit` |
| It won't offer a USB disk, a memory card, a disk that is smaller than the old one, or a disk that it can't tell from another | G `Disks` |
| It will say for each disk why it isn't offered | G `Disks` |
| It won't erase anything if a disk changed, or the backup went away, while it waited for `ERASE` | M `WhileTheQuestionWasOpen` |
| It will stop if another disk looks like the old computer's own | M `test_the_old_computers_disk_is_connected` |

**Your backup**

| | Tests |
|---|---|
| It will mount the backup read-only, and won't write to it | S (each mount); in a real image not tried yet |
| It will find ISO files whatever their names, up to 4 folders down | S |
| It won't restore from part of a backup: if a disc is missing, it says which | M `test_a_missing_disc` |
| It won't restore a damaged backup unless you type `damaged` | M `test_damage_wants_its_word` |
| It will take any fault that it doesn't know for damage | M `test_damage_wants_its_word`, `test_ends_that_nobody_knows` |
| It will say if the files don't fit, before it erases | M `test_it_doesnt_fit` |

**While it restores**

| | Tests |
|---|---|
| It will go on after `ERASE` if you press Ctrl-C or if the terminal goes away | M `SignalsAfterTheWord` |
| It won't say "RESTORED" if the backup couldn't be read any more, or a step failed | M `AfterTheWord` |
| It won't make a half-copied system start, unless you type `g` | M `test_the_backup_couldnt_be_read_any_more`, `test_go_on_with_what_was_copied` |
| It will list what couldn't be restored | M `test_not_everything_was_restored` |
| It will offer the last steps again if only they failed | M `test_the_boot_step_again`, `test_the_disks_cant_be_closed` |
| It won't go on from half a restore: it starts from the beginning | M `test_run_it_again` |
| It won't run while another backup or restore from the stick does | M `test_only_one_at_a_time`, L |
| It won't change a restored file itself.  Only `bko-mondo` and `bko-holt` write to the disk | M `test_nothing_else_writes_to_a_disk` |

**The end**

| | Tests |
|---|---|
| It will let go of the backup before it tells you to unplug it | M `test_the_backup_is_let_go_of_before_the_last_screen` |
| It will save the logs only if you ask for it, and only where you say | M `SavingTheLogs` |
| It won't send anything over a network | M `test_nothing_else_writes_to_a_disk` |

**The menu**

| | Tests |
|---|---|
| The text menu has the item `m`, and the first screen after the start names the command | C `test_the_menus_mondo_item`, `test_the_first_notes_name_bko_stick_mondo` |
| Item `m` won't start in a dry run | C `test_a_dry_runs_menu_refuses_m` |

## What it can't restore

- a backup on a network share or on tape
- several discs with only one drive, unless you copy them to a USB disk first
- a backup with a missing disc or file, or a differential backup (only what changed)
- a computer with encrypted disks (LUKS), software RAID (md), ZFS, or a btrfs on more than one disk
- a system that BackOtter doesn't know
- onto a smaller disk, or onto a USB disk

For encrypted disks, RAID, ZFS and unknown systems it shows two commands that copy the files out of
the backup, onto a disk that you have prepared.  They erase nothing.

`--help` prints this list too (G `test_it_runs_as_a_program`).

## What hasn't been tried yet

- the command in a rescue image, in a virtual machine: `testvm/mondo/stick.sh NAME ... --guided` is
  ready for it, and hasn't run
- any restore of a Mondo backup on a real computer
- a backup disk that is pulled out, or a disk that gives errors: only stand-ins have done so
- how long it takes with a real USB disk
- a computer with less than 4 GB of memory, or with two disks
