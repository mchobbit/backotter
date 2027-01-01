# Failures of holt's tests accepted on the BSDs and illumos

E2's step 2 (holt-e2.sh; docs/design/img-speed.md §8.2) runs holt's tests in a guest of each of these systems, as root, built there and cross-built. The tests assume Linux in places, so some fail there whatever built them. `holt_e2.py tests` accepts a failure that this list names for the system, and no other: one that isn't here is step 2's FAIL, with the test's name and what it said. A listed test that passes, or is gone, is a note in step2.txt.

A group is a heading `## NAME: SYSTEM...` (freebsd, netbsd, openbsd, dragonfly, illumos), the reason, then a line `- BINARY TEST` for each test; holt_e2.py refuses a list that has another form. A group marked "(suspected defect)" shows a fault of bko-holt's on that system, not of the test's: step 2 counts its failures apart, and it goes when the fault is fixed.

The lines come from the runs ref-20261218-bsd5 (freebsd, netbsd and dragonfly: 152, 152 and 153 failures, holt at 07e9e26ed), ref-20261218-oi6 (openbsd: 152, 8c2f0dc9a), ref-20261219-oi7 (illumos: 158, bded41f98) and that of 2026-12-29 (holt at c0f084717; the Mac's ~/backotter-work/rust195/logs/e2-fix), under the tests' names of 2026-12-29 (3efd227b4). Only freebsd's of 2026-12-29 is whole: 580 failures. On the other four holt's library tests were cut short, so a line that is newer than 2026-12-19 may not have been seen there yet: it then goes by what freebsd said and by the code, which takes the same way on that system. `simulated` has the tests that no system has run; the `gnu-*` groups (2026-12-30) are by reading. The lines of `load::commands::tests` have the names of that module's rewrite (2026-12-30): each new test does a part of what an old line's test did. None has run on these systems yet: on 2026-12-31 they ran on Linux, in a build that takes itself for FreeBSD, with stand-ins for `stat`, `touch` and `dd` that refuse GNU's options, and without bash; the lines are those that failed so, but for `sh-fd`'s and `gnu-find`'s, which are by reading.

Bringing it up to date, when a run FAILs here or has notes:

1. For each DIFF line, find out why the test fails on that system: OUT/native/BINARY.log has what it said (OUT of a holt-ref.py run: ~/backotter-work/test2/holt-ref/NAME/e2/SYSTEM on the Mac). Never add a line without that (the `gnu-*` groups are an exception: after the first run on a system, look at what they said there).
2. Where bko-holt does something wrong there, fix it, or give the test a group of its own marked as a suspected defect. Where only the test assumes Linux, or runs a script that load runs on Linux alone, add its line to the group that has that cause, or to a new one.
3. For each note, take the line out, or give it the test's new name.
4. Judge the same results again, which needs no guest: `python3 -I testvm/holttest1d/holt_e2.py tests OUT/native OUT/cross SYSTEM`.

Most new failures are the `disks` group's, and show without a guest too: a Linux build of the tests that takes itself for FreeBSD (`other::Family::current` returns `Some(Self::FreeBsd)`, `load::RUN_DIR` is /var/run/bko-holt) fails them with the same messages. At 07e9e26ed, 131 of its 132 failures were freebsd's too, and 130 of them all five systems'. A test that fails in such a build alone (one for Linux only, or one that skips itself in the guests) has no line here.

## disks: freebsd netbsd openbsd dragonfly illumos

The test lays a Linux machine's disks out in a tree (/sys/block, /proc) and plans, restores or reports onto them. Off Linux, bko-holt looks for the rescue system's disks with that system's own tools (`other::load::scan`), which find none in the tree: "no whole disk vdb here", no target, and everything after that differs. The recorded plans (`golden_*`, `corpus_plan_documents`) are a Linux rescue system's. Some have a second cause behind that one: the run directory (`run-dir`), `modprobe zfs` (Linux alone), or on NetBSD and OpenBSD a disk's serial number, which load leaves out there on purpose (`load::target::identity_on`).

- lib-bko_holt bugreport::tests::bundle_from_a_failed_run
- lib-bko_holt bugreport::tests::rescue_attachments_and_stripped_strings
- lib-bko_holt bugreport::tests::status_of_disks_matched_by_serial
- lib-bko_holt bugreport::tests::the_real_exit_and_status_without_the_names
- lib-bko_holt load::again::a_copy_that_wrote_nothing_is_no_snapshots
- lib-bko_holt load::again::a_disk_back_under_another_name_keeps_its_mark
- lib-bko_holt load::again::a_disk_has_no_mark_under_the_name_it_had
- lib-bko_holt load::again::a_disk_without_partitions_filled_by_hand_is_not_wiped
- lib-bko_holt load::again::a_finished_restore_is_not_formatted
- lib-bko_holt load::again::a_format_that_ended_leaves_no_copy
- lib-bko_holt load::again::a_killed_partition_stage_has_said_what_is_older
- lib-bko_holt load::again::a_log_that_format_made_is_wiped
- lib-bko_holt load::again::a_partition_added_by_hand_is_not_wiped
- lib-bko_holt load::again::a_partition_filled_by_hand_is_not_wiped
- lib-bko_holt load::again::a_report_asks_no_archiver_without_the_password
- lib-bko_holt load::again::a_twins_mark_does_not_say_that_format_is_due
- lib-bko_holt load::again::after_haikus_restart_format_is_due
- lib-bko_holt load::again::an_array_made_by_hand_otherwise_is_not_made_anew
- lib-bko_holt load::again::an_f2fs_filled_by_hand_is_not_made_anew
- lib-bko_holt load::again::another_backup_is_not_copied_over_what_an_array_gives_back
- lib-bko_holt load::again::another_disk_leaves_whose_copy_is_there
- lib-bko_holt load::again::format_is_due_until_one_has_ended
- lib-bko_holt load::again::latest_is_the_backup_it_was_as_the_copy_began
- lib-bko_holt load::again::mirror::a_disk_put_in_for_another_is_none_of_loads
- lib-bko_holt load::again::mirror::a_mirror_is_made_again_only_from_halves_that_agree
- lib-bko_holt load::again::mirror::a_mirror_that_a_killed_assemble_made_isnt_made_again
- lib-bko_holt load::again::mirror::a_mirror_that_a_stopped_assemble_made_is_made_anew
- lib-bko_holt load::again::mirror::halves_that_differ_made_one_with_erase_are_formatted
- lib-bko_holt load::again::mirror::random::a_restore_onto_a_mirror_that_fails_anywhere_goes_on
- lib-bko_holt load::again::mirror::random::nothing_is_lost_or_mixed_on_a_mirror
- lib-bko_holt load::again::mirror::what_halves_that_differ_give_back_is_older_whichever_is_read
- lib-bko_holt load::again::no_going_on_by_opening_what_format_never_made
- lib-bko_holt load::again::nothing_is_copied_over_files_put_there_by_hand
- lib-bko_holt load::again::start_again_formats_what_an_array_gives_back
- lib-bko_holt load::again::table::a_blank_array_that_the_first_command_opened_comes_down
- lib-bko_holt load::again::table::a_blank_disk_needs_no_erase
- lib-bko_holt load::again::table::a_closed_array_beside_partitions_is_gone_on_with
- lib-bko_holt load::again::table::a_container_made_to_its_end_is_not_made_anew
- lib-bko_holt load::again::table::a_copy_by_hand_is_finished_by_hand
- lib-bko_holt load::again::table::a_copy_by_hand_is_no_reason_to_start_over
- lib-bko_holt load::again::table::a_copy_that_goes_on_after_a_repair_gets_its_boot_stage
- lib-bko_holt load::again::table::a_format_over_a_finished_restore_is_gone_on_with
- lib-bko_holt load::again::table::a_group_that_comes_back_is_not_taken_for_a_stopped_assembles
- lib-bko_holt load::again::table::a_refusal_names_no_mount_of_an_empty_container
- lib-bko_holt load::again::table::a_refusal_opens_what_is_closed
- lib-bko_holt load::again::table::a_restore_behind_the_swap_volume
- lib-bko_holt load::again::table::a_restore_by_hand_after_a_stopped_assemble_is_kept
- lib-bko_holt load::again::table::a_restore_by_hand_nobody_can_place_is_kept
- lib-bko_holt load::again::table::a_restore_by_hand_that_comes_back_is_kept
- lib-bko_holt load::again::table::a_restore_in_a_container
- lib-bko_holt load::again::table::a_restore_of_another_disk_is_not_its_own
- lib-bko_holt load::again::table::a_restore_on_a_partition
- lib-bko_holt load::again::table::a_restore_on_a_volume
- lib-bko_holt load::again::table::a_restore_on_a_volume_in_a_container
- lib-bko_holt load::again::table::a_restore_on_a_volume_in_an_array
- lib-bko_holt load::again::table::a_restore_on_an_array
- lib-bko_holt load::again::table::a_restore_on_an_array_beside_partitions
- lib-bko_holt load::again::table::a_stage_that_changed_nothing_leaves_nothing_half_done
- lib-bko_holt load::again::table::a_stage_that_stopped_in_its_first_command_has_not_ended
- lib-bko_holt load::again::table::a_stopped_assemble_goes_on
- lib-bko_holt load::again::table::a_stopped_restore_goes_on
- lib-bko_holt load::again::table::a_stopped_run_over_a_closed_array_goes_on
- lib-bko_holt load::again::table::a_twin_that_comes_later_has_marks_of_its_own
- lib-bko_holt load::again::table::an_older_group_comes_back_with_its_array
- lib-bko_holt load::again::table::another_backups_copy_has_a_code_of_its_own
- lib-bko_holt load::again::table::another_disks_open_container_is_left_alone
- lib-bko_holt load::again::table::nothing_is_mounted_while_a_stage_has_not_ended
- lib-bko_holt load::again::table::random::a_restore_that_fails_anywhere_goes_on
- lib-bko_holt load::again::table::two_disks_with_arrays
- lib-bko_holt load::again::table::two_disks_with_containers
- lib-bko_holt load::again::table::two_disks_with_partitions
- lib-bko_holt load::again::table::two_disks_with_volumes
- lib-bko_holt load::again::table::what_was_open_before_assemble_stays_open
- lib-bko_holt load::again::table::whose_copy_goes_by_a_name
- lib-bko_holt load::again::what_a_stopped_restore_made_empty_is_no_only_copy
- lib-bko_holt load::again::what_an_array_gave_back_as_assemble_stopped_is_not_made_anew
- lib-bko_holt load::again::what_is_older_than_the_partition_stage_is_not_mounted
- lib-bko_holt load::again::what_latest_is_may_not_be_known
- lib-bko_holt load::again::what_shows_in_the_new_partitions_is_older
- lib-bko_holt load::asmade::tests::a_finished_dragonfly_restore_is_known
- lib-bko_holt load::asmade::tests::a_finished_netbsd_restore_is_known
- lib-bko_holt load::asmade::tests::a_finished_openbsd_restore_is_known
- lib-bko_holt load::asmade::tests::a_format_stage_that_failed_is_not_finished
- lib-bko_holt load::asmade::tests::an_unfinished_restore_says_which_stage_is_next
- lib-bko_holt load::asmade::tests::another_table_or_dump_is_not_finished
- lib-bko_holt load::asmade::tests::going_on_with_erase_keeps_what_is_done
- lib-bko_holt load::asmade::tests::what_changed_since_the_restore_is_refused
- lib-bko_holt load::asmade::tests::what_is_in_a_container_goes_by_the_containers_identifier
- lib-bko_holt load::exec::tests::a_boot_stage_finds_only_its_own_restores_kept_files
- lib-bko_holt load::exec::tests::a_boot_stage_never_puts_back_another_restores_lvm_devices_file
- lib-bko_holt load::exec::tests::a_boot_stage_run_again_puts_back_its_own_lvm_devices_file
- lib-bko_holt load::exec::tests::a_boot_stage_run_again_takes_off_the_top_it_left_mounted
- lib-bko_holt load::exec::tests::a_boot_stage_with_removable_forgets_the_old_fallback
- lib-bko_holt load::exec::tests::a_command_of_a_killed_run_that_names_the_top_stops_the_stage
- lib-bko_holt load::exec::tests::a_commit_run_reports_each_step
- lib-bko_holt load::exec::tests::a_commit_run_runs_the_archiver_as_planned
- lib-bko_holt load::exec::tests::a_commit_with_a_sysroot_runs_nothing
- lib-bko_holt load::exec::tests::a_discard_part_way_is_said_by_the_other_boot_stage
- lib-bko_holt load::exec::tests::a_disk_made_anew_by_its_name_alone_leaves_word
- lib-bko_holt load::exec::tests::a_disk_under_another_name_is_the_same_one
- lib-bko_holt load::exec::tests::a_dry_run_runs_the_archiver_dry
- lib-bko_holt load::exec::tests::a_dry_run_ticks_through_every_stage
- lib-bko_holt load::exec::tests::a_failed_copy_leaves_no_complete_mark
- lib-bko_holt load::exec::tests::a_failure_and_problems_end_the_stream
- lib-bko_holt load::exec::tests::a_failure_keeps_the_warnings_before_it
- lib-bko_holt load::exec::tests::a_format_stage_run_again_takes_off_what_it_left_mounted
- lib-bko_holt load::exec::tests::a_geli_key_file_key_path_refuses_keeps_the_temporary_key
- lib-bko_holt load::exec::tests::a_key_file_the_restored_system_cant_read_keeps_the_temporary_key
- lib-bko_holt load::exec::tests::a_new_tree_has_nothing_an_earlier_one_kept
- lib-bko_holt load::exec::tests::a_no_label_list_of_no_use_is_discarded_unsaid
- lib-bko_holt load::exec::tests::a_partition_stage_run_again_needs_no_erase_for_its_own_table
- lib-bko_holt load::exec::tests::a_printed_boot_stage_says_what_another_restore_kept
- lib-bko_holt load::exec::tests::a_refused_partition_stage_leaves_a_half_done_restore_half_done
- lib-bko_holt load::exec::tests::a_restore_part_way_loses_nothing_kept
- lib-bko_holt load::exec::tests::a_restore_says_what_it_discards_and_so_does_the_other_boot_stage
- lib-bko_holt load::exec::tests::a_restore_stage_run_again_takes_off_the_top_it_left_mounted
- lib-bko_holt load::exec::tests::a_restore_whose_writes_failed_fails_there
- lib-bko_holt load::exec::tests::a_stage_left_partly_done_fails
- lib-bko_holt load::exec::tests::a_stage_part_way_leaves_what_was_kept_and_a_warning
- lib-bko_holt load::exec::tests::a_stage_that_began_counts_only_for_what_was_kept_then
- lib-bko_holt load::exec::tests::a_stage_that_changed_nothing_loses_nothing_kept
- lib-bko_holt load::exec::tests::a_stage_without_its_unfinished_mark_does_not_begin
- lib-bko_holt load::exec::tests::a_stop_before_the_first_command_hides_no_discard
- lib-bko_holt load::exec::tests::a_stop_by_sighup_names_it
- lib-bko_holt load::exec::tests::a_stop_ends_between_commands
- lib-bko_holt load::exec::tests::a_stop_in_zfs_assemble_has_a_way_out_without_a_reboot
- lib-bko_holt load::exec::tests::a_text_resume_after_a_reboot_needs_no_erase
- lib-bko_holt load::exec::tests::a_text_resume_onto_another_disk_than_the_records_is_refused
- lib-bko_holt load::exec::tests::a_text_resume_with_no_map_beside_an_earlier_restores_disk_is_refused
- lib-bko_holt load::exec::tests::a_top_left_mounted_and_in_use_stops_the_stage
- lib-bko_holt load::exec::tests::a_top_that_stays_is_a_failed_event_of_no_step
- lib-bko_holt load::exec::tests::an_imported_pool_leaves_close_not_done
- lib-bko_holt load::exec::tests::assemble_and_restore_forget_the_key_steps
- lib-bko_holt load::exec::tests::audit_b5_text_commit_says_the_plans_notes
- lib-bko_holt load::exec::tests::audit_b6_recheck_exec1_a_stop_in_format_is_next_with_close_done
- lib-bko_holt load::exec::tests::audit_b6_recheck_exec3_virtio_serial_and_a_used_disk_with_the_layouts_table
- lib-bko_holt load::exec::tests::audit_exec3_another_disk_under_the_same_name_is_not_wiped_without_erase
- lib-bko_holt load::exec::tests::audit_la5_a_serialless_disk_swapped_in_after_the_partition_stage_is_not_wiped_without_erase
- lib-bko_holt load::exec::tests::audit_la5_exec3_a_serialless_clone_with_the_layouts_table_is_not_wiped_without_erase
- lib-bko_holt load::exec::tests::audit_la9_text_commit_says_the_fits_notes
- lib-bko_holt load::exec::tests::audit_meta3_text_through_runs_a_failed_restore_again
- lib-bko_holt load::exec::tests::audit_r2rerun2_a_failed_boot_stage_leaves_the_mount_row_done
- lib-bko_holt load::exec::tests::audit_r2rerun3_start_again_after_a_failure_inside_a_btrfs_top
- lib-bko_holt load::exec::tests::audit_rewrite6_a_failed_boot_rerun_is_not_left_done
- lib-bko_holt load::exec::tests::close_after_a_made_restore_still_fails_on_what_isnt_there
- lib-bko_holt load::exec::tests::close_checks_the_file_systems_before_it_unmounts
- lib-bko_holt load::exec::tests::close_takes_off_what_a_killed_run_left_mounted
- lib-bko_holt load::exec::tests::haiku_stops_after_partition_for_a_restart
- lib-bko_holt load::exec::tests::one_load_at_a_time
- lib-bko_holt load::exec::tests::only_partition_onto_the_own_disk_without_erase_is_refused_in_text_mode
- lib-bko_holt load::exec::tests::p8_a_serialless_tableless_disk_swapped_in_after_the_partition_stage_is_not_wiped_without_erase
- lib-bko_holt load::exec::tests::problems_at_a_stages_turn
- lib-bko_holt load::exec::tests::restore_forgets_the_boot_stages_kept_copies
- lib-bko_holt load::exec::tests::start_again_takes_a_top_off_before_it_closes_the_container_under_it
- lib-bko_holt load::exec::tests::text_mode_ctrl_c_leaves_what_was_made
- lib-bko_holt load::exec::tests::the_boot_stage_wipes_the_keys_after_its_key_steps
- lib-bko_holt load::exec::tests::the_complete_mark_comes_last
- lib-bko_holt load::exec::tests::the_partition_stage_clears_the_copy_marks
- lib-bko_holt load::exec::tests::the_partition_stage_records_every_disk_or_none
- lib-bko_holt load::exec::tests::through_close_onto_the_own_disk_without_erase_says_nothing_was_restored
- lib-bko_holt load::exec::tests::through_does_not_wipe_a_changed_disk_without_erase
- lib-bko_holt load::exec::tests::through_redoes_what_a_stage_does_after_its_structure
- lib-bko_holt load::exec::tests::through_runs_a_failed_format_stage_again
- lib-bko_holt load::exec::tests::through_runs_the_partition_stage_on_a_table_load_did_not_write
- lib-bko_holt load::exec::tests::through_skips_restore_by_its_mark_under_json
- lib-bko_holt load::exec::tests::through_wipes_a_disk_with_no_table_load_did_not_wipe
- lib-bko_holt load::exec::tests::warnings_come_before_cmd_done
- lib-bko_holt load::exec::tests::what_is_discarded_is_a_warning_event_where_it_matters
- lib-bko_holt load::exec::tests::what_may_be_its_own_is_said_once
- lib-bko_holt load::exec::tests::without_erase_through_skips_as_before
- lib-bko_holt load::jsonout::tests::duplicate_name_note_in_the_document
- lib-bko_holt load::jsonout::tests::erase_gate
- lib-bko_holt load::jsonout::tests::fill_lv_in_the_plan
- lib-bko_holt load::jsonout::tests::keys_and_their_files
- lib-bko_holt load::jsonout::tests::no_key_needed_once_boots_key_steps_ran
- lib-bko_holt load::jsonout::tests::open_is_listed_not_hashed
- lib-bko_holt load::jsonout::tests::plan_document
- lib-bko_holt load::jsonout::tests::plan_hash
- lib-bko_holt load::jsonout::tests::writes_luks_beside_plain
- lib-bko_holt load::jsonout::tests::writes_md_raid1_on_two_targets
- lib-bko_holt load::jsonout::tests::writes_only_where_made
- lib-bko_holt load::keptwipe::tests::a_failed_assemble_runs_again
- lib-bko_holt load::keptwipe::tests::a_finished_restore_is_not_cleared
- lib-bko_holt load::keptwipe::tests::a_finished_restore_without_a_kept_header
- lib-bko_holt load::keptwipe::tests::a_restore_by_hand_is_not_cleared
- lib-bko_holt load::keptwipe::tests::another_backup_stopped_before_its_copy_goes_on
- lib-bko_holt load::keptwipe::tests::json_refuses_once
- lib-bko_holt load::keptwipe::tests::no_record_of_the_erase
- lib-bko_holt load::keptwipe::tests::without_a_kept_header_as_before
- lib-bko_holt load::plan::tests::a_bystander_the_stages_would_touch_stops_the_plan
- lib-bko_holt load::plan::tests::a_filesystem_bigger_than_its_partition_is_refused
- lib-bko_holt load::plan::tests::a_tool_only_a_script_runs_is_missed_first
- lib-bko_holt load::plan::tests::a_tool_that_fails_is_refused_before_the_wipe
- lib-bko_holt load::plan::tests::clean_plan
- lib-bko_holt load::plan::tests::duplicate_name_note_in_the_plan
- lib-bko_holt load::plan::tests::fit_largest_plans_a_smaller_target
- lib-bko_holt load::plan::tests::problems_carry_their_codes
- lib-bko_holt load::plan::tests::problems_give_exit_4
- lib-bko_holt load::plan::tests::zfs_module_is_loaded_before_zpool_is_asked
- lib-bko_holt load::status::tests::a_copy_of_another_snapshot_does_not_go_on
- lib-bko_holt load::status::tests::a_dataset_whose_name_ends_in_a_space_is_there
- lib-bko_holt load::status::tests::a_fitted_table_needs_the_same_flag_again
- lib-bko_holt load::status::tests::a_grown_table_is_cleared_by_erase
- lib-bko_holt load::status::tests::a_partition_past_the_disk_refused_only_where_the_table_is_written
- lib-bko_holt load::status::tests::a_reboot_goes_on_by_opening
- lib-bko_holt load::status::tests::a_reboot_with_a_luks_container
- lib-bko_holt load::status::tests::a_restored_log_does_not_mean_the_boot_stage_ran
- lib-bko_holt load::status::tests::a_stopped_copy_goes_on
- lib-bko_holt load::status::tests::a_table_no_fit_wrote_keeps_its_row
- lib-bko_holt load::status::tests::a_zfs_encryption_roots_temporary_key
- lib-bko_holt load::status::tests::an_lv_of_another_size_is_not_assembled
- lib-bko_holt load::status::tests::another_backups_complete_mark_is_not_this_ones
- lib-bko_holt load::status::tests::audit_la1_a_closed_tree_after_an_unfinished_restore_is_not_all_done
- lib-bko_holt load::status::tests::audit_la1_a_failed_boot_stage_leaves_its_start_mark_for_this_layout
- lib-bko_holt load::status::tests::audit_p2_text_next_opens_a_closed_tree_first
- lib-bko_holt load::status::tests::audit_p3_next_after_an_ended_assemble_and_close_is_partition
- lib-bko_holt load::status::tests::blank_disk_means_partition_next
- lib-bko_holt load::status::tests::close_wants_no_superblock_on_a_faulty_md_member
- lib-bko_holt load::status::tests::close_wants_no_uuid_on_a_partition_format_leaves_empty
- lib-bko_holt load::status::tests::fill_and_fill_lv_are_told_apart
- lib-bko_holt load::status::tests::fill_lv_inside_closed_luks_waits_for_open
- lib-bko_holt load::status::tests::go_on_in_the_same_session_reads_the_marks
- lib-bko_holt load::status::tests::ntfs_found_on_a_target_not_partitioned_is_mounted
- lib-bko_holt load::status::tests::open_adopts_no_record_for_the_sources_own_disk
- lib-bko_holt load::status::tests::remake_after_restore
- lib-bko_holt load::status::tests::status_document
- lib-bko_holt load::status::tests::temporary_keys
- lib-bko_holt load::status::tests::the_copy_marks
- lib-bko_holt load::status::tests::the_open_gate
- lib-bko_holt load::target::tests::a_4kn_source_onto_a_4kn_target_is_accepted
- lib-bko_holt load::target::tests::a_disk_with_a_read_error_is_never_blank
- lib-bko_holt load::target::tests::a_disk_with_no_table_named_with_erase_is_wiped_until_recorded
- lib-bko_holt load::target::tests::a_fit_of_one_disk_does_not_excuse_anothers_small_target
- lib-bko_holt load::target::tests::a_held_target_is_let_go_of_with_erase_only
- lib-bko_holt load::target::tests::a_hidden_nvme_path_is_never_a_target
- lib-bko_holt load::target::tests::a_left_out_disk_is_known_by_identity_table_or_filesystem
- lib-bko_holt load::target::tests::a_left_out_pool_is_found_after_other_filesystems
- lib-bko_holt load::target::tests::a_mount_beside_the_target_dir_is_not_loads_own
- lib-bko_holt load::target::tests::a_netbsd_record_keeps_the_kernels_size_over_a_rewritten_label
- lib-bko_holt load::target::tests::a_pool_of_that_name_on_another_disk
- lib-bko_holt load::target::tests::a_record_of_other_partitions_is_not_this_tables
- lib-bko_holt load::target::tests::a_refused_target_that_is_bigger_is_planned_as_bigger
- lib-bko_holt load::target::tests::a_resume_over_disks_with_and_without_a_table_agrees
- lib-bko_holt load::target::tests::a_same_named_pool_not_under_the_target_dir_holds_its_disk
- lib-bko_holt load::target::tests::a_same_named_pool_off_the_targets_is_renamed
- lib-bko_holt load::target::tests::a_same_named_volume_group_elsewhere_is_refused
- lib-bko_holt load::target::tests::a_volume_group_only_partly_on_the_targets_is_refused
- lib-bko_holt load::target::tests::a_wiped_disk_with_a_read_error_passes_the_later_stages
- lib-bko_holt load::target::tests::a_zero_mbr_signature_does_not_make_a_disk_ours
- lib-bko_holt load::target::tests::a_zvol_is_its_pools
- lib-bko_holt load::target::tests::an_empty_device_number_holds_nothing
- lib-bko_holt load::target::tests::bystanders_are_never_targets
- lib-bko_holt load::target::tests::disk_choice_resolves_every_form
- lib-bko_holt load::target::tests::erase_by_a_link_is_the_disk_it_resolves_to
- lib-bko_holt load::target::tests::erase_takes_the_by_id_link_map_takes
- lib-bko_holt load::target::tests::erasing_one_target_keeps_the_fitted_check_on_the_others
- lib-bko_holt load::target::tests::fit_largest_takes_a_smaller_target
- lib-bko_holt load::target::tests::haiku_a_table_this_session_wrote_is_ours_by_its_record
- lib-bko_holt load::target::tests::held_targets_carry_their_codes
- lib-bko_holt load::target::tests::how_another_disks_nodes_are_closed
- lib-bko_holt load::target::tests::loads_own_pool_on_a_target_named_with_erase_is_ours_busy
- lib-bko_holt load::target::tests::maps_by_flag_and_checks
- lib-bko_holt load::target::tests::one_of_the_layouts_uuids_beside_other_data_is_not_ours
- lib-bko_holt load::target::tests::problems_carry_their_codes
- lib-bko_holt load::target::tests::refusals
- lib-bko_holt load::target::tests::root_stacked_on_the_sources_own_disk_is_never_a_target
- lib-bko_holt load::target::tests::swap_on_a_target_partition_is_refused_even_with_erase
- lib-bko_holt load::target::tests::the_record_names_the_scans_serial_off_linux
- lib-bko_holt load::target::tests::the_sources_own_disk_is_let_go_of_too
- lib-bko_holt load::target::tests::the_sources_own_table_as_found_is_wiped_with_erase
- lib-bko_holt load::target::tests::what_a_bystander_would_be_touched_by
- lib-bko_holt load::target::tests::what_a_killed_run_left_in_run_dir_is_loads_own
- lib-bko_holt load::target::tests::without_the_pools_a_disk_that_may_hold_one_is_refused
- lib-bko_holt load::tests::lilo_passwords_are_never_shown
- lib-bko_holt other::haiku::tests::a_table_load_will_write_is_numbered_as_it_writes_it
- lib-bko_holt other::haiku::tests::a_table_that_stays_has_to_be_the_dumps
- lib-bko_holt other::haiku::tests::an_entry_past_the_disks_end_is_refused_before_the_wipe
- lib-bko_holt other::haiku::tests::stages_on_the_dumps_table_go_on
- lib-bko_holt other::load::tests::a_table_that_stays_has_to_be_the_dumps_with_its_wedges
- lib-bko_holt redact::tests::forms::duplicate_name_note_passes_report_bugs_proof
- lib-bko_holt report::tests::only_disk_leaves_out_other_disks_and_their_partitions
- lib-bko_holt scenarios::btrfs_seed::a_hidden_btrfs_on_a_seed_is_in_no_backup
- lib-bko_holt scenarios::btrfs_seed::a_hidden_seed_is_asked_about_as_any_filesystem
- lib-bko_holt scenarios::btrfs_seed::a_seed_on_the_sources_own_disk_is_not_erased_unasked
- lib-bko_holt scenarios::bystanders::a_bystander_is_never_named
- lib-bko_holt scenarios::bystanders::status_and_report_bug_name_them
- lib-bko_holt scenarios::mdwhole::a_restored_member_with_its_superblock_at_the_end_is_known
- lib-bko_holt scenarios::mdwhole::erase_is_never_said_of_what_this_restore_wrote
- lib-bko_holt scenarios::not_in_backup::a_disk_seen_through_a_view_of_its_place_has_its_files_in_the_backup
- lib-bko_holt scenarios::not_in_backup::a_hidden_btrfs_is_refused_in_place_with_all_that_was_hidden
- lib-bko_holt scenarios::not_in_backup::a_hidden_filesystem_is_no_problem_on_other_disks
- lib-bko_holt scenarios::not_in_backup::a_hidden_filesystem_that_the_backup_has_some_of_is_said_to_be_that
- lib-bko_holt scenarios::not_in_backup::a_mounted_lv_outside_an_own_tree_is_refused_until_its_disk_is_left_out
- lib-bko_holt scenarios::not_in_backup::a_pool_that_isnt_imported_is_said_by_the_dump
- lib-bko_holt scenarios::not_in_backup::a_restore_can_leave_the_pools_disk_alone
- lib-bko_holt scenarios::not_in_backup::a_whole_disks_filesystem_is_as_a_partitions
- lib-bko_holt scenarios::not_in_backup::an_extra_partition_is_refused_for_what_it_is
- lib-bko_holt scenarios::not_in_backup::an_extra_partition_of_any_type_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::an_extra_partition_on_the_systems_disk_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::an_older_dump_with_two_at_one_place_is_told_the_same
- lib-bko_holt scenarios::not_in_backup::another_systems_esp_is_said_to_come_back_empty
- lib-bko_holt scenarios::not_in_backup::apart::a_btrfs_on_a_seed_beside_the_tree_is_in_no_backup
- lib-bko_holt scenarios::not_in_backup::apart::a_member_of_an_md_array_that_did_not_start_is_not_held
- lib-bko_holt scenarios::not_in_backup::apart::a_mounted_partition_of_an_unknown_type_beside_an_own_tree_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::apart::a_partition_that_load_leaves_empty_beside_an_own_tree_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::apart::a_swap_partition_that_holds_something_else_beside_an_own_tree_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::apart::an_older_dumps_unknown_partition_is_seen_on_the_target
- lib-bko_holt scenarios::not_in_backup::apart::an_unknown_filesystem_in_luks_beside_an_own_tree_is_refused_by_its_container
- lib-bko_holt scenarios::not_in_backup::apart::an_unknown_filesystem_on_a_whole_disk_is_said_by_the_dump
- lib-bko_holt scenarios::not_in_backup::apart::an_unknown_partition_of_an_ordinary_system_is_said_as_before
- lib-bko_holt scenarios::not_in_backup::apart::swap_beside_an_own_tree_is_not_said_in_luks_either
- lib-bko_holt scenarios::not_in_backup::apart::what_load_cannot_make_in_luks_beside_an_own_tree_is_refused_on_any_disk
- lib-bko_holt scenarios::not_in_backup::beside_raw::a_mirror_with_a_half_on_the_systems_target_is_not_offered_to_leave_out
- lib-bko_holt scenarios::not_in_backup::beside_raw::an_idle_lv_beside_a_raw_volume_is_restored_once_accepted_or_left_out
- lib-bko_holt scenarios::not_in_backup::beside_raw::idle_lvs_beside_a_raw_volume_are_one_problem
- lib-bko_holt scenarios::not_in_backup::beside_raw::in_place_an_idle_lv_beside_a_raw_volume_is_refused_on_every_own_tree
- lib-bko_holt scenarios::not_in_backup::beside_raw::on_another_disks_target_leaving_the_disk_out_is_not_offered
- lib-bko_holt scenarios::not_in_backup::beside_raw::what_is_on_a_partition_beside_a_raw_volume_offers_to_leave_the_disk_out
- lib-bko_holt scenarios::not_in_backup::both_disks::a_mounted_lv_of_a_group_on_both_disks_is_restored_once_accepted
- lib-bko_holt scenarios::not_in_backup::both_disks::a_mounted_volume_in_luks_on_md_on_a_tied_lv_is_refused
- lib-bko_holt scenarios::not_in_backup::both_disks::an_lv_of_a_group_on_both_disks_is_refused_once_mounted_or_not_wherever_it_is
- lib-bko_holt scenarios::not_in_backup::both_disks::an_md_arrays_refusal_names_every_partition_that_goes
- lib-bko_holt scenarios::not_in_backup::both_disks::in_place_a_mounted_lv_of_a_group_on_both_disks_is_refused_on_every_own_tree
- lib-bko_holt scenarios::not_in_backup::both_disks::in_place_a_mounted_partition_beside_a_group_on_both_disks_is_refused
- lib-bko_holt scenarios::not_in_backup::both_disks::in_place_an_md_partition_beside_a_raw_volume_is_refused_on_every_own_tree
- lib-bko_holt scenarios::not_in_backup::by_name::a_partition_with_no_named_type_is_not_refused
- lib-bko_holt scenarios::not_in_backup::by_name::a_plain_fuse_mount_hides_no_idle_ntfs_on_linux
- lib-bko_holt scenarios::not_in_backup::by_name::a_whole_disk_that_only_udev_names_is_refused_as_another_disks_target
- lib-bko_holt scenarios::not_in_backup::by_name::an_idle_ntfs_off_linux_is_one_too
- lib-bko_holt scenarios::not_in_backup::by_name::an_idle_ntfs_or_exfat_is_refused_in_place_on_any_system
- lib-bko_holt scenarios::not_in_backup::by_name::an_ntfs_on_an_lv_or_an_arrays_partition_or_mounted
- lib-bko_holt scenarios::not_in_backup::by_name::what_is_in_use_or_blank_is_not_said_to_be_lost
- lib-bko_holt scenarios::not_in_backup::by_name::what_only_udev_names_is_refused_in_place_on_any_system
- lib-bko_holt scenarios::not_in_backup::by_name::what_only_udev_names_on_an_md_partition_is_refused_by_its_array
- lib-bko_holt scenarios::not_in_backup::data_disks_that_go_together_are_refused_together
- lib-bko_holt scenarios::not_in_backup::every_kind::each_kind_of_device_has_a_row
- lib-bko_holt scenarios::not_in_backup::every_kind::each_type_of_content_has_a_row
- lib-bko_holt scenarios::not_in_backup::in_place::a_fat_without_a_volume_id_is_asked_about_where_its_place_cannot_be_read
- lib-bko_holt scenarios::not_in_backup::in_place::a_partition_in_luks_beside_an_own_tree_is_refused_by_its_container
- lib-bko_holt scenarios::not_in_backup::in_place::a_reformat_of_a_filesystem_in_no_backup_is_refused_all_the_same
- lib-bko_holt scenarios::not_in_backup::in_place::an_unmounted_esp_without_files_beside_an_own_tree_is_not_refused
- lib-bko_holt scenarios::not_in_backup::in_place::an_unmounted_partition_beside_an_own_tree_is_refused_whatever_it_holds
- lib-bko_holt scenarios::not_in_backup::in_place::only_plan_refuses_what_the_whole_run_would
- lib-bko_holt scenarios::not_in_backup::layers::a_btrfs_with_one_device_on_an_lv_beside_an_own_tree_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::layers::a_filesystem_on_layers_beside_an_own_tree_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::layers::a_pool_on_layers_beside_an_own_tree_is_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::layers::an_lv_beside_an_own_tree_that_the_backup_has_as_an_image_is_not_refused
- lib-bko_holt scenarios::not_in_backup::layers::an_md_array_that_a_restore_made_beside_an_own_tree_is_not_refused
- lib-bko_holt scenarios::not_in_backup::layers::an_md_array_with_partitions_beside_an_own_tree_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::layers::an_unmounted_lv_of_an_ordinary_system_is_said_as_before
- lib-bko_holt scenarios::not_in_backup::layers::what_load_makes_nothing_of_on_layers_is_said_as_it_is
- lib-bko_holt scenarios::not_in_backup::on_lvm::a_stale_md_member_on_an_lv_is_no_only_copy
- lib-bko_holt scenarios::not_in_backup::on_lvm::in_place_a_container_on_an_lv_is_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::on_lvm::in_place_lvs_on_two_disks_are_one_problem
- lib-bko_holt scenarios::not_in_backup::on_lvm::in_place_one_on_an_lv_is_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::on_lvm::in_place_the_lvs_of_two_containers_are_one_problem
- lib-bko_holt scenarios::not_in_backup::on_lvm::in_place_what_is_more_layers_over_an_lv_is_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::on_lvm::one_on_an_lv_that_is_mounted_whole_is_no_matter
- lib-bko_holt scenarios::not_in_backup::only_what_the_target_holds_as_it_was_is_refused
- lib-bko_holt scenarios::not_in_backup::partly::a_bind_of_a_disk_that_is_mounted_whole_is_no_matter
- lib-bko_holt scenarios::not_in_backup::partly::a_btrfs_subvolume_with_only_a_bind_of_it_mounted_is_refused
- lib-bko_holt scenarios::not_in_backup::partly::a_hidden_subvolume_and_a_part_of_another_are_both_named
- lib-bko_holt scenarios::not_in_backup::partly::a_part_of_a_subvolume_has_its_own_line_of_fstab
- lib-bko_holt scenarios::not_in_backup::partly::a_refusal_names_every_subvolume
- lib-bko_holt scenarios::not_in_backup::partly::an_older_dump_goes_by_what_was_mounted
- lib-bko_holt scenarios::not_in_backup::partly::in_place_a_disk_with_only_a_bind_of_it_mounted_is_refused
- lib-bko_holt scenarios::not_in_backup::partly::in_place_a_subvolume_mounted_nowhere_is_refused
- lib-bko_holt scenarios::not_in_backup::partly::in_place_an_md_array_with_a_partition_mounted_nowhere_is_refused
- lib-bko_holt scenarios::not_in_backup::partly::in_place_an_ntfs_with_only_a_bind_of_it_mounted_is_refused
- lib-bko_holt scenarios::not_in_backup::partly::of_an_md_array_only_the_partition_mounted_nowhere_is_named
- lib-bko_holt scenarios::not_in_backup::partly::one_that_holds_a_mounted_subvolume_is_refused_for_its_own_files
- lib-bko_holt scenarios::not_in_backup::pools::a_kept_pool_and_one_not_imported_are_each_accepted_alone
- lib-bko_holt scenarios::not_in_backup::pools::a_left_out_spare_is_no_target
- lib-bko_holt scenarios::not_in_backup::pools::a_namesake_on_the_system_disk_does_not_keep_the_disk_in
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_beside_a_raw_volume_is_refused_until_its_disk_is_left_out
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_on_a_partition_beside_a_raw_volume_is_refused
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_on_a_volume_is_on_the_disks_under_it
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_on_the_systems_own_disk_is_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_on_two_disks_is_left_out_with_both
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_that_load_cant_make_is_not_one_to_accept
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_to_export_before_the_disks_are_left_out_of_a_dump
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_whose_disk_cant_be_left_out_is_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::pools::a_replaced_device_not_in_the_dump_leaves_a_pool_to_accept
- lib-bko_holt scenarios::not_in_backup::pools::a_table_load_cant_make_names_every_disk_to_leave_out
- lib-bko_holt scenarios::not_in_backup::pools::what_is_on_an_arrays_partition_is_left_out_with_its_disks
- lib-bko_holt scenarios::not_in_backup::restored_in_place_a_hidden_filesystem_is_refused
- lib-bko_holt scenarios::not_in_backup::what_a_restore_made_anew_is_told_from_the_dumps_own
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_dataset_that_is_empty_or_a_clone_or_the_systems_is_not_refused
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_dataset_under_a_later_mount_is_refused_off_linux_too
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_hidden_dataset_is_refused_as_any_filesystem_is
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_pool_in_geli_is_looked_for_on_its_partition
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_pool_in_luks_or_on_lvm_goes_by_what_is_under_it
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_pool_is_known_by_its_device_or_may_be_a_restores
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_pool_that_the_stick_did_not_open_is_not_in_its_backup
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_pools_disk_is_looked_for_by_its_slice_or_asked_about
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_restores_pool_in_luks_or_on_md_is_asked_about_again
- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_volumes_name_that_a_device_has_does_not_answer_for_it
- lib-bko_holt scenarios::not_in_backup::zfs_sets::in_place_a_pools_volumes_and_idle_datasets_are_refused_until_accepted
- lib-bko_holt scenarios::not_in_backup::zfs_sets::the_sticks_and_bko_backups_layouts_are_told_apart
- lib-bko_holt scenarios::not_in_backup::zfs_sets::what_answers_for_a_pool_is_said
- lib-bko_holt scenarios::openkylin::openkylin_status_absent_mount_point_done_after_boot
- lib-bko_holt scenarios::pclinuxos::pclinuxos_bios_xfs_metadir_on_an_older_rescue_kernel
- lib-bko_holt scenarios::rawvol::a_failed_assemble_says_how_to_start_again
- lib-bko_holt scenarios::rawvol::a_raw_volume_the_backup_hasnt_comes_back_empty_by_name
- lib-bko_holt scenarios::rawvol::a_recorded_dump_whose_fstab_names_the_accepted_copy_is_refused
- lib-bko_holt scenarios::rawvol::a_recorded_dump_with_luks_on_a_raw_lv_is_refused_without_its_image
- lib-bko_holt scenarios::rawvol::an_accepted_thin_snapshot_is_assembles
- lib-bko_holt scenarios::rawvol::fstab_names_the_mounted_btrfs_not_its_raw_thin_snapshot
- lib-bko_holt scenarios::rawvol::no_raw_write_under_an_imported_pool
- lib-bko_holt scenarios::rawvol::thin_snapshots_are_the_restore_stages
- lib-bko_holt scenarios::space::a_shrink_is_refused_only_if_the_backup_says_so_too
- lib-bko_holt scenarios::space::the_plan_has_the_refusal
- lib-bko_holt scenarios::steamos::steamos_leave_out_disk
- lib-bko_holt scenarios::truenas::a_pools_disk_left_out_has_no_enrolment_and_no_pair
- lib-bko_holt scenarios::unbacked::a27_an_unmounted_filesystem_on_md_or_luks_is_not_erased_in_place
- lib-bko_holt scenarios::unbacked::a_closed_container_is_found_where_devices_have_no_node
- lib-bko_holt scenarios::unbacked::a_container_whose_place_cant_be_read_is_asked_about
- lib-bko_holt scenarios::unbacked::a_member_kicked_out_of_a_running_md_array_is_not_an_only_copy
- lib-bko_holt scenarios::unbacked::a_target_that_isnt_blank_is_asked_about_where_something_was_left_out
- lib-bko_holt scenarios::unbacked::an_only_copy_that_cant_be_told_from_a_restores_own_is_asked_about
- lib-bko_holt scenarios::unbacked::an_only_copy_that_uses_less_now_is_asked_about_unless_empty
- lib-bko_holt scenarios::unbacked::an_unassembled_md_members_only_copy_is_not_erased
- lib-bko_holt scenarios::unbacked::crypto_1_a_closed_luks_container_on_md_is_not_erased_unasked
- lib-bko_holt scenarios::unbacked::crypto_1_a_closed_luks_containers_only_copy_is_not_erased
- lib-bko_holt scenarios::unbacked::r2stacks_3_the_only_copy_of_an_unmounted_filesystem_is_not_erased
- lib-bko_holt scenarios::unbacked::the_only_copy_behind_a_table_that_cant_be_read_is_asked_about
- lib-bko_holt scenarios::unbacked::the_only_copy_on_another_source_disks_target_is_not_erased
- lib-bko_holt scenarios::unbacked::the_only_copy_over_an_old_table_that_cant_be_read_is_asked_about
- lib-bko_holt scenarios::unbacked::what_the_list_has_not_is_asked_about_beside_the_disk
- lib-bko_holt scenarios::wholedisk::an_extended_partition_already_there_is_not_refused
- lib-bko_holt scenarios::wholedisk::what_write_table_refuses_the_plan_refuses
- lib-bko_holt scenarios::wholeitself::a_fat_on_the_disk_itself
- lib-bko_holt scenarios::wholeitself::an_empty_disk_with_boot_code
- lib-bko_holt scenarios::zfs_root::a14_in_place_a_stale_same_named_pool_is_not_erased_unasked
- lib-bko_holt scenarios::zfs_root::a_stale_pool_is_found_where_partitions_have_no_node
- lib-bko_holt scenarios::zfs_root::a_stale_pool_on_a_disk_that_cant_be_read_is_asked_about
- lib-bko_holt scenarios::zfs_root::an_old_pool_is_asked_about_beside_what_was_left_out
- lib-bko_holt scenarios::zfs_root::p5_in_place_a_stale_pool_on_luks_or_md_is_not_erased_unasked
- lib-bko_holt scenarios::zfs_root::what_was_left_out_is_asked_about_with_pools_too
- lib-bko_holt scenarios::zimaos::zimaos_fit_changes_p8_only
- lib-bko_holt scenarios::zimaos::zimaos_leave_out_disk
- lib-bko_holt scenarios::zimaos::zimaos_left_out_disk_has_no_enrolment_and_no_pair
- test-bs2_plan bs2_plan_a_corpus_dump_onto_a_smaller_target
- test-bs2_plan bs2_plan_slackware_onto_the_rescuers_virtio_targets
- test-golden_plans golden_backup_sources_are_loads_mounts
- test-golden_plans golden_backup_sources_check
- test-golden_plans golden_backup_sources_of_illumos_bes
- test-golden_plans golden_corpus_holds_together
- test-golden_plans golden_invariant_disk_ids_round_tripped
- test-golden_plans golden_invariant_every_fstab_mount_planned
- test-golden_plans golden_invariant_root_mounted
- test-golden_plans golden_invariants_hold_on_a_synthetic_plan
- test-golden_plans golden_modes
- test-golden_plans golden_plans
- test-golden_plans golden_text_holds_what_status_looks_for
- test-invariants_quoting a_mount_point_load_quotes_is_planned
- test-json_cli no_commit_refuses_commit
- test-json_cli plan_is_a_document
- test-load_cli plan_and_status
- test-load_cli text_that_was_cut_short_doesnt_end_with_0
- test-plan_json corpus_plan_documents
- test-unmade a_thin_lv_bigger_than_its_pool_is_planned
- test-unmade nothing_is_computed_with_what_load_doesnt_make
- test-unmade what_load_doesnt_make_is_held_to_its_devices_size_alone

## run-dir: freebsd netbsd openbsd dragonfly illumos

The test names /run/bko-holt, where bko-holt keeps its files on Linux, in a command it expects or in its tree. Elsewhere that is /var/run/bko-holt (`load::RUN_DIR`). `openkylin_absent_mount_point_steps_run` stops earlier where `touch -d @SECONDS` is refused (`touch`).

- lib-bko_holt load::commands::tests::close::the_boot_stage_puts_the_atimes_back_that_it_moved
- lib-bko_holt load::commands::tests::keyslots::a_given_passphrase_and_its_key_file_beside_argon2
- lib-bko_holt load::snapid::tests::what_the_archiver_is_asked
- lib-bko_holt load::unlisted::tests::mounted_twice_is_restored_once
- lib-bko_holt scenarios::linuxlite::linuxlite_key_file_record_checked
- lib-bko_holt scenarios::linuxlite::linuxlite_key_file_slot_back
- lib-bko_holt scenarios::linuxlite::linuxlite_key_file_slot_luks2_cost
- lib-bko_holt scenarios::luks_keys::luks1_grub_cryptodisk_boot_inside_needs_a_passphrase
- lib-bko_holt scenarios::luks_keys::luks1_mkinitcpio_files_key_file_pearos
- lib-bko_holt scenarios::luks_keys::luks1_restored_key_file_with_and_without_key_file
- lib-bko_holt scenarios::luks_keys::luks_key_file_behind_a_link
- lib-bko_holt scenarios::luks_keys::luks_restored_key_file_with_and_without_key_file
- lib-bko_holt scenarios::openkylin::openkylin_absent_mount_point_steps_run
- lib-bko_holt scenarios::openkylin::openkylin_plan_restores_ostree_on_luks_and_lvm
- lib-bko_holt scenarios::openkylin_custom::openkylin_custom_plan
- lib-bko_holt scenarios::parrot::parrot_guest
- lib-bko_holt scenarios::rawvol::raw_images_in_the_plan
- lib-bko_holt scenarios::sparky::sparky_guest
- lib-bko_holt scenarios::vanilla::vanilla_sysroot_untouched

## mounts: freebsd netbsd openbsd dragonfly illumos

The test says what is mounted, or that there are no EFI variables, in a tree's /proc/self/mountinfo, which bko-holt reads on Linux alone.

- lib-bko_holt bugreport::tests::r2bugreport_3_mount_option_secrets_reach_no_report
- lib-bko_holt load::exec::tests::failure_codes
- lib-bko_holt load::ostree::tests::restored_shows_by_the_repository

## mounts-bsd: freebsd netbsd openbsd dragonfly

As `mounts`, with an illumos /etc/mnttab in the tree too, which is read on illumos.

- lib-bko_holt scenarios::openindiana::openindiana_boot_stage_stopped_after_its_unmounts

## dump: freebsd netbsd openbsd dragonfly illumos

The test dumps a Linux system laid out in a tree with the whole of `dump` or `report-bug`. Off Linux those report the running system's own kind (`other::dump`), and the ZFS boot environments of ZFSBootMenu and TrueNAS are read on Linux alone (`zfs_be::dump_sources`). A restore of that dump then has the cause of `disks` too, and EasyOS's that of `inode-flags`.

- lib-bko_holt dump_layout_tests::recovery_keys_are_scrubbed
- lib-bko_holt scenarios::not_in_backup::a_disk_with_a_pool_is_one_to_leave_out
- lib-bko_holt scenarios::not_in_backup::an_esp_mounted_elsewhere_is_not_the_systems
- lib-bko_holt scenarios::not_in_backup::an_idle_pool_beside_an_own_tree_is_to_be_left_out
- lib-bko_holt scenarios::not_in_backup::an_older_dump_with_a_disk_over_an_own_trees_partition_is_said_by_load
- lib-bko_holt scenarios::not_in_backup::an_own_trees_hidden_partition_is_refused_in_place
- lib-bko_holt scenarios::not_in_backup::another_disk_over_an_own_trees_partition_refuses_the_dump
- lib-bko_holt scenarios::not_in_backup::apart::a_partition_beside_steamos_is_warned_of_whatever_it_holds
- lib-bko_holt scenarios::not_in_backup::apart::a_type_that_load_cannot_make_beside_steamos_is_refused
- lib-bko_holt scenarios::not_in_backup::apart::an_array_that_did_not_start_beside_an_own_tree_is_said_once
- lib-bko_holt scenarios::not_in_backup::apart::an_unknown_filesystem_on_a_whole_disk_beside_an_own_tree_is_said
- lib-bko_holt scenarios::not_in_backup::in_place::kde_linuxs_esp_is_the_one_its_loader_was_started_from
- lib-bko_holt scenarios::not_in_backup::in_place::the_systems_own_esp_is_never_another_systems
- lib-bko_holt scenarios::not_in_backup::kde_linux_knows_its_own_esp_from_another_disks
- lib-bko_holt scenarios::not_in_backup::layers::a_filesystem_on_layers_beside_steamos_is_warned_of
- lib-bko_holt scenarios::not_in_backup::layers::nothing_on_a_second_disk_beside_an_own_tree_is_said_to_mount_and_back_up
- lib-bko_holt scenarios::not_in_backup::lost_halves::a_lost_device_with_its_labels_is_said_wherever_the_pool_may_be_imported
- lib-bko_holt scenarios::not_in_backup::pools::a_pool_beside_a_raw_volume_on_zimaos
- lib-bko_holt scenarios::not_in_backup::what_else_is_over_an_own_trees_partition_only_warns
- lib-bko_holt scenarios::not_in_backup::whatever_another_disk_has_over_an_own_trees_partition_refuses_the_dump
- lib-bko_holt scenarios::ostree::atomic_45_guests
- lib-bko_holt scenarios::ostree::composefs_backend_is_refused
- lib-bko_holt scenarios::solus::solus_unmounted_esp_refuses
- lib-bko_holt scenarios::tinyhat::tinyhat_live_refusals
- lib-bko_holt scenarios::tinyhat::tinyhat_sysroot_untouched
- lib-bko_holt scenarios::tinyhat::tinyhat_without_its_os_release_is_refused
- lib-bko_holt scenarios::truenas::truenas_bootfs_and_targets
- lib-bko_holt scenarios::truenas::truenas_guest
- lib-bko_holt scenarios::truenas::truenas_mirror_guest
- lib-bko_holt scenarios::truenas::truenas_refusals
- lib-bko_holt scenarios::zfsbootmenu::a_bootfs_the_backup_has_no_source_for_is_warned_of
- lib-bko_holt scenarios::zfsbootmenu::zfsbootmenu_encrypted
- lib-bko_holt scenarios::zfsbootmenu::zfsbootmenu_guest
- lib-bko_holt scenarios::zimaos::zimaos_live
- test-cli dump_prints_its_warnings
- test-cli dump_says_when_zfs_failed
- test-cli sysroot_dump_is_json
- test-cli sysroot_dump_keyboard_and_time
- test-dump_layout dump_layout_is_bko_holt_dump

## inode-flags: freebsd netbsd openbsd dragonfly illumos

EasyOS is backed up only when its inode flags could be read (fscrypt), and they are read on Linux alone.

- lib-bko_holt scenarios::easyos::easyos_boot_areas_read_short_are_said
- lib-bko_holt scenarios::easyos::easyos_faulty_boot_areas_are_refused_by_the_plan
- lib-bko_holt scenarios::easyos::easyos_leaves_out_a_disk_named_by_a_link
- lib-bko_holt scenarios::easyos::easyos_live
- lib-bko_holt scenarios::easyos::easyos_live_fscrypt_anywhere
- lib-bko_holt scenarios::easyos::easyos_live_reads_the_fat_as_it_is_now
- lib-bko_holt scenarios::easyos::easyos_live_refusals
- lib-bko_holt scenarios::easyos::easyos_load_from_offline_dump
- lib-bko_holt scenarios::easyos::easyos_load_plan
- lib-bko_holt scenarios::easyos::easyos_lost_found_kept_where_the_source_had_one
- lib-bko_holt scenarios::easyos::easyos_offline
- lib-bko_holt scenarios::easyos::easyos_offline_second_disk

## overlayfs: freebsd netbsd openbsd dragonfly illumos

SteamOS's /etc is an overlay, whose origins are read on Linux alone, so the dump has a warning that the test doesn't expect ("overlayfs is Linux's").

- lib-bko_holt scenarios::steamos::steamos_after_update
- lib-bko_holt scenarios::steamos::steamos_fresh_install
- lib-bko_holt scenarios::steamos::steamos_other_slot_not_cleanly_unmounted

## fd-paths: freebsd netbsd openbsd dragonfly illumos

load takes the inode flags off a restored Linux tree by paths that start at /proc/self/fd/N (`load::unflag`), on Linux alone; the test makes a tree deeper than PATH_MAX the same way. FreeBSD, OpenBSD and DragonFly have no such paths, and mkdir through NetBSD's and illumos's fails.

- lib-bko_holt load::unflag::tests::walks_past_path_max

## fd-paths-bsd: freebsd openbsd dragonfly

As `fd-paths`: the walk itself needs /proc/self/fd/N.

- lib-bko_holt load::unflag::tests::a_failure_is_reported_and_the_rest_done
- lib-bko_holt load::unflag::tests::a_shared_directorys_sticky_bit_goes
- lib-bko_holt load::unflag::tests::btrfss_empty_directories_go
- lib-bko_holt load::unflag::tests::clears_only_what_has_them

## root-meta: freebsd netbsd openbsd dragonfly illumos

The test runs `bko-holt root-meta` (the modes and times of GRUB's files after grub-install) for real. It works on 64-bit Linux alone, and says so (`load::rootmeta`).

- lib-bko_holt load::grubmeta::tests::a_stopped_boot_stage_run_again_has_the_restored_modes
- lib-bko_holt load::grubmeta::tests::a_tree_restored_anew_by_hand_has_its_own_modes
- lib-bko_holt load::grubmeta::tests::an_unreadable_attribute_doesnt_lose_the_mode
- lib-bko_holt load::grubmeta::tests::by_hand_a_list_without_birth_times_doesnt_count
- lib-bko_holt load::grubmeta::tests::grub_installs_new_files_get_the_restored_modes
- lib-bko_holt load::grubmeta::tests::links_never_lead_out_of_the_tree
- lib-bko_holt load::grubmeta::tests::the_list_holds_any_name_and_refuses_what_it_isnt

## birth-time: freebsd netbsd openbsd

As `root-meta`: a file's birth time is read on Linux alone (`rootmeta::born`), and the test expects one wherever Rust's standard library gives one. DragonFly has none there, and the test skips itself.

- lib-bko_holt load::grubmeta::tests::born_is_the_files_birth_time

## no-proc: freebsd openbsd

The dump of MocaccinoOS (Linux alone) removes the directories of dumps that were killed, and tells those by /proc/PID (`boot::packages::luet_stale`). Without /proc it leaves them.

- lib-bko_holt scenarios::mocaccino::mocaccino_luet_copy

## errno-text: illumos

The test has EPERM's text as Linux's ("Operation not permitted"); illumos's is "Not owner".

- lib-bko_holt load::unflag::tests::a_failure_is_reported_and_the_rest_done

## errno-95: freebsd netbsd dragonfly

The test has error 95 as Linux's (EOPNOTSUPP, "Operation not supported"); there that number has another text. root-meta sets such attributes on Linux alone.

- lib-bko_holt load::rootmeta::tests::only_btrfs_properties_refused_as_unsupported_warn

## linux-tools: freebsd netbsd openbsd dragonfly

The test runs a script that load runs on Linux alone, has bash read a command back, or has a stand-in for a Linux tool that needs GNU's: GNU `stat -c` (the initramfs scripts, and the btrfs that `sh_btrfs` stands in for) and bash aren't there.

- lib-bko_holt load::commands::tests::btrfs::a_file_in_a_snapshot_in_its_place_stays
- lib-bko_holt load::commands::tests::btrfs::a_nested_subvolume_in_the_wrong_place_is_made_in_the_right_one
- lib-bko_holt load::commands::tests::btrfs::a_nested_subvolume_isnt_made_through_a_symlink
- lib-bko_holt load::commands::tests::btrfs::a_subvolume_nested_in_a_shared_snapshot_finds_its_place
- lib-bko_holt load::commands::tests::btrfs::a_symlink_in_a_snapshot_in_its_place_gets_no_nested_subvolume
- lib-bko_holt load::commands::tests::btrfs::a_whole_snapshot_in_its_place_keeps_the_subvolume_it_has
- lib-bko_holt load::commands::tests::cmd::an_odd_target_is_quoted_in_every_script
- lib-bko_holt load::commands::tests::cmd::odd_names_are_quoted_in_every_script
- lib-bko_holt load::commands::tests::scripts_crypttab::an_image_remade_for_its_crypttab_gets_back_its_mode_and_owner
- lib-bko_holt load::commands::tests::scripts_dracut::a_remade_image_gets_back_its_mode_and_owner
- lib-bko_holt load::commands::tests::scripts_dracut::an_image_that_wasnt_there_or_whose_dracut_failed_keeps_dracuts_mode
- lib-bko_holt load::commands::tests::slackware::a_directory_is_told_apart_whatever_the_time_zone
- lib-bko_holt scenarios::slackware::slackware_current_thinkpad

## gnu-stat: freebsd netbsd openbsd dragonfly

Not run on these systems yet: by reading the tests and the systems' own stat.c. As `linux-tools`: the script round `bootctl install` on a Gentoo (Linux alone, `load::gentoo_bls::BOOTCTL_KEEP_ETC`) reads an mtime with GNU's `stat -c %.9Y`, fails without it, and says so.

- lib-bko_holt load::gentoo_bls::tests::bootctl_failures
- lib-bko_holt load::gentoo_bls::tests::bootctl_leaves_etc_as_it_was
- lib-bko_holt load::gentoo_bls::tests::bootctl_leaves_the_tokens_inode
- lib-bko_holt load::gentoo_bls::tests::bootctl_ref_that_says_too_little
- lib-bko_holt load::gentoo_bls::tests::bootctl_steps_in_order
- lib-bko_holt load::gentoo_bls::tests::bootctl_stopped_anywhere
- lib-bko_holt load::gentoo_bls::tests::bootctl_stopped_twice
- lib-bko_holt scenarios::gentoo_bls::bootctl_keep_etc_stopped_keeps_the_sources_token
- lib-bko_holt scenarios::gentoo_bls::bootctl_keep_etc_undoes_entry_token

## gnu-touch: freebsd netbsd openbsd dragonfly illumos

As `gnu-stat`, by reading touch.c: the script puts the mtime back with `touch -d @SECONDS.NANOSECONDS`, which is GNU's (NetBSD's takes `@SECONDS`, but no fraction). `rmdir --ignore-fail-on-non-empty`, which it runs for a source without /etc/kernel, is GNU's too.

- lib-bko_holt load::gentoo_bls::tests::bootctl_keeps_nothing_anew_after_a_stop
- lib-bko_holt load::gentoo_bls::tests::bootctl_needs_the_token

## gnu-touch-illumos: illumos

As `gnu-touch`. On the BSDs these fail before that, for `gnu-stat`'s reason.

- lib-bko_holt load::gentoo_bls::tests::bootctl_failures
- lib-bko_holt load::gentoo_bls::tests::bootctl_leaves_etc_as_it_was
- lib-bko_holt load::gentoo_bls::tests::bootctl_leaves_the_tokens_inode
- lib-bko_holt load::gentoo_bls::tests::bootctl_steps_in_order
- lib-bko_holt load::gentoo_bls::tests::bootctl_stopped_anywhere
- lib-bko_holt load::gentoo_bls::tests::bootctl_stopped_twice
- lib-bko_holt scenarios::gentoo_bls::bootctl_keep_etc_stopped_keeps_the_sources_token
- lib-bko_holt scenarios::gentoo_bls::bootctl_keep_etc_undoes_entry_token

## gnu-find: illumos

Not run there yet: by reading the tests and illumos's find.c. The tests list what a restore made with GNU's `find -printf`, which illumos's find hasn't got. On the BSDs these fail before that, for `linux-tools`' reason.

- lib-bko_holt load::commands::tests::btrfs::a_nested_subvolume_in_the_wrong_place_is_made_in_the_right_one
- lib-bko_holt load::commands::tests::btrfs::a_nested_subvolume_isnt_made_through_a_symlink
- lib-bko_holt load::commands::tests::btrfs::a_symlink_in_a_snapshot_in_its_place_gets_no_nested_subvolume
- lib-bko_holt load::commands::tests::btrfs::a_whole_snapshot_in_its_place_keeps_the_subvolume_it_has

## gnu-env: freebsd netbsd openbsd dragonfly illumos

Not run on these systems yet: by reading the tests and the systems' own env.c. The tests start ugrd's script (Linux alone, `load::ugrd::UGRD_ONE_IMAGE`) by `env --default-signal=...`, which is GNU's; the others' env refuses it, and the script never runs.

- lib-bko_holt load::ugrd::tests::one_image_a_link
- lib-bko_holt load::ugrd::tests::one_image_any_command_fails
- lib-bko_holt load::ugrd::tests::one_image_kept_on_failure
- lib-bko_holt load::ugrd::tests::one_image_killed_anywhere
- lib-bko_holt load::ugrd::tests::one_image_leaves_no_build
- lib-bko_holt load::ugrd::tests::one_image_missing
- lib-bko_holt load::ugrd::tests::one_image_remade
- lib-bko_holt load::ugrd::tests::one_image_signalled_anywhere

## readlink: freebsd netbsd dragonfly

load's check of an open md or LUKS node (Linux's sysfs alone, `load::open::on_members`) uses GNU's `readlink -f`, which prints the path of a node that isn't there. Theirs prints nothing, so the test's check of such a node passes.

- lib-bko_holt load::open::tests::a_node_there_already_must_be_on_the_members

## mkfs-tools: freebsd netbsd openbsd dragonfly

The test runs dosfstools' mkfs.fat or e2fsprogs' mke2fs, which it looks for in /usr/sbin, /sbin and /usr/bin; the guest has neither there.

- lib-bko_holt scenarios::records::records_1_fat_label_in_the_oem_code_page
- lib-bko_holt scenarios::records::records_7a_latin1_ext_label

## dd: netbsd dragonfly illumos

load's script round GRUB on a NILFS2 disk (Linux alone) uses GNU dd's `status=none` and `conv=fsync`.

- lib-bko_holt load::commands::tests::grub::grub_bios_nilfs2_clears_again_when_nilfs2_writes_it_back
- lib-bko_holt load::commands::tests::grub::grub_bios_nilfs2_hides_the_superblock_while_grub_runs

## touch: freebsd openbsd dragonfly illumos

The test sets a time with `touch -d` in a form that GNU's touch takes.

- lib-bko_holt load::commands::tests::scripts_kaos::a_dracut_conf_d_made_for_the_drop_in_goes_with_it
- lib-bko_holt load::commands::tests::scripts_kaos::a_dracut_conf_d_that_isnt_a_directory_stays
- lib-bko_holt load::commands::tests::scripts_kaos::a_module_name_that_bash_could_run_fails_the_step_first
- lib-bko_holt load::commands::tests::scripts_kaos::a_signal_while_dracut_conf_d_is_made_or_removed_is_ignored
- lib-bko_holt load::commands::tests::scripts_kaos::a_signal_while_kaoss_hook_runs_leaves_no_drop_in
- lib-bko_holt load::commands::tests::scripts_kaos::an_administrators_drop_in_of_that_name_stays
- lib-bko_holt load::commands::tests::scripts_kaos::an_image_that_kaoss_hook_didnt_make_fails_the_step
- lib-bko_holt load::commands::tests::scripts_kaos::an_unreadable_image_gives_no_drop_in
- lib-bko_holt load::commands::tests::scripts_kaos::kaoss_hook_makes_both_images_and_finds_the_drop_in
- lib-bko_holt load::commands::tests::scripts_kaos::kaoss_hooks_failure_is_the_steps
- lib-bko_holt load::commands::tests::scripts_kaos::kaoss_images_are_made_by_dracut_without_the_hook
- lib-bko_holt load::commands::tests::scripts_kaos::without_the_hook_each_of_linuxs_files_must_be_there
- lib-bko_holt load::commands::tests::scripts_kaos::without_the_hook_two_kernels_are_refused
- lib-bko_holt load::mocaccino::tests::mocaccino_dracut_script

## sh-interrupt: freebsd dragonfly illumos

The test stops an archiver run by `sh -c 'ARCHIVER; echo after'`. Their sh goes on after a child that took the SIGINT and exited 130, where bash, dash and the others' stop too. The stop is sent and reported all the same, and only a Linux btrfs plan runs the archiver below a shell.

- lib-bko_holt load::exec::tests::a_stop_interrupts_the_archiver

## vanished: freebsd illumos

The walk of an overlay's upper directory (Linux alone) while its files go: reading a removed directory is an error on FreeBSD, and illumos lists a name replaced meanwhile twice.

- lib-bko_holt ovlorigin::tests::walk_skips_what_vanished

## whiteout: freebsd

The test makes an overlay's whiteout (a 0:0 character device), which can't be opened on Linux; FreeBSD reads it as an empty file. Only `bko-holt source` reads them, which runs on Linux alone.

- lib-bko_holt source::tests::a_text_file_with_a_byte_that_isnt_utf8_is_read

## illumos-sh: illumos

load's check of a restored SteamOS is a script for Linux's sh, which illumos's (ksh93) doesn't parse.

- lib-bko_holt load::steamos::tests::check_boot_records
- lib-bko_holt load::steamos::tests::check_grub_kernel_and_initramfs
- lib-bko_holt load::steamos::tests::check_grub_search_and_fsids
- lib-bko_holt load::steamos::tests::check_ignores_dev_conf
- lib-bko_holt load::steamos::tests::check_own_loader
- lib-bko_holt load::steamos::tests::check_partsets_and_gpt
- lib-bko_holt load::steamos::tests::check_passes
- lib-bko_holt load::steamos::tests::check_slot_with_part_of_grub
- lib-bko_holt load::steamos::tests::check_slot_without_grub
- lib-bko_holt load::steamos::tests::check_the_esp
- lib-bko_holt load::steamos::tests::efi_programs

## illumos-tools: illumos

Scripts of another system's restore, with illumos's tools: its sed ends the last line of a file that had no newline there (`health_check_rewrite_runs`, Linux alone), and the GELI backup script (FreeBSD alone) leaves the old backup; which tool does that wasn't looked into.

- lib-bko_holt load::transactional::tests::health_check_rewrite_runs
- lib-bko_holt other::geli::tests::boot_pool_layouts_boot_backup_is_written_again_after_setkey

## pool-log: freebsd netbsd openbsd dragonfly illumos (suspected defect)

The test's disks aren't seen (`disks`), and behind that is a fault of load's off Linux. Where a pool's data disk is new and blank, and only its log device is still there, load refuses the restore in place: it takes the log for the pool's only copy. `load::unbacked`'s search passes over a disk that had such a device itself (`twin`), but where it finds nothing, off Linux, the scan's word (`scanned`) is taken for every target. It should leave those disks out there too, as `scanned_on` does. Nothing is lost by it, and --accept-empty goes on.

- lib-bko_holt scenarios::not_in_backup::zfs_sets::a_kept_cache_or_log_of_a_pool_is_not_its_data

## other-tree: freebsd netbsd openbsd dragonfly illumos (suspected defect)

The test's disks aren't seen (`disks`), and behind that is a fault of load's off Linux. Another disk's tree that is mounted at --target (an earlier restore's, left there) is taken for the target's own, as `load::target::foreign_disk` and `foreign_pool` look on Linux alone: the mount stage counts as done, and restore and boot write into the other disk's tree. Seen in a build that takes itself for FreeBSD but finds the disks as on Linux; not tried on a real system.

- lib-bko_holt load::exec::tests::another_disks_tree_over_the_targets_is_not_theirs
- lib-bko_holt load::status::tests::another_disks_tree_is_not_the_targets_mounted
- lib-bko_holt load::target::tests::another_disks_tree_a_zfs_one_or_one_over_a_place

## read-directory: netbsd (suspected defect)

read(2) of a directory works on NetBSD. `recovery::random_bytes` refuses a plain file in the random device's place, but not a directory, whose bytes it then takes for random ones (on the other systems the read fails). It should refuse all but a character device.

- lib-bko_holt recovery::tests::random_source_refusals

## read-directory-text: netbsd

The same read(2): deepin's writable.json, a directory here, is refused as "isn't JSON", where the test has "can't be read".

- lib-bko_holt scenarios::deepin::deepin_dump_refuses_unfinished_changes

## sh-fd: netbsd

load's hostid script (Linux's /sys/module/spl alone) holds a lock with `exec 9>>FILE; flock 9`. NetBSD's sh closes such a descriptor in the programs it runs, so its flock takes no lock.

- lib-bko_holt load::commands::tests::cmd::two_commands_under_a_hostid_take_turns

## openbsd-tools: openbsd

On OpenBSD a directory moved into another one gets a new mtime (`mkinitrd_one_keeps_the_tree`, whose fake mount is an mv), and head has no `-c`, which `real_runner_runs_and_times_out` runs.

- lib-bko_holt scenarios::pclinuxos::mkinitrd_one_keeps_the_tree
- lib-bko_holt sys::tests::real_runner_runs_and_times_out

## simulated: freebsd netbsd openbsd dragonfly illumos

Not seen on these systems yet. These are newer than the runs above, and failed on 2026-12-29 (3efd227b4) in the Linux build that takes itself for FreeBSD, with the message of `run-dir` (`load::inbackup`'s) or of `disks` (the others). After the first run on a system, look at what they said there and move them to those groups.

- lib-bko_holt load::exec::tests::a_failed_copy_without_a_mount_at_the_target_is_not_the_disks
- lib-bko_holt load::exec::tests::a_target_gone_in_the_middle_of_the_copy_is_named
- lib-bko_holt load::exec::tests::a_text_mode_run_holds_the_lock_too
- lib-bko_holt load::exec::tests::no_copy_into_an_unmounted_tree
- lib-bko_holt load::inbackup::tests::a_backup_with_the_system_at_its_top_is_no_problem
- lib-bko_holt load::plan::tests::a_geli_provider_still_attached_is_loads_own_or_not
- lib-bko_holt load::plan::tests::the_sources_own_disk_beside_the_target_is_warned_of
- lib-bko_holt load::status::tests::an_opened_restore_without_a_record_of_its_copy_is_copied_again
- lib-bko_holt load::status::tests::close_wants_nothing_of_another_systems_beside_freebsd
- lib-bko_holt load::target::tests::a_smaller_target_is_told_what_can_be_done
