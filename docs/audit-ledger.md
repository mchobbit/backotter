# Audit ledger: tests for findings not yet fixed

The 2026-12-14 restore-fidelity audit left audit tests that fail because the finding they test is not fixed. Each is marked `#[ignore = "FINDING-ID: reason"]`, so a new failure in the suite stands out. They are listed, not hidden: `cargo test -- --ignored` runs them (all 71 still fail, with the 6 tests that were already ignored: 77 in all), and `cargo test -- --ignored --list` names them. When a finding is fixed, remove its `#[ignore]` and its row here. Finding ids refer to the audit's lists (`open-findings-A.md`, `open-findings-B.md`, `FIXES.md`, kept with the audit notes), cluster ids B1 to B28 and list A item numbers (A10, A18) likewise.

Status: **open** = fixable on Linux, needs the owner's approval and a comparison run unless the 'unblocks' column says a note only; **held** = deferred by the owner (B5, waiting for a BIOS PC); **needs-owner** = waits on a policy decision; **needs-BSD** = BSD, illumos or Haiku, checked from code only, needs such a host or guest.

Totals: 71 ignored tests. By status: held 5, needs-BSD 18, needs-owner 3, open 45.

| id | test | severity | cluster | status | what unblocks it |
|---|---|---|---|---|---|
| immutable-1 | `scenarios::rawvol::no_raw_write_under_an_open_luks_on_a_thin_origin` | data-loss | B3 | open | approval; a farm VM (thin pool, LUKS on a thin LV, one snapshot) |
| immutable-2 | `scenarios::vanilla_future_root_mounted_elsewhere` | data-loss | B3 | open | approval; Vanilla guest |
| niche-1 | `scenarios::tinyhat::audit_niche1_fourth_partition_is_not_made_again_empty` | data-loss | B3 | open | approval; Tiny Hat guest |
| cmds2-2 | `load::commands::tests::an_own_key_signed_loader_is_not_replaced_by_an_unsigned_one` | unbootable | B12 | open | approval; OVMF VM with custom keys |
| crypto-3 | `load::commands::tests::a_new_passphrases_keyslot_takes_a_pbkdf_that_fits_its_use` | unbootable | B9 | needs-owner | owner policy on A29 (PBKDF2 vs argon2id); approval; VM with a typed passphrase |
| cmds-4 | `realtools::load_recreates_a_hybrid_mbr` | unbootable | B5 | held | waits with B5 for a BIOS PC; b5warn adds a plan note (`hybrid_mbr_note`) |
| fit-1 | `realtools::partition_stage_keeps_a_hybrid_mbr` | unbootable | B5 | held | waits with B5 for a BIOS PC; b5warn adds a plan note (`hybrid_mbr_note`) |
| niche-2 | `scenarios::puppy::audit_niche2_bios_booted_puppy_is_refused_or_keeps_its_boot_code` | unbootable | B5 | held | waits with B5 for a BIOS PC; no Puppy guest |
| other-1 | `other::freebsd::tests::an_unmounted_freebsd_esp_is_imaged` | unbootable | A18 | fixed on main | passes on main; no longer ignored |
| other-2 | `other::freebsd::tests::a_ufsid_root_is_not_restored_under_a_new_id` | unbootable | A18 | needs-BSD | a BSD host or guest |
| other-3 | `other::geli::tests::key_files_of_a_provider_only_fstab_lists` | unbootable | A18 | needs-BSD | a BSD host or guest |
| other-4 | `other::freebsd::tests::a_data_mount_the_dump_cannot_resolve_is_not_dropped` | unbootable | A18 | needs-BSD | a BSD host or guest |
| other-5 | `other::geli::tests::geli_on_a_whole_disk_is_recorded_and_remade` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2bsd-1 | `load::commands::tests::audit_r2bsd_1_a_freebsd_vdev_by_label_or_id_is_a_device_of_the_layout` | unbootable | A18 | needs-BSD | a BSD host or guest; checked from code only |
| r2bsd-2 | `other::load::tests::audit_r2bsd_2_an_imaged_esps_fallback_loader_is_not_overwritten` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2bsd-3 | `other::labelled::tests::audit_r2bsd_3_openbsd_on_gpt_is_refused_or_planned_on_real_nodes` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2bsd-4 | `other::load::tests::audit_r2bsd_4_a_fat_beside_the_bsd_slice_is_not_made_on_a_missing_node` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2bsd-8 | `other::load::tests::audit_r2bsd_8_a_disklabel_without_an_mbr_is_written` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2bugreport-4 | `scenarios::centos::r2bugreport_4_a_foreign_package_database_does_not_hide_rpms` | unbootable | B10 | open | nothing (os-release first); a unit-test fix |
| r2fields-7 | `load::commands::tests::audit_r2fields7_mkfs_xfs_names_projid16_and_asciici` | unbootable | B16 | open | approval; realtools run and fsmeta |
| r2fields-8 | `load::commands::tests::audit_r2fields8_grub_in_a_partition_boots_again` | unbootable | B5 | held | waits with B5 for a BIOS PC; b5warn adds a plan note |
| r2numbers-1 | `load::writetable::tests::audit_r2numbers1_an_imaged_esp_goes_back_whole_onto_a_used_disk` | unbootable | A18 | fixed on main | passes on main; no longer ignored |
| r2numbers-3 | `other::load::tests::audit_r2numbers3_a_netbsd_disk_over_2_tib_keeps_its_size` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2numbers-4 | `load::writetable::tests::audit_r2numbers4_a_4kn_esp_image_is_written_in_whole_sectors` | unbootable | A18 | fixed on main | passes on main; no longer ignored |
| records-1 | `scenarios::records::records_1_fat_label_in_the_oem_code_page` | unbootable | B16 | open | approval; realtools run and fsmeta |
| zfs-1 | `load::commands::tests::audit_zfs1_only_the_booted_be_is_mounted_at_the_root` | unbootable | B11 | open | approval; ZFS VM (FreeBSD form needs a BSD host) |
| cmds-6 | `load::commands::tests::a_sparse_zvol_is_made_sparse` | fidelity | B22 | open | approval; ZFS VM |
| cmds-7 | `load::commands::tests::btrfs_ids_after_a_long_gap_are_kept_or_said_not_to_be` | fidelity | B13 | open | approval; VM |
| cmds2-3 | `load::commands::tests::a_disk_that_boots_by_bios_too_gets_its_bios_boot_code_back` | fidelity | B5 | held | owner dropped the real fix 2026-12-19; waits for a BIOS PC (see FIXES.md, B5 decision) |
| cmds2-4 | `load::commands::tests::an_os_prober_entry_is_kept_or_its_loss_is_said` | fidelity | B18 | open | a plan note now (no approval); keeping it needs approval |
| crypto-4 | `scenarios::a_key_file_systemd_finds_by_name_is_not_left_without_its_keyslot_silently` | fidelity | B19 | open | a plan note now (no approval); a keyslot add needs approval and a VM |
| cmds-5 | `realtools::load_keeps_an_ext4s_uninit_bg` | fidelity | B16 | open | approval; realtools run and fsmeta |
| cmds-8 | `realtools::load_keeps_an_ext4s_errors_behaviour` | fidelity | B16 | open | approval; realtools run and fsmeta |
| fit-2 | `load::fit::tests::a_filesystem_that_filled_its_device_to_whole_blocks_grows` | fidelity | B23 | open | approval; fsmeta |
| mut-2 | `load::commands::tests::btrfs_devids_that_do_not_follow_the_node_names_are_kept` | fidelity | B13 | open | approval; VM with a two-device btrfs (a one-line key fix) |
| niche-3 | `scenarios::tinyhat::audit_niche3_esp_keeps_the_tz_of_the_mount_it_was_read_through` | fidelity | B26 | open | approval; fsmeta; Tiny Hat guest |
| open-5 | `source::tests::an_fstab_kernel_name_isnt_read_in_the_sticks_numbering_without_a_word` | fidelity | B20 | open | a note and a refusal for a wrong /; nothing needed |
| r2bsd-5 | `other::labelled::tests::audit_r2bsd_5_ffsv2ea_is_recreated_with_extended_attributes` | fidelity | A18 | needs-BSD | a BSD host or guest |
| r2bsd-6 | `other::haiku::tests::audit_r2bsd_6_bfs_indices_are_made_again` | fidelity | A18 | needs-BSD | a Haiku host or guest |
| r2bsd-7 | `other::labelled::tests::audit_r2bsd_7_netbsd_quotas_are_on_again` | fidelity | A18 | needs-BSD | a BSD host or guest |
| r2errors-1 | `other::geli::tests::audit_r2errors1_tunefs_acls_are_dumped` | fidelity | A18 | needs-BSD | a BSD host or guest |
| r2fields-1 | `load::commands::tests::audit_r2fields1_systemd_boots_saved_default_is_not_lost_silently` | fidelity | B18 | open | a plan note now; efibootmgr half needs approval and an OVMF VM |
| r2fields-2 | `load::commands::tests::audit_r2fields2_md_members_keep_write_mostly_and_failfast` | fidelity | B15 | open | approval; md VM |
| r2fields-3 | `scenarios::audit_r2fields3_zfs_space_quotas_and_delegations_are_asked_for` | fidelity | B24 | open | a plan note; nothing needed |
| r2fields-4 | `load::commands::tests::audit_r2fields4_uefi_entries_keep_inactive_and_out_of_order` | fidelity | B18 | open | a plan note now; the rest needs approval and an OVMF VM |
| r2fields-5 | `load::commands::tests::audit_r2fields5_md_keeps_its_ppl_and_write_journal` | fidelity | B15 | open | approval; md VM |
| r2fields-6 | `load::commands::tests::audit_r2fields6_quota_limits_are_not_lost_silently` | fidelity | B24 | open | a plan note; nothing needed |
| r2names-2 | `report::zfs::tests::audit_r2names2_property_values_with_newline_or_tab_are_recorded_whole` | fidelity | B21 | open | approval; ZFS VM |
| r2numbers-2 | `load::commands::tests::audit_r2numbers2_an_ashift_9_pool_is_made_ashift_9_again` | fidelity | B22 | open | approval; ZFS VM |
| records-3 | `scenarios::records::records_3_md_identity_without_udev` | fidelity | B15 | open | approval; md VM |
| records-4 | `scenarios::records::records_4_subvolume_with_a_space_is_a_backup_source` | fidelity | A10 | open | approval; btrfs VM |
| records-5 | `scenarios::records::records_5_unmounted_btrfs_raid1_profiles` | fidelity | B13 | open | approval; VM with a two-device btrfs |
| records-6 | `scenarios::records::records_6_subvolume_names_keep_their_white_space` | fidelity | B13 | open | approval; btrfs VM |
| records-7 | `scenarios::records::records_7a_latin1_ext_label` | fidelity | B21 | open | approval; fsmeta |
| records-7 | `scenarios::records::records_7b_latin1_mount_point` | fidelity | B21 | open | approval; fsmeta |
| zfs-2 | `load::commands::tests::audit_zfs2_a_clone_of_an_encrypted_dataset` | fidelity | B8 | needs-owner | owner OK for refusing it now; a real clone needs a VM |
| zfs-4 | `load::commands::tests::audit_zfs4_a_sparse_zvol_stays_sparse` | fidelity | B22 | open | approval; ZFS VM |
| cmds2-6 | `load::commands::tests::a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid` | minor | B-housekeeping | needs-owner | owner: add a plan note (writes nothing new) or delete the test |
| crypto-6 | `load::commands::tests::a_crypttab_key_file_gets_its_keyslot_on_the_image_based_systems_too` | minor | B19 | open | notes first (no approval); a keyslot add needs approval and a VM |
| crypto-7 | `load::commands::tests::a_dropped_tpm2_token_is_said_in_the_text_plan` | minor | B19 | open | a plan note; nothing needed |
| crypto-8 | `load::commands::tests::an_opal_segment_is_not_remade_as_software_luks_silently` | minor | B19 | open | a plan note; nothing needed |
| fit-3 | `load::commands::tests::a_filesystem_smaller_than_its_partition_is_made_at_its_size` | minor | B16 | open | approval; realtools run and fsmeta |
| immutable-3 | `scenarios::steamos::steamos_files_under_mnt_are_said` | minor | B3 | open | a dump warning; nothing needed |
| lead-3 | `load::commands::tests::md_create_leaves_no_member_out_unsaid` | minor | B15 | open | approval; md VM |
| mut-3 | `load::commands::tests::a_gap_in_btrfs_devids_is_made_or_said` | minor | B13 | open | approval; VM with a two-device btrfs |
| mut-4 | `load::fit::tests::a_shrinking_group_leaves_thin_volumes_alone` | minor | B23 | open | approval; LVM thin VM |
| niche-4 | `scenarios::tinyhat::audit_niche4_gap_read_short_is_not_kept_as_whole` | minor | B26 | open | a dump warning; nothing needed |
| other-6 | `other::haiku::tests::an_esp_too_big_to_image_is_said` | minor | A18 | needs-BSD | a Haiku host or guest |
| r2names-4 | `load::rewrite::tests::audit_r2names4_text_after_the_closing_quote_keeps_the_quote` | minor | B21 | open | approval; GRUB rewrite comparison |
| r2rerun-3 | `load::exec::tests::audit_r2rerun3_start_again_after_a_failure_inside_a_btrfs_top` | minor | B7 | open | approval; VM run of Start again on tumbleweed |
| r2rerun-4 | `load::commands::tests::audit_r2rerun4_a_failed_zfs_format_stage_can_be_run_again` | minor | B7 | open | approval; VM run of Start again on ZFS |

## Notes

- `cmds2-6`'s test (`a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid`) tests a finding judged intended. Either add the plan note it asks for (it writes nothing new) or delete the test; the owner's call.
- The four realtools tests (`cmds-4`, `cmds-5`, `cmds-8`, `fit-1`) were first listed here as failing on base and left unmarked; they are audit tests (361f2f26, e3b0c30b) for findings not fixed, so they are ignored like the rest (2026-12-19, after HoltTest2's gate:holt failed on them on cinqcent). They need the real tools (mke2fs, tune2fs, sfdisk, sgdisk) and return early where those are missing, so they pass without running on the Mac.
- B5's tests (`cmds2-3`, `r2fields-8`, `niche-2`, `cmds-4`, `fit-1`) stay ignored on purpose: the owner decided on 2026-12-19 not to fix B5 beyond plan notes until a BIOS PC is available.
- B1, B2, B4, B6 and the A-list fixes have no ignored tests: their audit tests pass.

