//! Tests of the commands, a module for each of the modules they test (of
//! scripts.rs a few, by script).
//!
//! What they share: `dumps` (the dumps planned from, and how to change them),
//! `plans` (a dump's plan, and how to read it) and `shell` (the plan's scripts
//! really run), and the assertions below, which say what they looked in when
//! they fail.

/// Something that a test looks for a text in: a text, or a list of them (a
/// plan's problems, its notes), where one of them must hold it.
trait Hay {
    fn holds(&self, needle: &str) -> bool;
    /// As a failure shows it.
    fn shown(&self) -> String;
}

impl Hay for str {
    fn holds(&self, needle: &str) -> bool {
        self.contains(needle)
    }
    fn shown(&self) -> String {
        self.to_string()
    }
}

impl Hay for String {
    fn holds(&self, needle: &str) -> bool {
        self.contains(needle)
    }
    fn shown(&self) -> String {
        self.clone()
    }
}

impl<S: AsRef<str>> Hay for [S] {
    fn holds(&self, needle: &str) -> bool {
        self.iter().any(|x| x.as_ref().contains(needle))
    }
    fn shown(&self) -> String {
        self.iter().map(|x| format!("- {}\n", x.as_ref())).collect()
    }
}

impl<S: AsRef<str>> Hay for Vec<S> {
    fn holds(&self, needle: &str) -> bool {
        self[..].holds(needle)
    }
    fn shown(&self) -> String {
        self[..].shown()
    }
}

impl<T: Hay + ?Sized> Hay for &T {
    fn holds(&self, needle: &str) -> bool {
        (**self).holds(needle)
    }
    fn shown(&self) -> String {
        (**self).shown()
    }
}

/// `CASE` of an assertion below, which says of what it is: `format!`'s
/// arguments, only used when it fails.
macro_rules! case {
    () => {
        String::new
    };
    ($($case:tt)+) => {
        || format!($($case)+) + ": "
    };
}

/// `assert_has!(HAY, NEEDLE, CASE)`: HAY holds NEEDLE.
macro_rules! assert_has {
    ($hay:expr, $needle:expr $(, $($case:tt)*)?) => {
        $crate::load::commands::tests::has(&$hay, &$needle, case!($($($case)*)?))
    };
}

/// `assert_lacks!(HAY, NEEDLE, CASE)`: HAY doesn't hold NEEDLE.
macro_rules! assert_lacks {
    ($hay:expr, $needle:expr $(, $($case:tt)*)?) => {
        $crate::load::commands::tests::lacks(&$hay, &$needle, case!($($($case)*)?))
    };
}

/// `assert_starts!(LIST, START, CASE)`: a text of LIST starts so.
macro_rules! assert_starts {
    ($list:expr, $start:expr $(, $($case:tt)*)?) => {
        $crate::load::commands::tests::one_starts(&$list, &$start, case!($($($case)*)?))
    };
}

/// `assert_one_is!(LIST, WHOLE, CASE)`: one text of LIST is WHOLE, and no
/// second one.
macro_rules! assert_one_is {
    ($list:expr, $whole:expr $(, $($case:tt)*)?) => {
        $crate::load::commands::tests::one_is(&$list, &$whole, case!($($($case)*)?))
    };
}

/// `assert_order!(TEXT, [A, B, ...], CASE)`: TEXT holds A, after it B, and so
/// on.
macro_rules! assert_order {
    ($text:expr, $parts:expr $(, $($case:tt)*)?) => {
        $crate::load::commands::tests::in_order(&$text, &$parts, case!($($($case)*)?))
    };
}

/// `assert_empty!(LIST, CASE)`: nothing is in LIST (a plan's problems, what a
/// script said).
macro_rules! assert_empty {
    ($list:expr $(, $($case:tt)*)?) => {
        match &$list {
            list => assert!(list.is_empty(), "{}not empty: {list:#?}", case!($($($case)*)?)()),
        }
    };
}

/// `assert_ran!(OUTPUT, CASE)`: the program ended with 0.
macro_rules! assert_ran {
    ($output:expr $(, $($case:tt)*)?) => {
        match &$output {
            o => assert!(o.status.success(), "{}{o:?}", case!($($($case)*)?)()),
        }
    };
}

#[track_caller]
fn has(hay: &(impl Hay + ?Sized), needle: &str, case: impl Fn() -> String) {
    let found = hay.holds(needle);
    assert!(found, "{}no {needle:?} in:\n{}", case(), hay.shown());
}

#[track_caller]
fn lacks(hay: &(impl Hay + ?Sized), needle: &str, case: impl Fn() -> String) {
    let found = hay.holds(needle);
    assert!(!found, "{}{needle:?} in:\n{}", case(), hay.shown());
}

#[track_caller]
fn one_starts(list: &[String], start: &str, case: impl Fn() -> String) {
    let found = list.iter().any(|x| x.starts_with(start));
    assert!(found, "{}none starts with {start:?} in {list:#?}", case());
}

#[track_caller]
fn one_is(list: &[impl AsRef<str>], whole: &str, case: impl Fn() -> String) {
    let count = list.iter().filter(|x| x.as_ref() == whole).count();
    let list = list.shown();
    assert!(
        count == 1,
        "{}{count} times, not once: {whole:?} in:\n{list}",
        case()
    );
}

#[track_caller]
fn in_order(text: &str, parts: &[impl AsRef<str>], case: impl Fn() -> String) {
    let mut from = 0;
    for part in parts.iter().map(AsRef::as_ref) {
        let Some(at) = text[from..].find(part) else {
            panic!("{}no {part:?} after byte {from} of {text}", case());
        };
        from += at + part.len();
    }
}

mod assemble;
mod atimes;
mod boot;
mod btrfs;
mod btrfsfacts;
mod btrfsplan;
mod build;
mod close;
mod cmd;
mod datasets;
mod dumps;
mod efidirs;
mod efientries;
mod efistart;
mod ext;
mod fat;
mod format;
mod grub;
mod initramfs;
mod keys;
mod keyslots;
mod leftvg;
mod lilo;
mod loaders;
mod luks;
mod lvmtext;
mod md;
mod mkfs;
mod mount;
mod partition;
mod plans;
mod pool;
mod restore;
mod scripts;
mod scripts_crypttab;
mod scripts_dracut;
mod scripts_kaos;
mod scripts_swapsview;
mod sharing;
mod shell;
mod slackware;
mod unseen;
mod vdevs;
mod vg;
mod xfs;
mod zero;

use dumps::{
    ARGON2_SLOT0, BIOS_SWAP, BIOS_SWAP_FSTAB, BTRFS_UUID, DATA_KEY, DATA_KEY_GIVEN, DATA_UUID,
    Dump, GRUB_212, LUKS2_UNREAD, NO_ENTRIES, PBKDF2_SLOT1, SrcMount, add_dataset, add_disk_like,
    add_fstab, at_mut, bios_mbr_unlisted, bios_system, btrfs_line, btrfs_top_dir, changed,
    closed_data_luks, corpus, corpus_json, data_content, data_crypttab, data_luks, data_luks1,
    dataset_mut, debian13_4kn_with, disk_mut, esp_files, esp_of, freebsd_zfs_with,
    grub_luks_layout, json, keep_data_header, leaf, leaf3, luks_swap, lv_mut, one_entry,
    partition_content, renamed_all, set, set_os, started_from, subvolume, swapped, swapped_all,
    uefi_sample, unset, vdev, vg0, vg0_read_only, with_esp_files, with_subvolumes,
    without_label_hostid,
};
pub(crate) use plans::built_from;
use plans::{
    boot_key_adds, boot_text, builder, built, built_on, every_command, every_step, freebsd_plan,
    id_written, line_of, luks_format_of, mapping, mount_of, notes_of, notes_with, options, owned,
    pbkdf_notes, problems_of, problems_with, root_passphrase, step_of, steps, subvolume_plan, text,
    told, typed_keyslots, vg_plan, vg_plan_fitted, words,
};
use shell::{
    age, err_of, has_bash, mtime, out_of, run_script_in, run_steps, shells, signals,
    stopped_anywhere_and_run_again,
};
pub(crate) use shell::{fakes, run_script};
