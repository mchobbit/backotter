//! Stable codes for plan problems and notes (docs/design/holt-json.md,
//! "Codes"; `RT10b`).
//!
//! A `Problem` or a `Note` is today's text with a code and the fields a
//! screen acts on beside it.  Its `Display` (and `Deref` to `str`) is the
//! text alone, so every text plan, status and error line is byte for byte
//! what it was.  A plain `String` becomes one coded `other` (`From`), and
//! `Problems`/`Notes` take anything that converts, so a site not yet coded
//! compiles and prints as before (J4); its code is `other`, which blocks
//! like any problem.
//!
//! `bko-holt-error`'s codes are jsonout.rs's; the candidates' refusals
//! (`RT10c`) and a writing run's failures (`RT10f`) are here, as plain enums.

use crate::json::{Obj, Value};
use std::fmt;

/// A code family: problems or notes.
pub trait Code: Copy + PartialEq + fmt::Debug + 'static {
    /// What an uncoded site gets.
    const OTHER: Self;
    const ALL: &'static [Self];
    fn as_str(self) -> &'static str;
    fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == s)
    }
}

/// An enum of codes, each variant beside its code's spelling, so that no
/// list of them can miss one.
macro_rules! codes {
    ($(#[$doc:meta])* pub enum $name:ident {
        $($(#[$variant_doc:meta])* $variant:ident => $text:literal,)*
    }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($(#[$variant_doc])* $variant,)*
        }

        impl $name {
            /// What `ALL` lists: every code, in the order above.
            const EVERY: [Self; [$($text),*].len()] = [$(Self::$variant),*];

            /// The code as the documents write it.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)*
                }
            }
        }
    };
}

codes! {
    /// Plan problems (exit 4): holt-json.md's "Plan problems" table.
    pub enum ProblemCode {
        MapUnknownSource => "map_unknown_source",
        NoSuchDisk => "no_such_disk",
        NotMapped => "not_mapped",
        TargetTwice => "target_twice",
        BootDisk => "boot_disk",
        RunningRoot => "running_root",
        TargetTooSmall => "target_too_small",
        SectorSize => "sector_size",
        ReadOnly => "read_only",
        InUse => "in_use",
        UseUnknown => "use_unknown",
        Held => "held",
        NotBlank => "not_blank",
        HeldUnreleasable => "held_unreleasable",
        OursBusy => "ours_busy",
        FittedOtherPct => "fitted_other_pct",
        EraseNotTarget => "erase_not_target",
        DuplicateVg => "duplicate_vg",
        TargetBystander => "target_bystander",
        EraseBystander => "erase_bystander",
        BystanderTouched => "bystander_touched",
        PoolLeftOut => "pool_left_out",
        WedgeClash => "wedge_clash",
        LayoutInconsistent => "layout_inconsistent",
        FitRefused => "fit_refused",
        FitOverPct => "fit_over_pct",
        DataWontFit => "data_wont_fit",
        DataUnknown => "data_unknown",
        KeyNeeded => "key_needed",
        KeptHeaderKeyNeeded => "kept_header_key_needed",
        KeptHeaderRequirement => "kept_header_requirement",
        KeyFileUnrestorable => "key_file_unrestorable",
        KeyNameUnusable => "key_name_unusable",
        KeyFileUnsafe => "key_file_unsafe",
        PasswordNeeded => "password_needed",
        RepoHasPassword => "repo_has_password",
        EraseRequired => "erase_required",
        RemakeAfterRestore => "remake_after_restore",
        OtherSnapshot => "other_snapshot",
        TreeNotTargets => "tree_not_targets",
        OpenRefused => "open_refused",
        KeyLost => "key_lost",
        PlanChanged => "plan_changed",
        ArchiverMissing => "archiver_missing",
        ArchiverNotBko => "archiver_not_bko",
        ToolMissing => "tool_missing",
        ToolFailed => "tool_failed",
        Securelevel => "securelevel",
        LvmTooOld => "lvm_too_old",
        ThinUnsupported => "thin_unsupported",
        ZfsFeatureUnknown => "zfs_feature_unknown",
        ZfsCompatMissing => "zfs_compat_missing",
        KernelCannotMount => "kernel_cannot_mount",
        ReformatRefused => "reformat_refused",
        LvUnread => "lv_unread",
        LuksUnread => "luks_unread",
        OpalKeySize => "opal_key_size",
        LuksInlineIntegrity => "luks_inline_integrity",
        FsUnrecognised => "fs_unrecognised",
        BootAreaMissing => "boot_area_missing",
        OnlyCopy => "only_copy",
        ZfsStalePool => "zfs_stale_pool",
        ZfsNotImported => "zfs_not_imported",
        DiskNotInBackup => "disk_not_in_backup",
        RawImageMissing => "raw_image_missing",
        LiveWontFit => "live_wont_fit",
        BackupUnusable => "backup_unusable",
        DumpMisread => "dump_misread",
        FromBugReport => "from_bug_report",
        NotRoot => "not_root",
        Unsupported => "unsupported",
        Other => "other",
    }
}

impl Code for ProblemCode {
    const OTHER: Self = Self::Other;
    const ALL: &'static [Self] = &Self::EVERY;
    fn as_str(self) -> &'static str {
        // The enum's own, which callers have without this trait.
        self.as_str()
    }
}

codes! {
    /// Plan notes: holt-json.md's "Notes".
    pub enum NoteCode {
        TargetBigger => "target_bigger",
        TargetUnread => "target_unread",
        FitChange => "fit_change",
        FitGrowElsewhere => "fit_grow_elsewhere",
        PoolRenamed => "pool_renamed",
        PartitionRuns => "partition_runs",
        Release => "release",
        SourceEmpty => "source_empty",
        LuksPbkdf => "luks_pbkdf",
        LuksDefaults => "luks_defaults",
        LuksIntegrityDropped => "luks_integrity_dropped",
        LuksKeyslotsLost => "luks_keyslots_lost",
        KeptHeaderRequirement => "kept_header_requirement",
        Reformat => "reformat",
        Token => "token",
        StaysAttached => "stays_attached",
        ZfsFeaturesUnchecked => "zfs_features_unchecked",
        KernelMountUnchecked => "kernel_mount_unchecked",
        RawImagesUnchecked => "raw_images_unchecked",
        SnapshotUnchecked => "snapshot_unchecked",
        DuplicateName => "duplicate_name",
        Bystanders => "bystanders",
        NotRestored => "not_restored",
        VgLeftOut => "vg_left_out",
        LiveMayNotFit => "live_may_not_fit",
        SnapshotsMayNotFit => "snapshots_may_not_fit",
        Other => "other",
    }
}

impl Code for NoteCode {
    const OTHER: Self = Self::Other;
    const ALL: &'static [Self] = &Self::EVERY;
    fn as_str(self) -> &'static str {
        // The enum's own, as above.
        self.as_str()
    }
}

codes! {
    /// Why a candidate disk can never be a target (holt-json.md, the plan's
    /// `candidates[].refused`): its code, beside the text.  A held disk or one
    /// that isn't blank isn't refused (`erase_needed` says so), nor one of
    /// another size (`sizes`).  A reader refuses the disk on a code it doesn't
    /// know.
    pub enum RefusalCode {
        BootDisk => "boot_disk",
        RunningRoot => "running_root",
        InUse => "in_use",
        UseUnknown => "use_unknown",
        BackupDrive => "backup_drive",
        ReadOnly => "read_only",
        SectorSize => "sector_size",
        Bystander => "bystander",
    }
}

impl RefusalCode {
    pub const ALL: [Self; 8] = Self::EVERY;
}

codes! {
    /// Why a writing run failed (holt-json.md, "Failures": the `failed`
    /// event's `code`, exit 1; `internal` a panic, exit 101).  A reader gives
    /// a code it doesn't know the general help text.
    pub enum FailureCode {
        CmdFailed => "cmd_failed",
        WrongPassphrase => "wrong_passphrase",
        ArchiverFailed => "archiver_failed",
        EfiVars => "efi_vars",
        ReadbackFailed => "readback_failed",
        NotDoneAfter => "not_done_after",
        NoRestoredTree => "no_restored_tree",
        CommitRefused => "commit_refused",
        WriteFailed => "write_failed",
        /// The live system is restored, and not all of its btrfs snapshots.
        SnapshotsFailed => "snapshots_failed",
        LockHeld => "lock_held",
        Internal => "internal",
    }
}

impl FailureCode {
    pub const ALL: [Self; 12] = Self::EVERY;
}

/// `fit_refused`'s `reason` (holt-json.md's table): why fit can't change
/// this layout for that disk.  `other` and any value a reader doesn't know
/// show the text.
pub const FIT_REASONS: &[&str] = &[
    "other_family",
    "no_table",
    "no_partition",
    "tied",
    "logical",
    "moves_bytes",
    "fat_start",
    "mbr_reach",
    "table_too_small",
    "inodes",
    "xfs_ag",
    "kept_luks_header",
    "swap",
    "member",
    "multi_device",
    "fs_unsupported",
    "raw_partition",
    "no_usage",
    "other",
];

/// `reformat_refused`'s `reason` (holt-json.md's table): `other` where the
/// mount isn't one --reformat can find (no fstab entry, not on the
/// layout's disks, no filesystem), which bko-rescue never offers; a reader
/// shows the text.
pub const REFORMAT_REASONS: &[&str] = &[
    "not_linux",
    "own_tools",
    "grub_reads",
    "refind_reads",
    "not_convertible",
    "same_type",
    "multi_device",
    "mounted_elsewhere",
    "no_fsck",
    "old_kernel",
    "hibernation",
    "no_uuid",
    "twice",
    "edited",
    "other",
];

/// A problem or a note: its code, today's text, and the fields about its
/// subject (`disk`, `target`, `name`, ...), in the order they were given.
#[derive(Clone, PartialEq)]
pub struct Coded<C: Code> {
    pub code: C,
    pub text: String,
    pub fields: Vec<(String, Value)>,
}

pub type Problem = Coded<ProblemCode>;
pub type Note = Coded<NoteCode>;

impl<C: Code> Coded<C> {
    pub fn new(code: C, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
            fields: Vec::new(),
        }
    }

    /// Adds the subject field KEY (replacing one given before, in its place).
    pub fn with(mut self, key: &str, v: impl Into<Value>) -> Self {
        let v = v.into();
        match self.fields.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => *old = v,
            None => self.fields.push((key.to_string(), v)),
        }
        self
    }

    pub fn field(&self, key: &str) -> Option<&Value> {
        self.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn str_field(&self, key: &str) -> Option<&str> {
        self.field(key)?.as_str()
    }

    /// `{"code", "text", fields...}`, as the documents carry it.
    pub fn to_json(&self) -> Value {
        let mut o = Obj::new()
            .set("code", self.code.as_str())
            .set("text", self.text.as_str());
        for (k, v) in &self.fields {
            o.put(k, v.clone());
        }
        o.build()
    }

    /// `to_json`'s object read back (a plain string is an `other`, as
    /// before codes); a code this bko-holt doesn't know is `other` too.
    /// None without a text.
    pub fn from_json(v: &Value) -> Option<Self> {
        // autorewritten
        if let Some(text) = v.as_str() {
            return Some(text.into());
        }
        let text = v.get_str("text")?;
        let code = v.get_str("code").and_then(C::parse).unwrap_or(C::OTHER);
        let mut coded = Self::new(code, text);
        for (k, v) in v.as_object()? {
            if k != "code" && k != "text" {
                coded = coded.with(k, v.clone());
            }
        }
        Some(coded)
    }
}

/// The text alone, byte for byte: a width or a precision changes nothing.
impl<C: Code> fmt::Display for Coded<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// As the text's: what a test's `{:?}` of a list of problems has always
/// shown.
impl<C: Code> fmt::Debug for Coded<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.text, f)
    }
}

impl<C: Code> std::ops::Deref for Coded<C> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

/// For a slice's `join`.
impl<C: Code> std::borrow::Borrow<str> for Coded<C> {
    fn borrow(&self) -> &str {
        &self.text
    }
}

/// A site not yet coded gives its text alone: an `other`.
macro_rules! from_text {
    ($($text:ty),*) => {$(
        impl<C: Code> From<$text> for Coded<C> {
            fn from(text: $text) -> Self {
                Self::new(C::OTHER, text)
            }
        }
    )*};
}
from_text!(String, &str, &String);

/// Against a plain text, the code and the fields don't count.
macro_rules! equals_text {
    ($($text:ty),*) => {$(
        impl<C: Code> PartialEq<$text> for Coded<C> {
            fn eq(&self, text: &$text) -> bool {
                self.text == *text
            }
        }
    )*};
}
equals_text!(str, &str, String);

/// A list of problems or notes: a Vec that takes a String as readily as a
/// coded one, so a site not yet coded pushes as it always has.
#[derive(Clone, PartialEq)]
pub struct List<C: Code>(pub Vec<Coded<C>>);

pub type Problems = List<ProblemCode>;
pub type Notes = List<NoteCode>;

/// By hand: a derive would ask for a default code.
impl<C: Code> Default for List<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: Code> List<C> {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, x: impl Into<Coded<C>>) {
        self.0.push(x.into());
    }

    pub fn extend<T: Into<Coded<C>>>(&mut self, it: impl IntoIterator<Item = T>) {
        self.0.extend(it.into_iter().map(Into::into));
    }

    /// Whether one of them has the text TEXT.
    pub fn has_text(&self, text: &str) -> bool {
        self.0.iter().any(|x| x.text == text)
    }

    /// `has_text`, for a list's callers that had a `Vec<String>`
    /// (`problems.contains(&text)`).
    pub fn contains(&self, text: &impl AsRef<str>) -> bool {
        self.has_text(text.as_ref())
    }

    pub fn retain(&mut self, f: impl FnMut(&Coded<C>) -> bool) {
        self.0.retain(f);
    }

    /// Their texts, as the lists were before codes.
    pub fn texts(&self) -> Vec<String> {
        self.0.iter().map(|x| x.text.clone()).collect()
    }

    pub fn to_json(&self) -> Value {
        Value::Arr(self.0.iter().map(Coded::to_json).collect())
    }

    /// Whether their texts are exactly TEXTS, in that order.
    fn texts_are<S: AsRef<str>>(&self, texts: &[S]) -> bool {
        let ours = self.0.iter().map(|x| x.text.as_str());
        ours.eq(texts.iter().map(AsRef::as_ref))
    }
}

/// As the Vec's.
impl<C: Code> fmt::Debug for List<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl<C: Code> std::ops::Deref for List<C> {
    type Target = [Coded<C>];
    fn deref(&self) -> &[Coded<C>] {
        &self.0
    }
}

impl<C: Code> IntoIterator for List<C> {
    type Item = Coded<C>;
    type IntoIter = std::vec::IntoIter<Coded<C>>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, C: Code> IntoIterator for &'a List<C> {
    type Item = &'a Coded<C>;
    type IntoIter = std::slice::Iter<'a, Coded<C>>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<C: Code, T: Into<Coded<C>>> FromIterator<T> for List<C> {
    fn from_iter<I: IntoIterator<Item = T>>(it: I) -> Self {
        Self(it.into_iter().map(Into::into).collect())
    }
}

impl<C: Code, T: Into<Coded<C>>> From<Vec<T>> for List<C> {
    fn from(v: Vec<T>) -> Self {
        v.into_iter().collect()
    }
}

impl<C: Code, S: AsRef<str>> PartialEq<Vec<S>> for List<C> {
    fn eq(&self, texts: &Vec<S>) -> bool {
        self.texts_are(texts)
    }
}

impl<C: Code, S: AsRef<str>, const N: usize> PartialEq<[S; N]> for List<C> {
    fn eq(&self, texts: &[S; N]) -> bool {
        self.texts_are(texts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    /// Every code in holt-json.md's tables, in their order, and nothing
    /// else, so the spec and this file can't drift apart.  Read from the
    /// repository's docs/ when the tree has it (a copy of holt/ alone
    /// skips the check, or fails with `BKO_HOLT_NEED_SPEC` set).  All that
    /// needs the spec is in this one test: a gate without docs/ skips it by
    /// its name.
    #[test]
    fn the_spec_lists_every_code() {
        // autorewritten
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/design/holt-json.md");
        let Ok(spec) = std::fs::read_to_string(path) else {
            crate::skip::skip_unless(crate::skip::NEED_SPEC, &format!("{path} isn't here"));
            return;
        };

        let problems = section(&spec, "### Plan problems (exit 4)", "### Notes");
        let ours: Vec<&str> = ProblemCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(first_column(problems), ours);
        assert_eq!(reasons(row(problems, "fit_refused")), FIT_REASONS);
        assert_eq!(reasons(row(problems, "reformat_refused")), REFORMAT_REASONS);
        sizes_fields_are_in(row(problems, "layout_inconsistent"));

        let failures = section(
            &spec,
            "### Failures (`failed.code`, exit 1)",
            "The program's help texts",
        );
        assert_eq!(
            first_column(failures),
            FailureCode::ALL.map(FailureCode::as_str)
        );

        // The notes and the candidates' refusals are in running text.
        let notes = section(&spec, "### Notes", "### Failures");
        for c in NoteCode::ALL {
            assert!(names(notes, c.as_str()), "{c:?} isn't in the notes");
        }
        let refused = section(
            &spec,
            "`refused` is null, or a code and text:",
            "`sizes` has one verdict",
        );
        for c in RefusalCode::ALL {
            assert!(names(refused, c.as_str()), "{c:?} isn't in the refusals");
        }

        sources_refusals_are_in(section(
            &spec,
            "- Refusals, exit 1, everything opened closed again",
            "### `bko-holt-recovery`",
        ));
    }

    /// The spec's text from FROM up to TO.
    fn section<'a>(spec: &'a str, from: &str, to: &str) -> &'a str {
        let start = spec
            .find(from)
            .unwrap_or_else(|| panic!("no {from:?} in holt-json.md"));
        let len = spec[start..]
            .find(to)
            .unwrap_or_else(|| panic!("no {to:?} after {from:?}"));
        &spec[start..start + len]
    }

    /// The code that starts each row of a section's table.
    fn first_column(section: &str) -> Vec<&str> {
        section
            .lines()
            .filter_map(|l| l.strip_prefix("| `")?.split_once('`'))
            .map(|(code, _)| code)
            .collect()
    }

    fn row<'a>(section: &'a str, code: &str) -> &'a str {
        section
            .lines()
            .find(|l| l.starts_with(&format!("| `{code}`")))
            .unwrap_or_else(|| panic!("no {code} row"))
    }

    /// The values a row gives for its field `reason`: what is in backticks,
    /// up to `other`, the last.
    fn reasons(row: &str) -> Vec<&str> {
        let (_, list) = row.split_once("`reason` (").expect("no reasons");
        let (list, _) = list.split_once("`other`").expect("no `other`");
        list.split('`')
            .skip(1)
            .step_by(2)
            .chain(["other"])
            .collect()
    }

    /// Whether TEXT has WORD in backticks.
    fn names(text: &str, word: &str) -> bool {
        text.contains(&format!("`{word}`"))
    }

    /// The string literals that stand right after CALL in SRC.  (One may
    /// start on the next line: rustfmt wraps.)
    fn literals_after<'a>(src: &'a str, call: &'a str) -> impl Iterator<Item = &'a str> {
        src.split(call)
            .skip(1)
            .filter_map(|rest| rest.trim_start().strip_prefix('"')?.split_once('"'))
            .map(|(literal, _)| literal)
    }

    /// Every field sizes.rs gives its problems, whose one code is
    /// `layout_inconsistent`, is in that row (og2 review 2026-12-23).
    fn sizes_fields_are_in(row: &str) {
        // autorewritten
        let (sizes, _) = include_str!("sizes.rs").split_once("#[cfg(test)]").unwrap();
        assert!(
            sizes
                .split("ProblemCode::")
                .skip(1)
                .all(|x| x.starts_with("LayoutInconsistent")),
            "sizes.rs gives another code too: its fields aren't all this row's"
        );
        let fields: Vec<&str> = literals_after(sizes, ".with(").collect();
        // Two it surely gives, or the search finds nothing any more.
        assert!(
            fields.contains(&"dev") && fields.contains(&"last_usable_lba"),
            "{fields:?}"
        );
        for f in fields {
            assert!(
                names(row, f),
                "sizes.rs gives layout_inconsistent the field {f}, not in its row"
            );
        }
    }

    /// `source open` and `close` have no enum of their refusals: a code is
    /// the first thing that each of these calls is given.
    fn sources_refusals_are_in(list: &str) {
        // autorewritten
        let files = [
            include_str!("../source/close.rs"),
            include_str!("../source/deepin.rs"),
            include_str!("../source/extra.rs"),
            include_str!("../source/mod.rs"),
            include_str!("../source/open.rs"),
        ];
        let calls = [
            "refuse(",
            "refuse_dev(",
            "must(",
            "twice(",
            "mount_at(",
            "code: ",
            "\"code\", ",
        ];
        let given: Vec<&str> = files
            .iter()
            .flat_map(|src| calls.iter().flat_map(|call| literals_after(src, call)))
            .collect();
        for code in &given {
            assert!(
                names(list, code),
                "source's {code} isn't in holt-json.md's refusals"
            );
        }
        // Some it surely gives, or the search finds nothing any more.
        for code in ["zimaos", "lvm_failed", "state_unreadable", "btrfs_copies"] {
            assert!(
                given.contains(&code),
                "{code} isn't found in holt/src/source: {given:?}"
            );
        }
    }

    /// Every reason fit.rs and reformat.rs give by name is in their list
    /// (and so in the spec's row, above): a new one can't drift past both.
    #[test]
    fn every_reason_given_is_listed() {
        // autorewritten
        // Only calls of the function itself, not of a method or of another
        // whose name ends the same.
        let given = |src: &'static str, call: &'static str| -> Vec<&str> {
            src.match_indices(call)
                .filter(|(i, _)| {
                    !src[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.')
                })
                .filter_map(|(i, _)| {
                    let args = src[i + call.len()..].trim_start();
                    Some(args.strip_prefix('"')?.split_once('"')?.0)
                })
                .collect()
        };
        let fit = given(include_str!("fit.rs"), "why(");
        let reformat = given(include_str!("reformat.rs"), "refused(");
        assert!(
            fit.len() > 20 && reformat.len() > 10,
            "{fit:?} {reformat:?}"
        );
        for r in fit {
            assert!(
                FIT_REASONS.contains(&r),
                "fit.rs gives {r:?}, not in FIT_REASONS"
            );
        }
        for r in reformat {
            assert!(
                REFORMAT_REASONS.contains(&r),
                "reformat.rs gives {r:?}, not in REFORMAT_REASONS"
            );
        }
    }

    /// A code is its variant's name in snake case, so no two can be swapped;
    /// and `ALL` has each variant once, in the enum's order.
    #[test]
    fn a_code_is_its_variants_name() {
        // autorewritten
        fn snake(variant: &str) -> String {
            let mut s = String::new();
            for c in variant.chars() {
                if c.is_uppercase() && !s.is_empty() {
                    s.push('_');
                }
                s.push(c.to_ascii_lowercase());
            }
            s
        }
        macro_rules! check {
            ($($codes:ident)*) => {$(
                for (i, c) in $codes::ALL.iter().enumerate() {
                    assert_eq!(c.as_str(), snake(&format!("{c:?}")));
                    assert_eq!(*c as usize, i, "{c:?}'s place in ALL");
                }
            )*};
        }
        check!(ProblemCode NoteCode RefusalCode FailureCode);
    }

    #[test]
    fn a_code_is_known_by_its_exact_spelling() {
        // autorewritten
        for c in ProblemCode::ALL {
            assert_eq!(ProblemCode::parse(c.as_str()), Some(*c));
        }
        for c in NoteCode::ALL {
            assert_eq!(NoteCode::parse(c.as_str()), Some(*c));
        }
        for s in [
            "",
            "nope",
            "Not_Blank",
            "not_blank ",
            "not_blan",
            "NotBlank",
        ] {
            assert_eq!(ProblemCode::parse(s), None, "{s:?}");
        }
        // A problem's code isn't a note's.
        assert_eq!(NoteCode::parse("not_blank"), None);
    }

    fn not_blank() -> Problem {
        Problem::new(
            ProblemCode::NotBlank,
            "vda -> /dev/vdb: the target isn't blank (ext4); give --erase /dev/vdb to wipe it",
        )
        .with("disk", "vda")
        .with("target", "vdb")
    }

    #[test]
    fn text_is_the_display() {
        let p = not_blank();
        assert_eq!(p.to_string(), p.text);
        assert_eq!(format!("{p:?}"), format!("{:?}", p.text));
        assert!(p.contains("isn't blank") && p.starts_with("vda ->"));
        // No padding and no cutting, whatever the format asks for.
        let ab = Problem::from("ab");
        assert_eq!(format!("{ab:>5}|{ab:<5}|{ab:.1}"), "ab|ab|ab");
    }

    #[test]
    fn a_plain_text_is_an_other() {
        // autorewritten
        let text = String::from("x 1");
        for p in [
            Problem::from("x 1"),
            Problem::from(&text),
            Problem::from(text),
        ] {
            assert_eq!((p.code, p.text.as_str()), (ProblemCode::Other, "x 1"));
            assert!(p.fields.is_empty());
        }
        assert_eq!(Note::from("a note").code, NoteCode::Other);
    }

    /// Two problems are equal in all they have; a problem and a text, in the
    /// whole text.
    #[test]
    fn equality() {
        // autorewritten
        let on_vda = |code, text: &str| Problem::new(code, text).with("disk", "vda");
        let p = on_vda(ProblemCode::NotRoot, "two");
        assert_eq!(p, on_vda(ProblemCode::NotRoot, "two"));
        assert_ne!(p, on_vda(ProblemCode::Other, "two"));
        assert_ne!(p, on_vda(ProblemCode::NotRoot, "2"));
        assert_ne!(p, Problem::new(ProblemCode::NotRoot, "two"));

        for (text, same) in [
            ("two", true),
            ("tw", false),
            ("wo", false),
            ("two ", false),
            ("Two", false),
            ("", false),
        ] {
            let owned = text.to_string();
            assert_eq!(p == *text, same, "{text:?}");
            assert_eq!(p == text, same, "{text:?}");
            assert_eq!(p == owned, same, "{text:?}");
        }
    }

    #[test]
    fn a_field_given_again_is_replaced_in_its_place() {
        let p = not_blank().with("disk", "vdc").with("bytes", 5_u64);
        let keys: Vec<&str> = p.fields.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["disk", "target", "bytes"]);
        assert_eq!(p.str_field("disk"), Some("vdc"));
        assert_eq!(p.field("bytes").and_then(Value::as_u64), Some(5));
        // Not a string, and not there.
        assert_eq!(p.str_field("bytes"), None);
        assert!(p.field("dis").is_none());
    }

    #[test]
    fn to_json_puts_the_fields_after_code_and_text() {
        // autorewritten
        assert_eq!(
            not_blank().to_json().compact(),
            r#"{"code":"not_blank","text":"vda -> /dev/vdb: the target isn't blank (ext4); give --erase /dev/vdb to wipe it","disk":"vda","target":"vdb"}"#
        );
        // A field of one of those two names takes its place: no key is there
        // twice.
        let odd = Note::from("t")
            .with("a", 1_u64)
            .with("text", "mine")
            .with("code", "c");
        assert_eq!(
            odd.to_json().compact(),
            r#"{"code":"c","text":"mine","a":1}"#
        );
        let list = Notes::from(vec!["one", "two"]);
        assert_eq!(
            list.to_json().compact(),
            r#"[{"code":"other","text":"one"},{"code":"other","text":"two"}]"#
        );
    }

    /// Through JSON and back, as --reformat's findings travel.
    #[test]
    fn what_to_json_wrote_is_read_back() {
        // autorewritten
        let p = not_blank();
        assert_eq!(Problem::from_json(&p.to_json()), Some(p));

        let back = |json: &str| Problem::from_json(&parse(json).unwrap());
        assert_eq!(back(r#""plain""#), Some("plain".into()));
        assert_eq!(back(r#""""#), Some("".into()));

        // No code, or none that this bko-holt knows: `other`, and the rest
        // is kept.
        let other = Problem::from("t").with("disk", "vda");
        for json in [
            r#"{"code": "from_the_future", "text": "t", "disk": "vda"}"#,
            r#"{"code": 7, "text": "t", "disk": "vda"}"#,
            r#"{"disk": "vda", "text": "t"}"#,
        ] {
            assert_eq!(back(json), Some(other.clone()), "{json}");
        }

        // Without a text it is no problem at all.
        for json in [
            "{}",
            "[]",
            "null",
            "5",
            r#"["t"]"#,
            r#"{"code": "not_root"}"#,
            r#"{"code": "not_root", "text": 5}"#,
        ] {
            assert_eq!(back(json), None, "{json}");
        }
    }

    /// Of a key that is there twice, the first `code` and `text` count, and
    /// the last of any other, in the first one's place.
    #[test]
    fn a_key_there_twice_in_json() {
        // autorewritten
        let twice = |kv: &[(&str, &str)]| {
            let kv = kv.iter().map(|(k, v)| ((*k).to_string(), Value::from(*v)));
            Problem::from_json(&Value::Obj(kv.collect()))
        };
        assert_eq!(
            twice(&[
                ("a", "1"),
                ("code", "not_root"),
                ("text", "t"),
                ("b", "2"),
                ("a", "3"),
                ("code", "held"),
                ("text", "u"),
            ]),
            Some(
                Problem::new(ProblemCode::NotRoot, "t")
                    .with("a", "3")
                    .with("b", "2")
            )
        );
    }

    #[test]
    fn lists_take_strings_and_coded_alike() {
        // autorewritten
        let mut l = Problems::new();
        assert_eq!(l, Problems::default());
        l.push("one".to_string());
        l.push(Problem::new(ProblemCode::NotRoot, "two"));
        l.extend(vec!["three".to_string()]);
        l.extend(Problems::from(vec!["four"]).iter().cloned());
        l.extend(None::<Problem>);
        assert_eq!(l, vec!["one", "two", "three", "four"]);
        assert_eq!(l.len(), 4);
        assert_eq!(l.join("; "), "one; two; three; four");
        assert_eq!(
            l.iter().map(|p| p.code.as_str()).collect::<Vec<_>>(),
            ["other", "not_root", "other", "other"]
        );
        l.retain(|p| p.code == ProblemCode::Other);
        assert_eq!(l.texts(), vec!["one", "three", "four"]);

        // One that is there twice stays twice.
        let mut l: Problems = ["b", "a", "b"].into_iter().collect();
        l.extend(["a"]);
        l.push("a");
        assert_eq!(l, ["b", "a", "b", "a", "a"]);
        assert_eq!((&l).into_iter().count(), 5);
        assert_eq!(l.into_iter().map(|p| p.text).collect::<String>(), "babaa");
    }

    #[test]
    fn a_list_is_debugged_as_its_texts() {
        let l = Problems::from(vec!["one", "t\"wo"]);
        assert_eq!(format!("{l:?}"), r#"["one", "t\"wo"]"#);
        assert_eq!(format!("{l:#?}"), "[\n    \"one\",\n    \"t\\\"wo\",\n]");
    }

    #[test]
    fn a_list_has_whole_texts_only() {
        let l = Problems::from(vec!["one", "two"]);
        assert!(l.has_text("two") && l.contains(&"two") && l.contains(&"two".to_string()));
        for part in ["tw", "wo", "", "two "] {
            assert!(!l.has_text(part) && !l.contains(&part), "{part:?}");
        }
    }

    /// The same texts in the same order, and as many of them.
    #[test]
    fn a_list_equals_its_texts() {
        // autorewritten
        let l = Problems::from(vec!["one", "two"]);
        assert!(l == ["one", "two"] && l == vec!["one", "two"]);
        assert!(l != ["one"] && l != vec!["one"]);
        assert!(l != ["one", "two", "three"] && l != vec!["one", "two", "three"]);
        assert!(l != ["two", "one"] && l != vec!["two", "one"]);
        assert!(l != ["one", "tw"] && l != vec!["one", "tw"]);
        // Two lists are compared with their codes too.
        let coded = Problems::from(vec![
            Problem::new(ProblemCode::NotRoot, "one"),
            Problem::from("two"),
        ]);
        assert_ne!(l, coded);
    }
}
