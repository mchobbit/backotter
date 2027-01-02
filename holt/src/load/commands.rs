//! Every command each writing stage runs, worked out from the layout and
//! the disk mapping before anything is written.  `plan` prints them; the
//! writing stages will run exactly these.
//!
//! Identifiers are the source's (layload.md, "Identity"): partition table
//! and partition GUIDs, md, LUKS, LVM and filesystem UUIDs, labels, and the
//! ZFS pool GUID (vdev GUIDs can't be set).  Features are set on and off as
//! the source had them, never left to the defaults of the tools here.

use super::codes::{Note, Notes, Problem, ProblemCode, Problems};
use super::layout::Layout;
use super::target::Mapping;
use super::{Options, Stage};
use crate::json::Value;
use btrfsplan::NotMade;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

mod assemble;
mod atimes;
mod boot;
mod btrfs;
mod btrfsfacts;
mod btrfsplan;
mod close;
mod cmd;
mod datasets;
mod efidirs;
mod efientries;
mod efistart;
mod ext;
mod fat;
mod format;
mod gazelle;
mod grub;
mod initramfs;
mod keys;
mod keyslots;
mod lilo;
mod loaders;
mod luks;
mod lvmtext;
mod md;
mod mkfs;
mod mount;
mod names;
mod partition;
mod pool;
mod restore;
mod scripts;
mod sharing;
mod slackware;
#[cfg(test)]
pub(crate) mod tests;
mod vdevs;
mod vg;
mod xfs;
mod zero;

#[cfg(test)]
pub(crate) use atimes::{assert_atimes_by_bash, atimes_list};
pub(crate) use boot::{has_own_boot, log_copy, own_exe};
pub(crate) use btrfs::{btrfs_top, run_mounts};
pub(crate) use btrfsplan::nobara_job_path;
pub use cmd::Cmd;
pub(crate) use cmd::{
    HOSTID_MAY_LACK, OnMark, dq_escape, hostid_words, lv_flag_closer, lvm_argv,
    safe_target_subpath, under_hostid, unless_gone, zvol_link, zvol_of, zvol_wait,
};
pub(crate) use datasets::{KEYSTORE, zvols_of};
pub(crate) use efientries::efi_dedupe;
#[cfg(test)]
pub(crate) use efientries::{OptionalData, efi_optional_data};
pub use ext::mke2fs;
pub(crate) use ext::{
    EXT_SETTABLE, ext_cluster_ratio, ext_orphan_blocks, ext_superseded, new_ext_orphan_blocks,
    resize_for,
};
pub use fat::{mkfs_fat, mkfs_fat_on};
pub(crate) use format::MADE_BY_ASSEMBLE;
pub(super) use format::passed_over;
pub(crate) use keys::{
    HookKey, given_temp_key_removal, luks_key_test, luks_key_test_slot, restorable_key_file,
    temp_key_name,
};
#[cfg(test)]
pub(crate) use keys::{given_add_failed, temp_key_gone_text};
pub(crate) use keyslots::{
    WEAK_PASSPHRASE_ITERATIONS, kept_header_requirements, luks_passphrase_keyslot,
    luks2_keyslot_cost, other_keyslots,
};
#[cfg(test)]
pub(crate) use keyslots::{cipher_probes, non_aes_ciphers};
pub use lvmtext::{LvAttrs, Thin, ThinLv, ThinPool, thin_forest, thin_of, vg_metadata};
pub use md::md_layout_name;
pub(crate) use mkfs::{BTRFS_FEATURES, F2FS_MOST, F2FS_SETTABLE, bcachefs_version};
pub use mkfs::{
    grub_env_block, jfs_tune, jfs_version1, mkfs_bcachefs, mkfs_btrfs, mkfs_f2fs, mkfs_jfs,
    mkfs_nilfs2, mkswap, nilfs_tune,
};
pub(crate) use mount::mount_options;
pub(crate) use names::Names;
pub(super) use names::num;
pub use names::{part_node, part_path};
pub use partition::{
    gpt_attrs, gpt_name_set_late, pmbr_signature, sfdisk_late_names, sfdisk_script,
};
pub(crate) use partition::{gpt_entry_sectors, gpt_last_lba, sfdisk_last_usable};
pub(crate) use restore::echo_for;
pub(crate) use scripts::{
    DRACUT_BSDTAR_READ, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_TAB, GRUB_KEEP_FALLBACK,
    MOCACCINO_DRACUT,
};
#[cfg(test)]
pub(crate) use scripts::{
    DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR, DRACUT_EACH_KERNEL_TAB,
    DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB, GRUB_DEBIAN_STUB, KAOS_DRACUT,
    OPENMAMBA_DRACUT_EACH_KERNEL, OPENMAMBA_DRACUT_EACH_KERNEL_TAB, UPDATE_INITRAMFS_RESUME,
};
pub(crate) use vdevs::{
    GONE, LabelPool, aux_label, guid_text, imported_guid, label_pool, made_without, pool_devices,
    unimported_pools, unknown_vdevs, vanished, vdev_refusals,
};
pub use vdevs::{Taken, label_taken};
pub(crate) use vg::{lvm_size, no_autoactivation};
pub use xfs::{XFS_FS_MIN, XFS_LOG_MIN, XFS_TEST_ENV, mkfs_xfs};
pub(crate) use xfs::{xfs_ascii_ci, xfs_group_past_fs, xfs_log_room, xfs_one_group_left};
pub(super) use zero::lv_ends;
pub use zero::{ZERO_HEAD, ZERO_TAIL};
pub(crate) use zero::{zero, zero_disk, zero_parts};

/// One question a person answers for a key (holt-json.md, the plan's
/// `keys`): a LUKS container, a kept LUKS2 header, a GELI provider (and its
/// key slot 1), a softraid CRYPTO volume, as the builders meet them.  ZFS's
/// encryption roots are the layout's datasets (jsonout.rs reads them).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyAsk {
    /// luks, `luks_kept_header`, geli, softraid.
    pub kind: &'static str,
    /// The group it is asked in: the first name of the containers the
    /// source unlocked with one passphrase (crypttab's
    /// `keyscript=decrypt_keyctl` with one key name), else its own first.
    pub group: String,
    /// Each NAME `--key-file NAME=FILE` takes for it, the one the plan's
    /// messages name first.
    pub names: Vec<String>,
    /// The source devices it sits on.
    pub devices: Vec<String>,
    /// The source devices it gives (the LUKS mapping, the GELI provider,
    /// the softraid volume): a mount on them, or above them, is under it.
    pub provides: Vec<String>,
    /// passphrase, `old_passphrase`, temporary, `key_file_elsewhere`.
    pub unlock: &'static str,
    /// A --key-file covers it.
    pub given: bool,
    /// What the tool takes and the restored system's prompt takes back.
    pub min_bytes: u64,
    pub max_bytes: u64,
}

pub struct Built {
    pub stages: Vec<(Stage, Vec<Cmd>)>,
    /// The snapshots that the snapshots stage makes, each with its btrfs, path and
    /// place, without --repo too.  None: the plan has no such stage.
    pub late: Vec<super::late::Late>,
    /// Where the restored tree shows the lists of them (load/state.rs), if it does.
    pub own_files: Vec<String>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    /// The coded ones among them (codes.rs), each with its text as it is
    /// in `problems` or `notes`: `coded_problems` and `coded_notes` put them
    /// in their places.
    pub codes: Vec<Problem>,
    pub note_codes: Vec<Note>,
    /// What the stages make, for `status` to look for: assemble's device
    /// nodes and pools, format's filesystems (node, type, UUID) and ZFS
    /// datasets, and mount's mount points.  Each of assemble's nodes with the
    /// device it was in the dump; or with `VG/LV`, where the dump has a device
    /// of none of the group's volumes (load/unseen.rs).
    pub made: Vec<(String, String)>,
    /// The volume groups assemble makes that have no volume, so no node
    /// (`bare_groups_alone`).
    pub(crate) bare_groups: Vec<super::unseen::BareGroup>,
    /// The thin snapshots, in `made` too: the restore stage makes them, or
    /// nothing does without --repo, never assemble.
    pub thin_snapshots: Vec<super::rawvol::ThinSnapshot>,
    pub pools: Vec<String>,
    pub filesystems: Vec<(String, String, Option<String>)>,
    pub datasets: Vec<String>,
    pub mount_points: Vec<String>,
    /// Those of them that the mount stage mounts only if they are there:
    /// mounted snapshots, which a later stage makes (docs/design/btrfs-snapshots.md).
    pub mounted_later: Vec<String>,
    /// The keys it asks for (`KeyAsk`), in the order it meets them.
    pub keys: Vec<KeyAsk>,
    /// The open stage's steps (load/open.rs): what assemble makes, opened
    /// again.  Not among `stages`, so neither the text plan nor
    /// `plan_sha256` has them.
    pub open: Vec<Cmd>,
    /// What takes down again what assemble makes, in the order it makes it.
    pub undo: Vec<Undo>,
    /// The containers assemble clears before it writes their kept headers
    /// back (load/keptwipe.rs).
    pub kept: Vec<super::keptwipe::KeptWipe>,
    /// Source devices of a ZFS pool's replacing or spare vdev that aren't
    /// made as they were (`one_of`): a replace's old device (nothing made),
    /// a spare that was in use (a spare again).  Close's check of the
    /// labels doesn't look for the pool's GUID on them.
    pub zfs_set_aside: Vec<String>,
    /// The devices among those of an exported pool that has an imported
    /// pool's name but another GUID (an earlier install's rpool, or a
    /// real pool of that name): nothing restores it.  The plan refuses
    /// where a target this run wipes holds its label right now
    /// (load/unbacked.rs `stale_pool_problems`, audit list A entry 6).
    pub zfs_stale: Vec<super::unbacked::StalePool>,
    /// Source devices of md arrays' members the kernel had marked faulty
    /// and out of the array: left out of the create (`md`), so nothing is
    /// made on them.  Close's md-lbs and its check of the signatures skip
    /// them (audit cmds-1).
    pub md_left_out: Vec<String>,
    /// The filesystems format makes anew that were mounted nowhere when the
    /// dump was made, or outside the own tree that is the backup, on the
    /// system's disk (load/unbacked.rs `unbacked_note`), or that another
    /// mount hid (load/covered.rs `covered_notes`), so that no backup has
    /// their files, or not all.  The plan checks whether a target holds one
    /// as the dump found it (`only_copy_problems`).
    pub unbacked: Vec<super::unbacked::Unbacked>,
    /// The containers (source names) the dump found closed, which load
    /// makes nothing on (load/unbacked.rs `closed_container`: crypto-1's
    /// LUKS, an md member of no running array), and the md arrays with
    /// `lost_md_partitions`.  The plan checks whether a
    /// target the partition stage wipes holds one as the dump found it
    /// (`only_copy_problems`).  Those beside an own tree are in `unbacked`
    /// (load/apart.rs).
    pub closed: Vec<String>,
    /// The partitions and whole disks (source names) whose container load
    /// makes nothing on, as the notes say, each with its type: a closed LUKS
    /// container, a member of an array that wasn't running, an old member of
    /// one that ran without it, a physical volume of no volume group
    /// (load/rawvol.rs `left_blank`).  Status's close row
    /// doesn't want those there.
    pub(crate) left_blank: Vec<(String, String)>,
    /// The source devices that steps name and that have none here
    /// (`nowhere_problem`), a problem of theirs or not.
    pub(crate) nowhere: Vec<String>,
    /// The options the restore stage gives the archiver's `restore`
    /// (`note_restore_options`); empty when it doesn't run it.  The plan
    /// asks the archiver whether it knows them (`archiver_lacks`).
    pub(crate) restore_options: Vec<String>,
    /// The file systems that the live system can't fit by the dump's figures
    /// (load/space.rs): the plan asks the backup, and refuses where that says
    /// so too.
    pub(crate) space: Vec<super::space::Doubt>,
}

/// What takes down one thing that assemble makes, for a run of it over an
/// earlier attempt that stopped (exec.rs, `undo_assemble`).
#[derive(Debug, Clone)]
pub struct Undo {
    /// Where that is there while it's open: its nodes, or a pool's name.
    pub nodes: Vec<String>,
    pub close: Cmd,
    /// A volume group's: its physical volumes' labels go, as pvcreate takes
    /// none that is in a group, open or not.
    pub wipe: Vec<Cmd>,
}

impl Built {
    pub fn stage(&self, s: Stage) -> &[Cmd] {
        if s == Stage::Open {
            return &self.open;
        }
        self.stages
            .iter()
            .find(|(st, _)| *st == s)
            .map_or(&[], |(_, c)| c.as_slice())
    }

    /// Whether stage S makes something anew on source disk SRC (`Cmd::on`)
    /// that holds nothing then: not an md array, which holds what it held.
    pub(crate) fn empties(&self, s: Stage, src: &str) -> bool {
        self.stage(s).iter().any(|c| {
            let makes = !c.is_note() && c.check.is_none();
            let array = s == Stage::Assemble && c.argv.first().is_some_and(|p| p == "mdadm");
            makes && !array && (c.on.is_empty() || c.on.iter().any(|d| d == src))
        })
    }

    /// The groups that have no volume, where assemble makes nothing else: no
    /// node and no pool shows then whether it ran, only their physical
    /// volumes do.  Else none of them: what else it makes shows it.
    pub(crate) fn bare_groups_alone(&self) -> &[super::unseen::BareGroup] {
        let is_snapshot = |src: &str| self.thin_snapshots.iter().any(|l| l.src == src);
        let others = self.made.iter().any(|(src, _)| !is_snapshot(src));
        if others || !self.pools.is_empty() {
            return &[];
        }
        &self.bare_groups
    }

    /// The problems in their order, each with its code (`other` where its
    /// site has none yet).
    pub fn coded_problems(&self) -> Problems {
        let coded = |t: &String| self.codes.iter().find(|p| p.text == *t).cloned();
        self.problems
            .iter()
            .map(|t| coded(t).unwrap_or_else(|| t.into()))
            .collect()
    }

    /// The notes, as `coded_problems`.
    pub fn coded_notes(&self) -> Notes {
        let coded = |t: &String| self.note_codes.iter().find(|n| n.text == *t).cloned();
        self.notes
            .iter()
            .map(|t| coded(t).unwrap_or_else(|| t.into()))
            .collect()
    }
}

/// The plan of LAYOUT onto MAPPING's targets.  The steps' order counts: each
/// adds its problems and notes to the lists, and uses what those before it
/// found out.
pub fn build(layout: &Layout, opts: &Options, mapping: &Mapping) -> Built {
    // Which btrfs's are too small for all their snapshots is known only at the end.  For
    // those it is all done again: another order gives other IDs, which `format` needs.
    let (built, mut short) = build_for(layout, opts, mapping, BTreeSet::new());
    short.retain(|uuid| built.late.iter().any(|l| l.fs == *uuid));
    if short.is_empty() {
        return built;
    }
    build_for(layout, opts, mapping, short).0
}

/// `build`, where the btrfs's SHORT, by their UUIDs, are to have the newest snapshots
/// first; with those that should, by the figures.
fn build_for(
    layout: &Layout,
    opts: &Options,
    mapping: &Mapping,
    short: BTreeSet<String>,
) -> (Built, BTreeSet<String>) {
    // autorewritten
    // A filesystem that was hidden where fstab has it, but read at another
    // place, comes back there (load/elsewhere.rs).
    let mut hidden = crate::covered::Hidden::of(&layout.v);
    let (settled, moved) = super::elsewhere::settle(layout, &mut hidden).unzip();
    let mut b = Builder {
        dumped: layout,
        hidden,
        moved: moved.unwrap_or_default(),
        short,
        ..Builder::new(settled.as_ref().unwrap_or(layout), opts, mapping)
    };
    b.dump_problems();
    b.reformat_findings();
    b.option_problems();
    b.steamos_unrecognised();
    b.other_disk_problems();
    b.unmakeable_problems();

    let partition = b.partition();
    let assemble = b.assemble();
    b.luks_defaults_unknown();
    b.boot_area_problems();
    b.unrecognised_problems();
    b.apart_notes();
    let format = b.format_and_marks();
    let mount = b.mount();
    b.misread_problems(&[&partition, &assemble, &format], &mount);
    let restore = b.restore();
    let boot = b.boot();
    b.lost_keyslot_notes();
    let snapshots = b.snapshots_stage(&format);
    let close = b.close();

    let thin_snapshots = b.thin_snapshots();
    let all = [
        &partition, &assemble, &format, &mount, &restore, &boot, &snapshots, &close,
    ];
    #[cfg(debug_assertions)]
    all.into_iter()
        .flatten()
        .for_each(|c| super::shtools::assert_declared(c, &opts.archiver));
    let nowhere = b.nowhere_problem(&all);
    b.landing_notes();
    let space = b.space(&format, &restore);
    let late = b.late_snapshots();
    let own_files = b.list_files();
    let mut stages = vec![
        (Stage::Partition, partition),
        (Stage::Assemble, assemble),
        (Stage::Format, format),
        (Stage::Mount, mount),
        (Stage::Restore, restore),
        (Stage::Boot, boot),
        (Stage::Snapshots, snapshots),
        (Stage::Close, close),
    ];
    stages.retain(|(s, cmds)| *s != Stage::Snapshots || !cmds.is_empty());
    let short = std::mem::take(&mut b.short);
    let built = Built {
        stages,
        late,
        own_files,
        thin_snapshots,
        nowhere,
        space,
        ..b.into_built()
    };
    (built, short)
}

pub(crate) struct Builder<'a> {
    pub(crate) layout: &'a Layout,
    /// The layout as the dump has it, before load/elsewhere.rs settled it.
    pub(crate) dumped: &'a Layout,
    pub(crate) opts: &'a Options,
    pub(crate) names: Names<'a>,
    pub(crate) problems: Vec<String>,
    pub(crate) notes: Vec<String>,
    /// Built's codes and `note_codes`.
    pub(crate) codes: Vec<Problem>,
    pub(crate) note_codes: Vec<Note>,
    /// What close undoes, in the order assemble made it.
    pub(crate) closers: Vec<Cmd>,
    /// What the open stage runs, in the order assemble made it
    /// (load/open.rs).
    pub(crate) openers: Vec<Cmd>,
    /// Built's `undo`.
    pub(crate) undo: Vec<Undo>,
    /// The LUKS mappings assemble has opened, in its order (load/vgname.rs).
    pub(crate) opened: Vec<super::vgname::Opened>,
    /// Built's `kept`.
    pub(crate) kept: Vec<super::keptwipe::KeptWipe>,
    pub(crate) pools: Vec<String>,
    pub(crate) filesystems: Vec<(String, String, Option<String>)>,
    pub(crate) datasets: Vec<String>,
    pub(crate) mount_points: Vec<String>,
    /// Built's, each with the command that mounts it.
    pub(crate) mounted_later: Vec<(String, Cmd)>,
    /// The source's system, when it isn't Linux (`crate::other`).
    pub(crate) fam: Option<crate::other::Family>,
    /// Each btrfs's shared snapshots and aliases, by UUID (shared.rs).
    pub(crate) btrfs: BTreeMap<String, super::shared::Plan>,
    /// The btrfs's (UUIDs) that not all their snapshots may fit: the newest come first
    /// there.  `space` adds those that it finds, for the next `build_for`.
    pub(crate) short: BTreeSet<String>,
    /// Each btrfs's subvolumes that a snapshot tool keeps outside the backup
    /// (Timeshift's, nobara-updater's), by UUID: their paths and kinds.  Not
    /// in the backup, so not made (`NotMade`).
    pub(crate) not_made: BTreeMap<String, BTreeMap<String, NotMade>>,
    /// The datasets (names here) whose readonly=on `ds_props` held back: set
    /// at the end of the boot stage (`load/zfs_be.rs`).
    pub(crate) readonly_later: Vec<String>,
    /// Quotas and delegations of the datasets made (`zfs_be::rule_cmds`), set
    /// at the end of the boot stage: a quota set earlier would count what the
    /// restore writes.
    pub(crate) rules_later: Vec<Cmd>,
    /// What the source had mounted of ZFS, and where (`Builder::mounted`).
    pub(crate) zfs_mounted: std::cell::OnceCell<super::zfs_be::Mounted>,
    /// The inactive ZFS boot environments' datasets the dump has backup
    /// sources for, and those BEs (`load/zfs_be.rs`), worked out once.
    pub(crate) be_mounts: Vec<super::zfs_be::BeMount>,
    pub(crate) be_restored: Vec<crate::zfs_be::BootEnv>,
    /// Built's keys.
    pub(crate) key_asks: Vec<KeyAsk>,
    /// The LUKS containers assemble makes anew whose source keyslots the
    /// dump counts (load/lukskeys.rs, `lost_keyslot_notes`).
    pub(crate) luks_anew: Vec<super::lukskeys::MadeAnew>,
    /// The containers (source names) the boot stage gives a restored key
    /// file a keyslot in, and that file (`restored_key_files`).
    pub(crate) key_files_added: BTreeMap<String, String>,
    /// Each device assemble makes (a source name), and the source disks it
    /// sits on: its item's inputs', walked down (`disks_under`).
    pub(crate) under: BTreeMap<String, Vec<String>>,
    /// --accept-empty's LVs (`VG/LV`) whose content the dump didn't read
    /// (load/rawvol.rs), and its devices with nothing recognised on them or
    /// of a pool that wasn't imported.
    pub(crate) accepted: BTreeSet<String>,
    /// The LUKS2 containers assemble makes anew whose header metadata the
    /// dump couldn't read (`luks_unread`): what messages call each, and its
    /// source name.
    pub(crate) luks_unread: Vec<(String, String)>,
    /// Those devices (source names), which nothing mounts
    /// (load/unrecognised.rs).
    pub(crate) unmade: BTreeSet<String>,
    /// The groups `lost_group` has said (load/unmakeable.rs).
    pub(crate) lost_said: BTreeSet<String>,
    /// The boot entry `efi_entries` makes first, and why: this system's,
    /// where the source's first one starts another system's loader that
    /// has nothing to start (`put_own_first`).
    pub(crate) own_first: Option<(Value, String)>,
    /// What becomes of each btrfs mount no fstab line made (unlisted.rs),
    /// by path: `btrfs_plans` decides, the mount stage acts.
    pub(crate) unlisted_btrfs_ways: Vec<(String, super::unlisted::BtrfsWay)>,
    /// The restore's exclusions of a filesystem's second mount point
    /// (unlisted.rs): its files are restored at its first.
    pub(crate) unlisted_globs: Vec<String>,
    /// Where the boot stage's grub-install writes this system's EFI loader:
    /// (the ESP's directory in the tree, `--efi-directory`; its
    /// `--bootloader-id`; whether shim goes there with GRUB).  For
    /// `efi_entries`' entries of a lost disk's ESP (`lost_esp_entry`).
    pub(crate) grub_efi_written: Option<(String, String, bool)>,
    /// Built's `zfs_set_aside`.
    pub(crate) zfs_set_aside: Vec<String>,
    /// Built's `zfs_stale`.
    pub(crate) zfs_stale: Vec<super::unbacked::StalePool>,
    /// Built's `md_left_out`.
    pub(crate) md_left_out: Vec<String>,
    /// Built's `unbacked`.
    pub(crate) unbacked: Vec<super::unbacked::Unbacked>,
    /// Built's `closed`.
    pub(crate) closed: Vec<String>,
    /// Built's `left_blank`.
    pub(crate) left_blank: Vec<(String, String)>,
    /// The volumes assemble makes that the dump has no device of
    /// (`unseen_volumes`): in Built's `made` too, not in `Names::made`, which
    /// is by the dump's devices.
    pub(crate) unseen: Vec<(String, String)>,
    /// Built's `bare_groups`.
    pub(crate) bare_groups: Vec<super::unseen::BareGroup>,
    /// The volume groups that LVM won't make or activate, which the plan
    /// refuses (load/unseen.rs `refuse_groups`).
    pub(crate) refused_groups: BTreeSet<String>,
    /// The fstab lines whose place had nothing mounted when the source was
    /// dumped, and that aren't mounted for the restore (load/unlisted.rs).
    pub(crate) unmounted: Vec<super::unlisted::UnmountedLine>,
    /// The fstab mount points (as in the restored system) on an NTFS or
    /// exFAT the format stage leaves empty, not mounted: the restore leaves
    /// out what the backup has under them (`left_empty_globs`).
    pub(crate) left_empty_paths: Vec<String>,
    /// Built's `restore_options`.
    pub(crate) restore_options: Vec<String>,
    /// The mounts of the dump that others hid (load/covered.rs).
    pub(crate) hidden: crate::covered::Hidden,
    /// Those that come back at another place (load/elsewhere.rs).
    pub(crate) moved: Vec<super::elsewhere::Moved>,
    /// The restore's exclusions for what was seen in their place, and goes
    /// back nowhere.
    pub(crate) moved_globs: Vec<String>,
    /// The directories that the mount stage makes for those.
    pub(crate) moved_dirs: Vec<super::elsewhere::MovedDir>,
    /// What the last look at the plan goes by (load/landing.rs).
    pub(crate) last: super::landing::Last,
}

impl<'a> Builder<'a> {
    /// Nothing planned yet.  `build` puts in what load/elsewhere.rs settled.
    fn new(layout: &'a Layout, opts: &'a Options, mapping: &'a Mapping) -> Self {
        // autorewritten
        Self {
            layout,
            dumped: layout,
            opts,
            names: Names {
                layout,
                mapping,
                made: BTreeMap::new(),
                nowhere: RefCell::default(),
            },
            problems: vec![],
            notes: vec![],
            codes: vec![],
            note_codes: vec![],
            closers: vec![],
            openers: vec![],
            undo: vec![],
            opened: vec![],
            kept: vec![],
            pools: vec![],
            filesystems: vec![],
            datasets: vec![],
            mount_points: vec![],
            mounted_later: vec![],
            fam: crate::other::Family::of_layout(&layout.v),
            btrfs: BTreeMap::new(),
            short: BTreeSet::new(),
            not_made: BTreeMap::new(),
            readonly_later: vec![],
            rules_later: vec![],
            zfs_mounted: std::cell::OnceCell::new(),
            be_mounts: vec![],
            be_restored: vec![],
            key_asks: vec![],
            luks_anew: vec![],
            key_files_added: BTreeMap::new(),
            under: BTreeMap::new(),
            accepted: BTreeSet::new(),
            luks_unread: vec![],
            unmade: BTreeSet::new(),
            lost_said: BTreeSet::new(),
            own_first: None,
            unlisted_btrfs_ways: vec![],
            unlisted_globs: vec![],
            grub_efi_written: None,
            zfs_set_aside: vec![],
            zfs_stale: vec![],
            md_left_out: vec![],
            unbacked: vec![],
            closed: vec![],
            left_blank: vec![],
            unseen: vec![],
            bare_groups: vec![],
            refused_groups: BTreeSet::new(),
            unmounted: vec![],
            left_empty_paths: vec![],
            restore_options: vec![],
            hidden: crate::covered::Hidden::default(),
            moved: vec![],
            moved_globs: vec![],
            moved_dirs: vec![],
            last: super::landing::Last::default(),
        }
    }

    /// Built, but for what the last steps of `build` give it.
    fn into_built(self) -> Built {
        // autorewritten
        Built {
            stages: vec![],
            late: vec![],
            own_files: vec![],
            problems: self.problems,
            notes: self.notes,
            codes: self.codes,
            note_codes: self.note_codes,
            made: self.names.made.into_iter().chain(self.unseen).collect(),
            bare_groups: self.bare_groups,
            thin_snapshots: vec![],
            pools: self.pools,
            filesystems: self.filesystems,
            datasets: self.datasets,
            mount_points: self.mount_points,
            mounted_later: self.mounted_later.into_iter().map(|(d, _)| d).collect(),
            keys: self.key_asks,
            open: self.openers,
            undo: self.undo,
            kept: self.kept,
            zfs_set_aside: self.zfs_set_aside,
            zfs_stale: self.zfs_stale,
            md_left_out: self.md_left_out,
            unbacked: self.unbacked,
            closed: self.closed,
            left_blank: self.left_blank,
            nowhere: vec![],
            restore_options: self.restore_options,
            space: vec![],
        }
    }

    /// What the dump itself makes impossible or doubtful, before any stage.
    fn dump_problems(&mut self) {
        // autorewritten
        self.be_mounts = self.find_be_mounts();
        self.be_restored = self.find_restored_bes();
        self.be_problems();
        self.zfs_name_problems();
        self.unknown_to_dump();
        self.btrfs_plans();
        self.btrfs_twin_problems();
        self.btrfs_seeds();
        self.btrfs_unread();
        self.qubes_problems();
        self.refuse_groups();
        self.left_out_fits();
        self.unread_problems();
        self.qubes_note();
        self.thin_problems();
        self.raw_stack_problems();
        self.rawpart_problems();
        self.dmcrypt_problems();
        if self.fam.is_none() {
            self.resume_offset_note();
            self.partition_grub_note();
        }
    }

    /// What the dump couldn't find out because a tool it runs was missing or
    /// failed (`report::zfs_tools_json`, `other::firmware_unknown`): it would
    /// have been a wrong answer, so it is said and refused instead.
    fn unknown_to_dump(&mut self) {
        // autorewritten
        if let Some(e) = self.layout.str_at(&["storage", "zfs", "tools", "error"]) {
            self.problems.push(format!("ZFS: {e}"));
        }
        let firmware = [
            self.layout.str_at(&["firmware", "mode"]),
            self.layout.str_at(&["boot", "loader", "firmware"]),
        ];
        if firmware.contains(&Some("unknown")) {
            self.problems.push("the dump couldn't tell UEFI from BIOS (its firmware mode is unknown; its warnings say why), so load can't choose the boot code to install: dump again once that tool works".into());
        }
    }

    /// --reformat's findings (reformat.rs), carried in the edited layout
    /// with their codes.
    fn reformat_findings(&mut self) {
        // autorewritten
        let found = |what| self.layout.arr(&["load_reformat", what]).iter();
        let problems: Vec<_> = found("problems").filter_map(Problem::from_json).collect();
        let notes: Vec<_> = found("notes").filter_map(Note::from_json).collect();
        for problem in problems {
            self.coded(problem);
        }
        for note in notes {
            self.coded_note(note);
        }
    }

    /// Options that don't go together, or not with this layout.
    fn option_problems(&mut self) {
        // autorewritten
        let opts = self.opts;
        let reformats = !opts.reformats.is_empty();
        if reformats && opts.fit_largest.is_some() {
            self.problems.push("--reformat and --fit-largest don't go together: a reformatted filesystem fills its partition as it is, and --fit-largest would resize it from figures the new type doesn't have".into());
        }
        if reformats && !opts.fits.is_empty() {
            self.problems.push("--reformat and --fit don't go together: a reformatted filesystem fills its partition as it is, and --fit would resize it from figures the new type doesn't have".into());
        }
        if opts.new_uuids {
            self.coded(Problem::new(ProblemCode::Unsupported, "--new-uuids isn't built yet: it also has to rewrite the restored fstab, crypttab and boot configuration").with("what", "--new-uuids"));
        }
        if opts.new_machine && super::snapcore::of(&self.layout.v).is_none() {
            self.problems.push(
                "--new-machine is for an encrypted Ubuntu Core; this layout isn't one".into(),
            );
        }
        if opts.no_inactive_bes && self.fam != Some(crate::other::Family::Illumos) {
            self.problems
                .push("--no-inactive-bes is for an illumos layout's boot environments; this layout isn't illumos'".into());
        }
    }

    /// The format stage, and `EasyOS`'s marks at its end (load/easyos.rs): no
    /// running-flag times from an earlier load (`flags_cmd`), then, last,
    /// that this format stage made the working ext4.
    fn format_and_marks(&mut self) -> Vec<Cmd> {
        let mut out = self.format();
        out.extend(self.easyos_flags_clear());
        let mark = self.easyos_format_mark(&out);
        out.extend(mark);
        out
    }

    /// A plan problem, unless it's listed already (two stages that check
    /// the same thing).
    pub(crate) fn problem_once(&mut self, p: String) {
        if !self.problems.contains(&p) {
            self.problems.push(p);
        }
    }

    /// A coded plan problem (codes.rs): its text among the others, its
    /// code beside them.
    pub(crate) fn coded(&mut self, p: Problem) {
        self.problems.push(p.text.clone());
        self.codes.push(p);
    }

    /// `problem_once`, coded.
    pub(crate) fn problem_once_coded(&mut self, p: Problem) {
        if !self.problems.contains(&p.text) {
            self.coded(p);
        }
    }

    /// A coded note.
    pub(crate) fn coded_note(&mut self, n: Note) {
        self.notes.push(n.text.clone());
        self.note_codes.push(n);
    }
}
