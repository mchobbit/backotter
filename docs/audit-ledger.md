# Audit ledger: tests for findings not yet fixed

The 2026-12-14 restore-fidelity audit left audit tests that fail because the finding they test is not fixed. Each is marked `#[ignore = "FINDING-ID: reason"]`, so a new failure in the suite stands out. They are listed, not hidden: `cargo test -- --ignored` runs them (all still fail), and `cargo test -- --ignored --list` names them. When a finding is fixed, remove its `#[ignore]` and its row here. Finding ids refer to the audit's lists (`open-findings-A.md`, `open-findings-B.md`, `FIXES.md`, kept with the audit notes), cluster ids B1 to B28 and list A item numbers (A10, A18) likewise.

Status: **open** = fixable on Linux, needs the owner's approval and a comparison run unless the 'unblocks' column says a note only; **held** = deferred by the owner (B5, waiting for a BIOS PC; crypto-3's rest, kept as it is); **needs-owner** = waits on a policy decision; **needs-BSD** = BSD, illumos or Haiku, checked from code only, needs such a host or guest.

Totals: 51 ignored audit tests. By status: held 4, needs-BSD 15, needs-owner 0, open 32. Batches 1 to 7 fixed eight more (immutable-1, r2bugreport-4, r2fields-7, records-1, zfs-1, open-5, records-7 twice): their rows are gone. Twelve rows are fixed on main and no longer ignored (other-1, r2numbers-1, r2numbers-4, cmds-4, fit-1, cmds-5, cmds-8; and, from audit-20261214-r11-zfsds, cmds-6, zfs-4, r2names-2, zfs-2, cmds2-6). crypto-3's GRUB half is fixed too (audit-20261214-r10-kdf): its test passes, no longer ignored, and its row is now the held rest's. The tree's 17 other ignored tests are not audit findings: 7 need root (in the lib and `root_stack`), 3 need a real image, 2 run by hand (`corpus_build`, d9's record), 5 are OtterGrind2's (`og2 ...`).

| id | test | severity | cluster | status | what unblocks it |
|---|---|---|---|---|---|
| immutable-2 | `scenarios::vanilla_future_root_mounted_elsewhere` | data-loss | B3 | open | approval; Vanilla guest |
| niche-1 | `scenarios::tinyhat::audit_niche1_fourth_partition_is_not_made_again_empty` | data-loss | B3 | open | approval; Tiny Hat guest |
| cmds2-2 | `load::commands::tests::an_own_key_signed_loader_is_not_replaced_by_an_unsigned_one` | unbootable | B12 | open | approval; OVMF VM with custom keys |
| crypto-3 (rest) | `load::commands::tests::a_typed_passphrase_doesnt_take_a_cheap_first_keyslots_cost` | fidelity | B9 | held | the GRUB half is fixed; the owner kept the first untokened keyslot's cost for containers GRUB doesn't read (rank 10, 2026-12-21) |
| cmds-4 | `realtools::load_recreates_a_hybrid_mbr` | unbootable | B5 | fixed on main | a170f8a5, review fixes 4c60ce2a; passes, no longer ignored; fsmeta/judge comparison 2026-12-19 (Notes); the B5 BIOS-PC run must still prove it (Notes) |
| fit-1 | `realtools::partition_stage_keeps_a_hybrid_mbr` | unbootable | B5 | fixed on main | a170f8a5, review fixes 4c60ce2a (`--fit-largest`); passes, no longer ignored; the B5 BIOS-PC run must still prove it (Notes) |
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
| r2fields-8 | `load::commands::tests::audit_r2fields8_grub_in_a_partition_boots_again` | unbootable | B5 | held | waits with B5 for a BIOS PC; b5warn adds a plan note |
| r2numbers-1 | `load::writetable::tests::audit_r2numbers1_an_imaged_esp_goes_back_whole_onto_a_used_disk` | unbootable | A18 | fixed on main | passes on main; no longer ignored |
| r2numbers-3 | `other::load::tests::audit_r2numbers3_a_netbsd_disk_over_2_tib_keeps_its_size` | unbootable | A18 | needs-BSD | a BSD host or guest |
| r2numbers-4 | `load::writetable::tests::audit_r2numbers4_a_4kn_esp_image_is_written_in_whole_sectors` | unbootable | A18 | fixed on main | passes on main; no longer ignored |
| cmds-6 | `load::commands::tests::a_sparse_zvol_is_made_sparse` | fidelity | B22 | fixed on main | d50d60d3 (audit-20261214-r11-zfsds); passes, no longer ignored; `-s` when the dump lists no refreservation for the zvol; no VM comparison yet |
| cmds-7 | `load::commands::tests::btrfs_ids_after_a_long_gap_are_kept_or_said_not_to_be` | fidelity | B13 | open | approval; VM |
| cmds2-3 | `load::commands::tests::a_disk_that_boots_by_bios_too_gets_its_bios_boot_code_back` | fidelity | B5 | held | owner dropped the real fix 2026-12-19; waits for a BIOS PC (see FIXES.md, B5 decision) |
| cmds2-4 | `load::commands::tests::an_os_prober_entry_is_kept_or_its_loss_is_said` | fidelity | B18 | open | a plan note now (no approval); keeping it needs approval |
| crypto-4 | `scenarios::a_key_file_systemd_finds_by_name_is_not_left_without_its_keyslot_silently` | fidelity | B19 | open | a plan note now (no approval); a keyslot add needs approval and a VM |
| cmds-5 | `realtools::load_keeps_an_ext4s_uninit_bg` | fidelity | B16 | fixed on main | 18284719 (approved 2026-12-19); passes, no longer ignored; fsmeta/judge comparison 2026-12-19 (Notes) |
| cmds-8 | `realtools::load_keeps_an_ext4s_errors_behaviour` | fidelity | B16 | fixed on main | 18284719, review fix cd8763ec (a panic ext is mounted errors=remount-ro for the restore; its superblock keeps panic); passes, no longer ignored; fsmeta/judge comparison 2026-12-19 (Notes) |
| fit-2 | `load::fit::tests::a_filesystem_that_filled_its_device_to_whole_blocks_grows` | fidelity | B23 | open | approval; fsmeta |
| mut-2 | `load::commands::tests::btrfs_devids_that_do_not_follow_the_node_names_are_kept` | fidelity | B13 | open | approval; VM with a two-device btrfs (a one-line key fix) |
| niche-3 | `scenarios::tinyhat::audit_niche3_esp_keeps_the_tz_of_the_mount_it_was_read_through` | fidelity | B26 | open | approval; fsmeta; Tiny Hat guest |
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
| r2names-2 | `report::zfs::tests::audit_r2names2_property_values_with_newline_or_tab_are_recorded_whole` | fidelity | B21 | fixed on main | d50d60d3 (audit-20261214-r11-zfsds); passes, no longer ignored; `parse_zfs_get` joins a value's lines and fields up to its source; known limit (owner, 2026-12-23): a value whose first line ends in a tab then `local` or `received` (`p<TAB>local<NL>q`) is still cut after that line, unwarned, since `-H` text can't tell it from a whole record; no VM comparison yet |
| r2numbers-2 | `load::commands::tests::audit_r2numbers2_an_ashift_9_pool_is_made_ashift_9_again` | fidelity | B22 | open | approval; ZFS VM |
| records-3 | `scenarios::records::records_3_md_identity_without_udev` | fidelity | B15 | open | approval; md VM |
| records-4 | `scenarios::records::records_4_subvolume_with_a_space_is_a_backup_source` | fidelity | A10 | open | approval; btrfs VM |
| records-5 | `scenarios::records::records_5_unmounted_btrfs_raid1_profiles` | fidelity | B13 | open | approval; VM with a two-device btrfs |
| records-6 | `scenarios::records::records_6_subvolume_names_keep_their_white_space` | fidelity | B13 | open | approval; btrfs VM |
| zfs-2 | `load::commands::tests::audit_zfs2_a_clone_of_an_encrypted_dataset` | fidelity | B8 | fixed on main | d50d60d3 (audit-20261214-r11-zfsds); passes, no longer ignored; refused at plan (owner's choice, no way past); a real clone not made; no VM comparison yet |
| zfs-4 | `load::commands::tests::audit_zfs4_a_sparse_zvol_stays_sparse` | fidelity | B22 | fixed on main | d50d60d3 (audit-20261214-r11-zfsds); passes, no longer ignored; `-s` when the dump lists no refreservation for the zvol; no VM comparison yet |
| cmds2-6 | `load::commands::tests::a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid` | minor | B-housekeeping | fixed on main | d50d60d3 (audit-20261214-r11-zfsds); passes, no longer ignored; a plan note (owner's choice); writes nothing new; no VM comparison yet |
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

- `cmds2-6`'s test (`a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid`) tests a finding judged intended. The owner chose the plan note: a disk whose MBR held GRUB but which debconf's grub-pc/install_devices leaves out gets a note that it gets no boot code (audit-20261214-r11-zfsds); nothing new is written.
- The four realtools tests (`cmds-4`, `cmds-5`, `cmds-8`, `fit-1`) were first listed here as failing on base and left unmarked; they are audit tests (361f2f26, e3b0c30b), ignored like the rest on 2026-12-19 (a868e7ae, after HoltTest2's gate:holt failed on them on cinqcent). The user then asked for the fixes ("Fix them and test", 2026-12-19): 18284719 and cd8763ec (cmds-5, cmds-8), a170f8a5 and 4c60ce2a (cmds-4, fit-1). All four pass and are no longer ignored. They need the real tools (mke2fs, tune2fs, sfdisk, sgdisk) and fail where those are missing (`need()`), unless `BKO_HOLT_ALLOW_MISSING_TOOLS=1`: run them on a Linux host (`testvm/holt-warm`), not with the Mac's cargo.
- Checks of those four fixes, 2026-12-19, on chopin at 4c60ce2a (holt-warm): the whole suite passed (lib 2199 passed, 0 failed, 73 ignored; realtools 24 of 24; every other test target passed). The fsmeta/judge comparison was a backup and restore, through the HoltTest rescuer (BIOS), of a 3 GiB disk made on loop devices. The disk was GPT with a hybrid MBR (`sgdisk -h 1`, the 0x07 entry active, a gdisk-style short 0xEE entry in slot 1), a BIOS boot partition with GRUB installed, and a Debian 13 ext4 root with `uninit_bg` (no `metadata_csum`) and `tune2fs -e remount-ro` (fstab `defaults`). The steps: rustic-bko backup, `bko-holt dump` chrooted in the source, and `load` partition to close onto a second disk, boot stage included. With a868e7ae's bko-holt, judge.py found 19 differences: the hybrid MBR was lost (the 0x07 entry gone, the 0xEE entry stretched to the whole disk, `hybrid` false), `uninit_bg` was dropped, and the errors behaviour came back as continue. With 4c60ce2a's, it found 0 differences of 421 fields (14 ignored by its rules). The MBR's bytes 446..510 matched the source byte for byte after the boot stage, CHS included, and dumpe2fs matched (features, errors behaviour, inode and block counts, reserved GDT blocks). `fsmeta.py` and `judge.py fs` found 0 differences with both binaries, apart from the boot stage's own 344.
- What B5's BIOS-PC hardware run must still prove for the hybrid MBR (cmds-4, fit-1). (1) A BIOS machine that reads only the MBR boots through the restored entries, and its firmware honours the active flag (BIOS-booted Windows on GPT, Boot Camp style, or a picky boot ROM). (2) On a real disk, sector 0's bytes 446..510 still equal the source's after the whole load: shown in QEMU above, not yet on hardware. (3) The kernel and udev see the GPT, not the hybrid MBR, once the dd has gone through the page cache: `lsblk` and `/dev/disk/by-partuuid`. (4) On a bigger target, the firmware and gdisk/sgdisk's verify accept the stretched 0xEE entry and its CHS end. (5) A `--fit-largest` restore of a hybrid MBR, which is tested only by unit tests so far. Still not written back: a hybrid MBR's extended and logical entries (a WARNING only; on write-table, the BSD and illumos path, without a load-time note), and a plain protective MBR's CHS bytes (sfdisk's). Nothing reads the 64 bytes back after the write.
- B5's other tests (`cmds2-3`, `r2fields-8`, `niche-2`) stay ignored on purpose: the owner decided on 2026-12-19 not to fix B5 beyond plan notes until a BIOS PC is available. `cmds-4` and `fit-1` were fixed later that day, at the owner's request (see above).
- B1, B2, B4, B6 and the A-list fixes have no ignored tests: their audit tests pass.

