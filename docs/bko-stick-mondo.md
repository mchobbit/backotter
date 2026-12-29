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
2. Wait for BackOtter's first screen.  It looks for BackOtter's own backups, and doesn't show Mondo's.
3. Choose Shell there, and type `bko-stick-mondo`.

BackOtter's text menu has it too, as item `m`.  To come to that menu, type `menu` in the shell, or leave
the first screen's program.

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
| It shows what it found: is there damage, and do the files fit? | Enter |
| If part of the backup is damaged: do you want the rest? | `damaged` |
| It shows the disk that will be erased, with its model, serial number and content | `ERASE` |
| It restores.  This takes about as long as the reading | nothing |
| It says what to unplug | Enter, to start the restored system |

A wrong answer does no harm: it asks again.  There is one question where Enter alone is an answer: at "Is this
the computer you want back?" it means no.

Until you type `ERASE`, `q` stops the command, and so does Ctrl-C.  After that, Ctrl-C does nothing while it
restores: half a restore wouldn't start.

## If something goes wrong

- **Before you typed ERASE**, nothing was erased or restored.  You can stop, and start again.  Only
  two things can have been written: what an earlier try left open is closed, and the logs are saved
  where you say.
- **After ERASE**, the disk is erased.  If the restore fails, that disk doesn't start.  Your backup is
  as it was.  Press Enter to run it again; it starts from the beginning.  If a disk was connected or changed
  for another one meanwhile, or if it can't tell, it first searches again, and it reads the whole backup
  again.  It says so.
- **If only the last steps fail**, all files are copied, and it offers to try that step again.  If what
  failed is the start entry in the computer's firmware, it also offers to go on without one.
- **To ask for help**, type `l` where a screen offers "save the logs".  The last screen does, and so does a
  run that ended by itself before ERASE.  It doesn't after `q` or Ctrl-C before ERASE: nothing went wrong
  then.  It saves one file on the stick, or on another USB disk.  The logs have the names of files from
  your backup, and no contents of files.  They are gone when you switch the computer off, so save them
  before that.
- **If it ends with commands to type**, and you started it with item `m`: type `s` for a shell, below
  them.

## What it will do and won't do

Each line names its tests.  M is `test_stick_mondo.py`, G `test_mondo_guide.py`, S
`test_store_scan_mondo.py`, L `test_stick_lib_shared.py`, C `test_console_launcher.py`, all in
`testvm/test2/tests/`.  After every run of the whole command, M also looks at each call that it made
(`Run.audit`).

**Before anything is erased**

| | Tests |
|---|---|
| It won't write to a disk before you type `ERASE`.  The one exception: it closes what an earlier run left open | M `NothingWithoutTheWord`, `AnEarlierRun`, `Run.audit` |
| It won't take `erase`, `yes` or Enter for `ERASE` | M `test_wrong_words_then_the_right_one` |
| It won't take what you typed before a question was on the screen for its answer | M `test_what_was_typed_ahead_is_no_answer`, `test_keys_of_a_long_wait_are_no_answer` |
| It will ask again after a wrong answer | M `test_wrong_words_at_the_other_questions` |
| It will stop, and change nothing, at `q`, Ctrl-C, or a closed terminal | M `test_q_at_every_question`, `test_ctrl_c_at_every_question`, `test_the_terminal_goes_away` |
| It will show every guess, and what happens if it is wrong | G `Guesses` |
| It will read the whole backup before it asks for `ERASE` | M `test_a_usual_run` |
| It will wait for Enter after it has shown what the read found | M `test_the_checks_result_waits_for_enter` |
| It will wait for Enter at the end of a long text, before it asks its question again | M `test_the_details_and_the_acceptance`, `test_what_cant_be_restored` |
| It will show what `bko-holt`, which makes the disk, warns of | G `test_the_plans_warnings` |
| It will show the model, serial number, size and content of the disk that it erases | G `Confirm` |
| It won't choose a disk for you | M `TheDisks` |
| It won't start in a dry run (`bko.dry-run`), since it erases disks.  Only `--help` and `--systems` work there | M `test_not_in_a_dry_run` |

**Which disks it uses**

| | Tests |
|---|---|
| It won't offer the BackOtter stick, or any disk that has a Mondo backup on it | G `Disks`, M `test_two_backups`, `Run.audit` |
| It won't offer a USB disk, a memory card, a disk that is smaller than the old one, or a disk that it can't tell from another | G `Disks` |
| It will say for each disk why it isn't offered | G `Disks` |
| It will say of a disk that it offers if something on it couldn't be searched for a Mondo backup | G `test_what_wasnt_searched`, M `test_what_wasnt_searched_is_on_the_erase_screen` |
| It won't refuse such a disk: you decide | G `test_what_wasnt_searched` |
| It will say of a disk that it searched only up to 4 folders down, if there are more folders | S `test_folders_that_are_too_far_down_are_told`, G `test_folders_that_are_too_far_down`, `test_what_wasnt_searched` |
| It will say so if some volumes of an LVM group aren't active, for it can't search them | S `test_a_group_of_which_a_volume_isnt_active` |
| It will say if other disks may lose data too, because they share an LVM group with it | G `test_a_group_that_pvs_couldnt_name`, `test_a_group_and_what_cant_be_read` |
| It won't erase anything if a disk changed, or the backup went away, while it waited for `ERASE` | M `WhileTheQuestionWasOpen` |
| It won't erase a disk that was changed for another one since you chose it.  It searches again | M `test_it_was_changed_during_the_read`, `test_the_target_changed`, G `test_still_chosen` |
| It will search again before you choose a disk anew, if a disk was connected or changed for another one since the last search.  It can't notice this if the other disk has the same name, model and size, no serial number, and nothing on it that tells it apart | M `test_the_disk_was_exchanged_and_b_was_typed`, `test_the_disk_was_exchanged_at_the_erase`, `test_the_disk_was_exchanged_later_on`, `test_a_disk_that_was_connected_during_the_restore_is_searched` |
| It will say so when it searches the disks again because one may have changed | M `test_a_disk_that_was_connected_meanwhile_is_searched`, `test_the_disk_was_exchanged_at_the_erase` |
| After a failure it won't search again if it knows what is on the erased disk: only what was there before, or what it made itself.  If it doesn't know, it searches | M `test_a_failed_erase_is_a_reason_for_a_search_only_if_something_is_new`, `test_what_the_restore_wrote_is_no_reason_for_a_search` |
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
| It will search the whole of a btrfs, also if only a part of it is mounted already.  If it can't, it says so | S `test_all_of_a_btrfs_is_searched_when_one_subvolume_is_mounted`, `test_a_part_of_a_file_system_is_said_to_be_one` |

**While it restores**

| | Tests |
|---|---|
| It will go on after `ERASE` if you press Ctrl-C or if the terminal goes away | M `SignalsAfterTheWord` |
| It will look at the disk again after the erase, and won't write to another one | M `test_the_plan_after_the_erase` |
| It won't erase a disk a second time without asking.  If the disk doesn't have the partitions that it just made, it stops | M `test_the_plan_after_the_erase_would_erase_again`, G `test_a_plan_after_the_erase_may_not_erase_again` |
| It won't say of a disk that took the place of the erased one that it was erased.  If it can't tell, it says "the disk" without a name | M `test_run_it_again_after_the_disk_was_exchanged`, `test_the_disk_was_exchanged_at_the_erase`, G `test_failure` |
| It will say that the disk seems to be failing, if it is gone or takes no more writes right after the erase | M `test_the_disk_drops_out_right_after_the_erase` |
| It will name at the end each disk that it erased or may have erased, also after several tries | M `test_the_last_screen_names_every_disk` |
| It won't say "RESTORED" if the backup couldn't be read any more, or a step failed | M `AfterTheWord` |
| It won't make a half-copied system start, unless you type `g` | M `test_the_backup_couldnt_be_read_any_more`, `test_go_on_with_what_was_copied` |
| It will list what couldn't be restored | M `test_not_everything_was_restored` |
| It will offer the last steps again if only they failed | M `test_the_boot_step_again`, `test_the_disks_cant_be_closed` |
| It will say if the step that makes the system start gave warnings.  The end is still "RESTORED" | M `test_what_the_boot_step_warned_of`, G `test_the_end_tells_of_warnings` |
| It will restore a UEFI system on a computer that was started with BIOS, but without a start entry in the firmware.  It says so before `ERASE` and at the end | M `test_a_uefi_system_on_a_computer_that_was_started_with_bios` |
| It won't leave out the start entry elsewhere, unless the entry failed and you type `4` | M `test_a_uefi_system_whose_start_entry_cant_be_made` |
| It won't go on from half a restore: it starts from the beginning | M `test_run_it_again` |
| It won't say in a second try that nothing was erased | M `Run.audit`, G `test_a_second_try_says_that_more_isnt_erased` |
| It won't run while another backup or restore from the stick does | M `test_only_one_at_a_time`, L |
| It won't change a restored file itself.  Only `bko-mondo` and `bko-holt` write to the disk | M `test_nothing_else_writes_to_a_disk` |

**The end**

| | Tests |
|---|---|
| It will let go of the backup before it tells you to unplug it | M `test_the_backup_is_let_go_of_before_the_last_screen` |
| It will save the logs only if you ask for it, and only where you say | M `SavingTheLogs` |
| It won't write them to another disk that has taken the name of the one you chose.  It asks again | M `test_the_disk_was_changed_while_the_question_was_open`, G `test_same_place` |
| It will offer to save them if it ended by itself before `ERASE`, and in a second try also after `q` | M `test_after_an_end_before_the_erase` |
| It won't say that they are saved if the disk for them gave an error | M `test_the_disk_for_the_logs_gives_errors` |
| It won't send anything over a network | M `test_nothing_else_writes_to_a_disk` |

**The menu**

| | Tests |
|---|---|
| The text menu has the item `m`, and the first screen after the start names the command | C `test_the_menus_mondo_item`, `test_the_first_notes_name_bko_stick_mondo` |
| Item `m` won't start in a dry run, and the first screen doesn't name the command then | C `test_a_dry_runs_menu_refuses_m`, `test_the_first_notes_name_bko_stick_mondo` |
| It will offer a shell below the last screen, unless the restore went well | C `test_a_shell_below_its_last_screen` |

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
- a UEFI system that was restored without a start entry: whether the computer finds it by itself
