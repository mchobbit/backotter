# Failures of holt's tests accepted on the BSDs and illumos

E2's step 2 (holt-e2.sh; docs/design/img-speed.md §8.2) runs holt's tests in a guest of each of these systems, as root, built there and cross-built. The tests assume Linux in places, so some fail there whatever built them. `holt_e2.py tests` accepts a failure that this list names for the system, and no other: one that isn't here is step 2's FAIL, with the test's name and what it said. A listed test that passes, or is gone, is a note in step2.txt.

A group is a heading `## NAME: SYSTEM...` (freebsd, netbsd, openbsd, dragonfly, illumos), the reason, then a line `- BINARY TEST` for each test; holt_e2.py refuses a list that has another form. A group marked "(suspected defect)" shows a fault of bko-holt's on that system, not of the test's: step 2 counts its failures apart, and it goes when the fault is fixed.

The lines come from the runs ref-20261218-bsd5 (freebsd, netbsd and dragonfly: 152, 152 and 153 failures, holt at 07e9e26ed), ref-20261218-oi6 (openbsd: 152, 8c2f0dc9a) and ref-20261219-oi7 (illumos: 158, bded41f98), under the tests' names of 2026-12-23; `simulated` has those written since.

Bringing it up to date, when a run FAILs here or has notes:

1. For each DIFF line, find out why the test fails on that system: OUT/native/BINARY.log has what it said (OUT of a holt-ref.py run: ~/backotter-work/test2/holt-ref/NAME/e2/SYSTEM on the Mac). Never add a line without that.
2. Where bko-holt does something wrong there, fix it, or give the test a group of its own marked as a suspected defect. Where only the test assumes Linux, or runs a script that load runs on Linux alone, add its line to the group that has that cause, or to a new one.
3. For each note, take the line out, or give it the test's new name.
4. Judge the same results again, which needs no guest: `python3 -I testvm/holttest1d/holt_e2.py tests OUT/native OUT/cross SYSTEM`.

Most new failures are the `disks` group's, and show without a guest too: a Linux build of the tests that takes itself for FreeBSD (`other::Family::current` returns `Some(Self::FreeBsd)`, `load::RUN_DIR` is /var/run/bko-holt) fails them with the same messages. At 07e9e26ed, 131 of its 132 failures were freebsd's too, and 130 of them all five systems'.

## disks: freebsd netbsd openbsd dragonfly illumos

The test lays a Linux machine's disks out in a tree (/sys/block, /proc) and plans, restores or reports onto them. Off Linux, bko-holt looks for the rescue system's disks with that system's own tools (`other::load::scan`), which find none in the tree: "no whole disk vdb here", no target, and everything after that differs. The recorded plans (`golden_*`, `corpus_plan_documents`) are a Linux rescue system's.

- lib-bko_holt bugreport::tests::bundle_from_a_failed_run
- lib-bko_holt bugreport::tests::rescue_attachments_and_stripped_strings
- lib-bko_holt bugreport::tests::status_of_disks_matched_by_serial
- lib-bko_holt load::exec::tests::a_commit_run_reports_each_step
- lib-bko_holt load::exec::tests::a_commit_run_runs_the_archiver_as_planned
- lib-bko_holt load::exec::tests::a_dry_run_runs_the_archiver_dry
- lib-bko_holt load::exec::tests::a_dry_run_ticks_through_every_stage
- lib-bko_holt load::exec::tests::a_failed_copy_leaves_no_complete_mark
- lib-bko_holt load::exec::tests::a_failure_and_problems_end_the_stream
- lib-bko_holt load::exec::tests::a_restore_whose_writes_failed_fails_there
- lib-bko_holt load::exec::tests::a_stop_by_sighup_names_it
- lib-bko_holt load::exec::tests::a_stop_ends_between_commands
- lib-bko_holt load::exec::tests::one_load_at_a_time
- lib-bko_holt load::exec::tests::the_boot_stage_wipes_the_keys_after_its_key_steps
- lib-bko_holt load::exec::tests::the_complete_mark_comes_last
- lib-bko_holt load::exec::tests::the_partition_stage_clears_the_copy_marks
- lib-bko_holt load::exec::tests::through_runs_the_partition_stage_on_a_table_load_did_not_write
- lib-bko_holt load::exec::tests::through_skips_restore_by_its_mark_under_json
- lib-bko_holt load::exec::tests::through_wipes_a_disk_with_no_table_load_did_not_wipe
- lib-bko_holt load::exec::tests::warnings_come_before_cmd_done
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
- lib-bko_holt load::keptwipe::tests::a_restore_by_hand_is_not_cleared
- lib-bko_holt load::keptwipe::tests::json_refuses_once
- lib-bko_holt load::keptwipe::tests::no_record_of_the_erase
- lib-bko_holt load::keptwipe::tests::without_a_kept_header_as_before
- lib-bko_holt load::plan::tests::a_filesystem_bigger_than_its_partition_is_refused
- lib-bko_holt load::plan::tests::clean_plan
- lib-bko_holt load::plan::tests::duplicate_name_note_in_the_plan
- lib-bko_holt load::plan::tests::fit_largest_plans_a_smaller_target
- lib-bko_holt load::plan::tests::problems_carry_their_codes
- lib-bko_holt load::plan::tests::problems_give_exit_4
- lib-bko_holt load::status::tests::a_fitted_table_needs_the_same_flag_again
- lib-bko_holt load::status::tests::a_grown_table_is_cleared_by_erase
- lib-bko_holt load::status::tests::a_reboot_goes_on_by_opening
- lib-bko_holt load::status::tests::a_reboot_with_a_luks_container
- lib-bko_holt load::status::tests::a_restored_log_does_not_mean_the_boot_stage_ran
- lib-bko_holt load::status::tests::a_stopped_copy_goes_on
- lib-bko_holt load::status::tests::a_table_no_fit_wrote_keeps_its_row
- lib-bko_holt load::status::tests::a_zfs_encryption_roots_temporary_key
- lib-bko_holt load::status::tests::blank_disk_means_partition_next
- lib-bko_holt load::status::tests::fill_and_fill_lv_are_told_apart
- lib-bko_holt load::status::tests::fill_lv_inside_closed_luks_waits_for_open
- lib-bko_holt load::status::tests::go_on_in_the_same_session_reads_the_marks
- lib-bko_holt load::status::tests::remake_after_restore
- lib-bko_holt load::status::tests::status_document
- lib-bko_holt load::status::tests::temporary_keys
- lib-bko_holt load::status::tests::the_copy_marks
- lib-bko_holt load::status::tests::the_open_gate
- lib-bko_holt load::target::tests::a_4kn_source_onto_a_4kn_target_is_accepted
- lib-bko_holt load::target::tests::a_disk_with_no_table_named_with_erase_is_wiped_until_recorded
- lib-bko_holt load::target::tests::a_held_target_is_let_go_of_with_erase_only
- lib-bko_holt load::target::tests::a_resume_over_disks_with_and_without_a_table_agrees
- lib-bko_holt load::target::tests::a_same_named_pool_off_the_targets_is_renamed
- lib-bko_holt load::target::tests::a_same_named_volume_group_elsewhere_is_refused
- lib-bko_holt load::target::tests::a_zvol_is_its_pools
- lib-bko_holt load::target::tests::bystanders_are_never_targets
- lib-bko_holt load::target::tests::disk_choice_resolves_every_form
- lib-bko_holt load::target::tests::fit_largest_takes_a_smaller_target
- lib-bko_holt load::target::tests::held_targets_carry_their_codes
- lib-bko_holt load::target::tests::maps_by_flag_and_checks
- lib-bko_holt load::target::tests::problems_carry_their_codes
- lib-bko_holt load::target::tests::refusals
- lib-bko_holt load::target::tests::the_record_names_the_scans_serial_off_linux
- lib-bko_holt load::target::tests::the_sources_own_disk_is_let_go_of_too
- lib-bko_holt load::target::tests::the_sources_own_table_as_found_is_wiped_with_erase
- lib-bko_holt load::target::tests::what_a_bystander_would_be_touched_by
- lib-bko_holt load::tests::lilo_passwords_are_never_shown
- lib-bko_holt redact::tests::forms::duplicate_name_note_passes_report_bugs_proof
- lib-bko_holt report::tests::only_disk_leaves_out_other_disks_and_their_partitions
- lib-bko_holt scenarios::bystanders::a_bystander_is_never_named
- lib-bko_holt scenarios::bystanders::status_and_report_bug_name_them
- lib-bko_holt scenarios::pclinuxos::pclinuxos_bios_xfs_metadir_on_an_older_rescue_kernel
- lib-bko_holt scenarios::rawvol::a_failed_assemble_says_how_to_start_again
- lib-bko_holt scenarios::rawvol::an_accepted_thin_snapshot_is_assembles
- lib-bko_holt scenarios::rawvol::thin_snapshots_are_the_restore_stages
- lib-bko_holt scenarios::steamos::steamos_leave_out_disk
- lib-bko_holt scenarios::zimaos::zimaos_fit_changes_p8_only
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
- test-plan_json corpus_plan_documents

## run-dir: freebsd netbsd openbsd dragonfly illumos

The test names /run/bko-holt, where bko-holt keeps its files on Linux, in a command it expects or in its tree. Elsewhere that is /var/run/bko-holt (`load::RUN_DIR`).

- lib-bko_holt load::commands::tests::keystore_only_where_the_backup_leaves_it_out
- lib-bko_holt load::commands::tests::mount_restore_boot_close
- lib-bko_holt load::unlisted::tests::a_snapshot_by_hand_stays_a_shared_snapshot
- lib-bko_holt load::unlisted::tests::mounted_twice_is_restored_once
- lib-bko_holt scenarios::rawvol::raw_images_in_the_plan
- lib-bko_holt scenarios::vanilla::vanilla_sysroot_untouched

## mounts: freebsd netbsd openbsd dragonfly illumos

The test says what is mounted, or that there are no EFI variables, in a tree's /proc/self/mountinfo, which bko-holt reads on Linux alone.

- lib-bko_holt load::exec::tests::failure_codes
- lib-bko_holt load::ostree::tests::restored_shows_by_the_repository

## mounts-bsd: freebsd netbsd openbsd dragonfly

As `mounts`, with an illumos /etc/mnttab in the tree too, which is read on illumos.

- lib-bko_holt scenarios::openindiana::openindiana_boot_stage_stopped_after_its_unmounts

## dump: freebsd netbsd openbsd dragonfly illumos

The test dumps a Linux system laid out in a tree with the whole of `dump` or `report-bug`. Off Linux those report the running system's own kind (`other::dump`), and the ZFS boot environments of ZFSBootMenu and TrueNAS are read on Linux alone (`zfs_be::dump_sources`).

- lib-bko_holt scenarios::solus::solus_unmounted_esp_refuses
- lib-bko_holt scenarios::tinyhat::tinyhat_live_refusals
- lib-bko_holt scenarios::tinyhat::tinyhat_sysroot_untouched
- lib-bko_holt scenarios::tinyhat::tinyhat_without_its_os_release_is_refused
- lib-bko_holt scenarios::truenas::truenas_bootfs_and_targets
- lib-bko_holt scenarios::truenas::truenas_guest
- lib-bko_holt scenarios::truenas::truenas_mirror_guest
- lib-bko_holt scenarios::truenas::truenas_refusals
- lib-bko_holt scenarios::ubuntu_core::snapcore_refusals
- lib-bko_holt scenarios::zfsbootmenu::zfsbootmenu_encrypted
- lib-bko_holt scenarios::zfsbootmenu::zfsbootmenu_guest
- lib-bko_holt scenarios::zimaos::zimaos_live
- test-cli sysroot_dump_is_json
- test-cli sysroot_dump_keyboard_and_time

## inode-flags: freebsd netbsd openbsd dragonfly illumos

EasyOS is backed up only when its inode flags could be read (fscrypt), and they are read on Linux alone.

- lib-bko_holt scenarios::easyos::easyos_live
- lib-bko_holt scenarios::easyos::easyos_live_fscrypt_anywhere
- lib-bko_holt scenarios::easyos::easyos_live_refusals
- lib-bko_holt scenarios::easyos::easyos_load_from_offline_dump
- lib-bko_holt scenarios::easyos::easyos_load_plan
- lib-bko_holt scenarios::easyos::easyos_lost_found_kept_where_the_source_had_one
- lib-bko_holt scenarios::easyos::easyos_offline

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
- lib-bko_holt load::unflag::tests::clears_only_what_has_them

## errno-text: illumos

The test has EPERM's text as Linux's ("Operation not permitted"); illumos's is "Not owner".

- lib-bko_holt load::unflag::tests::a_failure_is_reported_and_the_rest_done

## linux-tools: freebsd netbsd openbsd dragonfly

The test runs a script that load runs on Linux alone, or has bash read a command back: GNU `stat -c` (the initramfs scripts) and bash aren't there.

- lib-bko_holt load::commands::tests::dracut_one_image_keeps_crypttab_mode_and_owner
- lib-bko_holt load::commands::tests::dracut_one_image_keeps_mode_and_owner
- lib-bko_holt load::commands::tests::shell_heredoc_and_hostile_targets_are_quoted
- lib-bko_holt load::ugrd::tests::ugrd_one_image_keeps_mode_and_the_old_image_on_failure
- lib-bko_holt scenarios::slackware::slackware_current_thinkpad

## dd: netbsd dragonfly illumos

load's script round GRUB on a NILFS2 disk (Linux alone) uses GNU dd's `status=none` and `conv=fsync`.

- lib-bko_holt load::commands::tests::grub_bios_nilfs2_clears_again_when_nilfs2_writes_it_back
- lib-bko_holt load::commands::tests::grub_bios_nilfs2_hides_the_superblock_while_grub_runs

## touch: freebsd openbsd dragonfly illumos

The test sets a time with `touch -d` in a form that GNU's touch takes.

- lib-bko_holt load::commands::tests::kaos_dracut_remakes_both_images

## sh-interrupt: freebsd dragonfly illumos

The test stops an archiver run by `sh -c 'ARCHIVER; echo after'`. Their sh goes on after a child that took the SIGINT and exited 130, where bash, dash and the others' stop too. The stop is sent and reported all the same, and only a Linux btrfs plan runs the archiver below a shell.

- lib-bko_holt load::exec::tests::a_stop_interrupts_the_archiver

## vanished: freebsd illumos

The walk of an overlay's upper directory (Linux alone) while its files go: reading a removed directory is an error on FreeBSD, and illumos lists a name replaced meanwhile twice.

- lib-bko_holt ovlorigin::tests::walk_skips_what_vanished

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

## read-directory: netbsd (suspected defect)

read(2) of a directory works on NetBSD. `recovery::random_bytes` refuses a plain file in the random device's place, but not a directory, whose bytes it then takes for random ones (on the other systems the read fails). It should refuse all but a character device.

- lib-bko_holt recovery::tests::random_source_refusals

## read-directory-text: netbsd

The same read(2): deepin's writable.json, a directory here, is refused as "isn't JSON", where the test has "can't be read".

- lib-bko_holt scenarios::deepin::deepin_dump_refuses_unfinished_changes

## sh-fd: netbsd

load's hostid script (Linux's /sys/module/spl alone) holds a lock with `exec 9>>FILE; flock 9`. NetBSD's sh closes such a descriptor in the programs it runs, so its flock takes no lock.

- lib-bko_holt load::commands::tests::hostid_script_run_puts_the_value_back

## openbsd-tools: openbsd

On OpenBSD a directory moved into another one gets a new mtime (`mkinitrd_one_keeps_the_tree`, whose fake mount is an mv), and head has no `-c`, which `real_runner_runs_and_times_out` runs.

- lib-bko_holt scenarios::pclinuxos::mkinitrd_one_keeps_the_tree
- lib-bko_holt sys::tests::real_runner_runs_and_times_out

## simulated: freebsd netbsd openbsd dragonfly illumos

Not seen on these systems yet. These are newer than the runs above, and failed on 2026-12-23 in the Linux build that takes itself for FreeBSD, with the message of `mounts` (`r2bugreport_3_mount_option_secrets_reach_no_report`), of `run-dir` (the two of `scenarios::linuxlite`) or of `disks` (the others). After the first run on a system, look at what they said there and move them to those groups.

- lib-bko_holt bugreport::tests::r2bugreport_3_mount_option_secrets_reach_no_report
- lib-bko_holt load::exec::tests::a_commit_with_a_sysroot_runs_nothing
- lib-bko_holt load::exec::tests::a_format_stage_run_again_takes_off_what_it_left_mounted
- lib-bko_holt load::exec::tests::a_partition_stage_run_again_needs_no_erase_for_its_own_table
- lib-bko_holt load::exec::tests::a_stage_left_partly_done_fails
- lib-bko_holt load::exec::tests::a_stop_in_zfs_assemble_has_a_way_out_without_a_reboot
- lib-bko_holt load::exec::tests::a_text_resume_after_a_reboot_needs_no_erase
- lib-bko_holt load::exec::tests::a_text_resume_onto_another_disk_than_the_records_is_refused
- lib-bko_holt load::exec::tests::a_text_resume_with_no_map_beside_an_earlier_restores_disk_is_refused
- lib-bko_holt load::exec::tests::an_imported_pool_leaves_close_not_done
- lib-bko_holt load::exec::tests::another_disks_tree_over_the_targets_is_not_theirs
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
- lib-bko_holt load::exec::tests::audit_rewrite6_a_failed_boot_rerun_is_not_left_done
- lib-bko_holt load::exec::tests::close_after_a_made_restore_still_fails_on_what_isnt_there
- lib-bko_holt load::exec::tests::close_checks_the_file_systems_before_it_unmounts
- lib-bko_holt load::exec::tests::haiku_stops_after_partition_for_a_restart
- lib-bko_holt load::exec::tests::only_partition_onto_the_own_disk_without_erase_is_refused_in_text_mode
- lib-bko_holt load::exec::tests::p8_a_serialless_tableless_disk_swapped_in_after_the_partition_stage_is_not_wiped_without_erase
- lib-bko_holt load::exec::tests::restore_forgets_the_boot_stages_kept_copies
- lib-bko_holt load::exec::tests::the_partition_stage_records_every_disk_or_none
- lib-bko_holt load::exec::tests::through_close_onto_the_own_disk_without_erase_says_nothing_was_restored
- lib-bko_holt load::exec::tests::through_does_not_wipe_a_changed_disk_without_erase
- lib-bko_holt load::exec::tests::through_redoes_what_a_stage_does_after_its_structure
- lib-bko_holt load::exec::tests::through_runs_a_failed_format_stage_again
- lib-bko_holt load::plan::tests::a_bystander_the_stages_would_touch_stops_the_plan
- lib-bko_holt load::status::tests::an_lv_of_another_size_is_not_assembled
- lib-bko_holt load::status::tests::another_backups_complete_mark_is_not_this_ones
- lib-bko_holt load::status::tests::another_disks_tree_is_not_the_targets_mounted
- lib-bko_holt load::status::tests::audit_la1_a_closed_tree_after_an_unfinished_restore_is_not_all_done
- lib-bko_holt load::status::tests::audit_la1_a_failed_boot_stage_leaves_its_start_mark_for_this_layout
- lib-bko_holt load::status::tests::audit_p2_text_next_opens_a_closed_tree_first
- lib-bko_holt load::status::tests::audit_p3_next_after_an_ended_assemble_and_close_is_partition
- lib-bko_holt load::status::tests::close_wants_no_superblock_on_a_faulty_md_member
- lib-bko_holt load::status::tests::close_wants_no_uuid_on_a_partition_format_leaves_empty
- lib-bko_holt load::status::tests::ntfs_found_on_a_target_not_partitioned_is_mounted
- lib-bko_holt load::status::tests::open_adopts_no_record_for_the_sources_own_disk
- lib-bko_holt load::target::tests::a_fit_of_one_disk_does_not_excuse_anothers_small_target
- lib-bko_holt load::target::tests::a_left_out_disk_is_known_by_identity_table_or_filesystem
- lib-bko_holt load::target::tests::a_left_out_pool_is_found_after_other_filesystems
- lib-bko_holt load::target::tests::a_mount_beside_the_target_dir_is_not_loads_own
- lib-bko_holt load::target::tests::a_netbsd_record_keeps_the_kernels_size_over_a_rewritten_label
- lib-bko_holt load::target::tests::a_record_of_other_partitions_is_not_this_tables
- lib-bko_holt load::target::tests::a_same_named_pool_not_under_the_target_dir_holds_its_disk
- lib-bko_holt load::target::tests::a_volume_group_only_partly_on_the_targets_is_refused
- lib-bko_holt load::target::tests::a_zero_mbr_signature_does_not_make_a_disk_ours
- lib-bko_holt load::target::tests::an_empty_device_number_holds_nothing
- lib-bko_holt load::target::tests::another_disks_tree_a_zfs_one_or_one_over_a_place
- lib-bko_holt load::target::tests::erase_by_a_link_is_the_disk_it_resolves_to
- lib-bko_holt load::target::tests::erase_takes_the_by_id_link_map_takes
- lib-bko_holt load::target::tests::erasing_one_target_keeps_the_fitted_check_on_the_others
- lib-bko_holt load::target::tests::haiku_a_table_this_session_wrote_is_ours_by_its_record
- lib-bko_holt load::target::tests::loads_own_pool_on_a_target_named_with_erase_is_ours_busy
- lib-bko_holt load::target::tests::one_of_the_layouts_uuids_beside_other_data_is_not_ours
- lib-bko_holt load::target::tests::root_stacked_on_the_sources_own_disk_is_never_a_target
- lib-bko_holt load::target::tests::swap_on_a_target_partition_is_refused_even_with_erase
- lib-bko_holt scenarios::linuxlite::linuxlite_key_file_record_checked
- lib-bko_holt scenarios::linuxlite::linuxlite_key_file_slot_luks2_cost
- lib-bko_holt scenarios::mdwhole::a_restored_member_with_its_superblock_at_the_end_is_known
- lib-bko_holt scenarios::mdwhole::erase_is_never_said_of_what_this_restore_wrote
- lib-bko_holt scenarios::unbacked::r2stacks_3_the_only_copy_of_an_unmounted_filesystem_is_not_erased
- lib-bko_holt scenarios::zfs_root::a14_in_place_a_stale_same_named_pool_is_not_erased_unasked
- lib-bko_holt scenarios::zfs_root::p5_in_place_a_stale_pool_on_luks_or_md_is_not_erased_unasked
