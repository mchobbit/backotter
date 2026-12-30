//! What a run has to say at its end: everything that isn't as the backup
//! has it (`incomplete`), and what the user should know but nothing is
//! wrong with (`notes`).  `render` prints it.

use crate::entry::RelPath;

// `cli::main`'s answers.  holt's numbers where the meaning is the same.

pub const EXIT_OK: u8 = 0;
/// Writing began and couldn't go on: the tree is not usable as it is.
pub const EXIT_FAILED: u8 = 1;
pub const EXIT_BAD_ARGS: u8 = 2;
/// Refused before anything was written.
pub const EXIT_REFUSED: u8 = 3;
/// It ran to its end, and something is missing or not as in the backup
/// (`check`: something is damaged).
pub const EXIT_INCOMPLETE: u8 = 4;
/// `check --layout`: the files don't fit, or that isn't certain, whatever else it found.
/// 5 and 6 are `bko-holt load`'s, whose commands stand on the same page.
pub const EXIT_NO_ROOM: u8 = 7;

/// Why something is on the report.  The names are the JSON's codes: one,
/// once published, keeps its meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Code {
    // Reasons for `incomplete`.
    /// The archive can't be read past a point.
    SetDamaged,
    /// Listed for a damaged set, after the damage.
    AfterDamage,
    /// Listed for a whole set, and not in it.
    NotInSet,
    /// A line of a file list that isn't a path: a name with a newline.
    NewlineName,
    /// A file's data are damaged or cut short.  What could be read is kept.
    DataDamaged,
    /// The data are whole but not the file's MD5 or length.
    Mismatch,
    /// `biggielist.txt` has it, the slices don't.
    BigFileMissing,
    /// A raw partition image (`-x`): never written.
    PartitionImage,
    /// A name that can't be made below the target.
    BadName,
    /// A member of a kind that isn't restored (afio's control files).
    Unsupported,
    /// The target's kernel or file system refused it.
    NotCreated,
    /// A hard link whose first name isn't there.
    LinkTarget,
    /// Something of another type was in its place.
    TypeConflict,
    Owner,
    Mode,
    Times,
    Xattr,
    Acl,
    /// An ACL names a user or group the restored system doesn't have.
    UnknownName,
    /// Attributes for a path that wasn't restored.
    NoSuchPath,
    /// An attribute list is damaged, or missing where others exist.
    ListDamaged,

    // Reasons for `notes`.
    /// Names of one file in several sets came back as separate files.
    SplitLink,
    /// The backup holds a path twice; the later one is there.
    Repeated,
    /// Given holes, since it had them on the source.
    MadeSparse,
    /// Has a swap signature: written without holes.
    SwapFile,
    /// Zeros after the data: it changed while Mondo read it.
    ChangedInBackup,
    /// Below `/dev` and gone by the time Mondo came to it.
    DeviceGone,
    /// A directory the backup doesn't hold, made for what is in it.
    ParentMade,
    /// The target's file system keeps no owner, mode or exact time (FAT).
    FileSystemLimit,
    /// A name in an ACL list and the archive's number disagree.
    OwnerNameDiffers,
    /// The records disagree with the media in a way that does no harm.
    Records,
    /// What the backup holds without a checksum: damage there can't be seen.
    NoChecksum,
    /// The backup has the files of the EFI system partition twice, and this is the
    /// second copy.
    EspTwice,
    /// The files may not fit into the target: too close to say.  Only of a dry run,
    /// for after a real one it is known.
    LittleRoom,
}

impl Code {
    pub const fn name(self) -> &'static str {
        // autoreviewed: original kept
        match self {
            Self::SetDamaged => "set_damaged",
            Self::AfterDamage => "after_damage",
            Self::NotInSet => "not_in_set",
            Self::NewlineName => "newline_name",
            Self::DataDamaged => "data_damaged",
            Self::Mismatch => "mismatch",
            Self::BigFileMissing => "big_file_missing",
            Self::PartitionImage => "partition_image",
            Self::BadName => "bad_name",
            Self::Unsupported => "unsupported",
            Self::NotCreated => "not_created",
            Self::LinkTarget => "link_target",
            Self::TypeConflict => "type_conflict",
            Self::Owner => "owner",
            Self::Mode => "mode",
            Self::Times => "times",
            Self::Xattr => "xattr",
            Self::Acl => "acl",
            Self::UnknownName => "unknown_name",
            Self::NoSuchPath => "no_such_path",
            Self::ListDamaged => "list_damaged",
            Self::SplitLink => "split_link",
            Self::Repeated => "repeated",
            Self::MadeSparse => "made_sparse",
            Self::SwapFile => "swap_file",
            Self::ChangedInBackup => "changed_in_backup",
            Self::DeviceGone => "device_gone",
            Self::ParentMade => "parent_made",
            Self::FileSystemLimit => "file_system_limit",
            Self::OwnerNameDiffers => "owner_name_differs",
            Self::Records => "records",
            Self::NoChecksum => "no_checksum",
            Self::EspTwice => "esp_twice",
            Self::LittleRoom => "little_room",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub code: Code,
    /// The path's own bytes, with no leading slash; `None` where it's about
    /// a set or a list as a whole.
    pub path: Option<Vec<u8>>,
    pub text: String,
    pub set: Option<u32>,
}

impl Item {
    pub fn about(code: Code, path: &[u8], text: impl Into<String>) -> Self {
        Self {
            path: Some(path.to_vec()),
            ..Self::general(code, text)
        }
    }

    pub fn general(code: Code, text: impl Into<String>) -> Self {
        Self {
            code,
            path: None,
            text: text.into(),
            set: None,
        }
    }

    #[must_use]
    pub fn in_set(mut self, n: u32) -> Self {
        self.set = Some(n);
        self
    }

    /// PATH is another name of FIRST, about which there is an item with
    /// CODE: what is wrong with one name of a file is wrong with all.
    pub fn same_file(code: Code, path: &RelPath, first: &RelPath) -> Self {
        let text = format!(
            "it is the same file as {}, which has this on the report",
            first.show()
        );
        Self::about(code, path.bytes(), text)
    }

    fn cost(&self) -> usize {
        size_of::<Self>() + self.text.len() + self.path.as_ref().map_or(0, Vec::len)
    }
}

/// The most each list holds, as `Item::cost` counts it; spare capacity comes
/// on top.  A hostile backup could otherwise fill the memory with failures;
/// what doesn't fit is only counted, and the report says so.
pub const LIST_MAX: usize = 128 << 20;

#[derive(Debug, Default)]
pub struct List {
    items: Vec<Item>,
    /// The sum of the items' `cost()`, never over `LIST_MAX`.
    cost: usize,
    /// How many didn't fit.
    unlisted: u64,
}

impl List {
    fn push(&mut self, item: Item) {
        let cost = self.cost.saturating_add(item.cost());
        if cost > LIST_MAX {
            self.unlisted += 1;
        } else {
            self.cost = cost;
            self.items.push(item);
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn unlisted(&self) -> u64 {
        self.unlisted
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.unlisted == 0
    }
}

/// What was restored (`check`: read).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub sets: u64,
    pub files: u64,
    pub big_files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    pub hard_links: u64,
    pub devices: u64,
    /// FIFOs and sockets.
    pub specials: u64,
    pub xattrs: u64,
    pub acls: u64,
    /// The files' own bytes, holes included.
    pub bytes: u64,
    /// The files with data no checksum covers, and those data's bytes.
    pub unsummed: u64,
    pub unsummed_bytes: u64,
}

impl Counts {
    /// A file's data, LEN bytes of them.
    pub fn data(&mut self, len: u64, unsummed: bool) {
        self.bytes = self.bytes.saturating_add(len);
        if unsummed {
            self.unsummed += 1;
            self.unsummed_bytes = self.unsummed_bytes.saturating_add(len);
        }
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub counts: Counts,
    /// The set being worked on: given to each item that names none, so the
    /// writer needn't know about sets.
    pub set: Option<u32>,
    incomplete: List,
    notes: List,
}

impl Report {
    pub fn incomplete(&mut self, mut item: Item) {
        item.set = item.set.or(self.set);
        self.incomplete.push(item);
    }

    pub fn note(&mut self, mut item: Item) {
        item.set = item.set.or(self.set);
        self.notes.push(item);
    }

    pub fn incomplete_list(&self) -> &List {
        &self.incomplete
    }

    pub fn note_list(&self) -> &List {
        &self.notes
    }

    /// The kinds of loss listed since there were BEFORE of them, each once.
    pub fn codes_since(&self, before: usize) -> Vec<Code> {
        let new = self.incomplete.items.iter().skip(before);
        let mut codes: Vec<Code> = new.map(|i| i.code).collect();
        codes.sort_unstable();
        codes.dedup();
        codes
    }

    /// The status of a run that got to its end.  `check --layout` answers
    /// `EXIT_NO_ROOM` instead where the files may not fit: that isn't known here.
    pub fn exit(&self) -> u8 {
        if self.incomplete.is_empty() {
            EXIT_OK
        } else {
            EXIT_INCOMPLETE
        }
    }
}

/// Why nothing was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The JSON error document's code, `snake_case`.
    pub code: &'static str,
    pub text: String,
}

impl Refusal {
    pub fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &[u8]) -> RelPath {
        RelPath::clean(name).unwrap()
    }

    #[test]
    fn the_exit_numbers_are_the_documented_ones() {
        assert_eq!((EXIT_OK, EXIT_FAILED, EXIT_BAD_ARGS), (0, 1, 2));
        assert_eq!((EXIT_REFUSED, EXIT_INCOMPLETE, EXIT_NO_ROOM), (3, 4, 7));
    }

    /// Written out, for a published name must not follow a variant's new one.
    #[test]
    fn the_codes_keep_their_names_and_their_order() {
        // autorewritten
        let all = [
            (Code::SetDamaged, "set_damaged"),
            (Code::AfterDamage, "after_damage"),
            (Code::NotInSet, "not_in_set"),
            (Code::NewlineName, "newline_name"),
            (Code::DataDamaged, "data_damaged"),
            (Code::Mismatch, "mismatch"),
            (Code::BigFileMissing, "big_file_missing"),
            (Code::PartitionImage, "partition_image"),
            (Code::BadName, "bad_name"),
            (Code::Unsupported, "unsupported"),
            (Code::NotCreated, "not_created"),
            (Code::LinkTarget, "link_target"),
            (Code::TypeConflict, "type_conflict"),
            (Code::Owner, "owner"),
            (Code::Mode, "mode"),
            (Code::Times, "times"),
            (Code::Xattr, "xattr"),
            (Code::Acl, "acl"),
            (Code::UnknownName, "unknown_name"),
            (Code::NoSuchPath, "no_such_path"),
            (Code::ListDamaged, "list_damaged"),
            (Code::SplitLink, "split_link"),
            (Code::Repeated, "repeated"),
            (Code::MadeSparse, "made_sparse"),
            (Code::SwapFile, "swap_file"),
            (Code::ChangedInBackup, "changed_in_backup"),
            (Code::DeviceGone, "device_gone"),
            (Code::ParentMade, "parent_made"),
            (Code::FileSystemLimit, "file_system_limit"),
            (Code::OwnerNameDiffers, "owner_name_differs"),
            (Code::Records, "records"),
            (Code::NoChecksum, "no_checksum"),
            (Code::EspTwice, "esp_twice"),
            (Code::LittleRoom, "little_room"),
        ];
        for (place, (code, name)) in all.into_iter().enumerate() {
            assert_eq!((code as usize, code.name()), (place, name));
        }
        assert!(all.is_sorted_by(|(a, _), (b, _)| a < b));
    }

    #[test]
    fn an_item_holds_what_it_was_made_of() {
        // autorewritten
        let text = " why\nnot ";
        let general = Item::general(Code::Records, text);
        let want = Item {
            code: Code::Records,
            path: None,
            text: text.into(),
            set: None,
        };
        assert_eq!(general, want);

        // A path may be longer than the 255 bytes of a name.
        let path = b"/a\xff".repeat(100);
        let about = Item::about(Code::Owner, &path, text);
        let want = Item {
            code: Code::Owner,
            path: Some(path),
            ..want
        };
        assert_eq!(about, want);
        // The root's path is empty, and still a path.
        assert_eq!(Item::about(Code::Owner, b"", "").path, Some(vec![]));

        let moved = about.in_set(0).in_set(u32::MAX);
        let want = Item {
            set: Some(u32::MAX),
            ..want
        };
        assert_eq!(moved, want);
    }

    #[test]
    fn another_name_of_a_file_points_to_the_first() {
        let item = Item::same_file(Code::Acl, &path(b"b\n"), &path(b"d/a\n"));
        let text = r"it is the same file as /d/a\012, which has this on the report";
        assert_eq!(item, Item::about(Code::Acl, b"b\n", text));
    }

    /// The first item leaves room for two bare ones and five bytes.
    #[test]
    fn a_list_is_filled_to_the_last_byte() {
        // autorewritten
        assert_eq!(LIST_MAX, 134_217_728);
        let bare = size_of::<Item>();
        let mut list = List::default();
        assert!(list.is_empty());
        let most = "x".repeat(LIST_MAX - 3 * bare - 5);
        list.push(Item::general(Code::NotInSet, most));
        assert_eq!((list.items().len(), list.unlisted()), (1, 0));
        assert!(!list.is_empty());

        // One byte too long, by its path; it takes no room from the next.
        list.push(Item::about(Code::Mode, &vec![b'p'; bare + 3], "xé"));
        assert_eq!((list.items().len(), list.unlisted()), (1, 1));

        // The last fills it up: only lengths count, not capacities.
        let last = [
            Item::about(Code::Owner, b"abc", "xy"),
            Item {
                path: Some(Vec::with_capacity(9)),
                ..Item::general(Code::Times, String::with_capacity(9))
            },
        ];
        let want = last.clone();
        for item in last {
            list.push(item);
        }
        list.push(Item::general(Code::Xattr, ""));
        assert_eq!(list.items()[1..], want);
        assert_eq!(list.unlisted(), 2);

        // No sum of costs, however big, wraps round to a small one.
        list.cost = usize::MAX;
        list.push(Item::general(Code::Xattr, ""));
        assert_eq!(list.unlisted(), 3);
    }

    #[test]
    fn a_list_takes_any_number_of_items_that_fit() {
        let most = LIST_MAX / size_of::<Item>();
        let mut list = List::default();
        for _ in 0..=most {
            list.push(Item::general(Code::Owner, ""));
        }
        assert_eq!((list.items().len(), list.unlisted()), (most, 1));
    }

    #[test]
    fn a_loss_that_no_longer_fits_the_list_still_counts() {
        let mut r = Report::default();
        r.incomplete(Item::general(Code::NotInSet, "x".repeat(LIST_MAX)));
        let list = r.incomplete_list();
        assert_eq!((list.items(), list.unlisted()), (&[][..], 1));
        assert!(!list.is_empty());
        assert_eq!(r.exit(), EXIT_INCOMPLETE);
    }

    #[test]
    fn a_note_leaves_the_restore_complete_and_a_loss_does_not() {
        // autorewritten
        let mut r = Report::default();
        assert_eq!(r.exit(), EXIT_OK);
        r.note(Item::general(Code::SplitLink, "x"));
        assert_eq!(r.exit(), EXIT_OK);
        // One that doesn't fit its list is still only a note.
        r.note(Item::general(Code::SplitLink, "x".repeat(LIST_MAX)));
        assert_eq!(r.note_list().unlisted(), 1);
        assert_eq!(r.exit(), EXIT_OK);
        assert!(r.incomplete_list().is_empty());
        r.incomplete(Item::general(Code::Xattr, "x"));
        assert_eq!(r.exit(), EXIT_INCOMPLETE);
        assert_eq!(r.note_list().items().len(), 1);
    }

    #[test]
    fn an_item_that_names_no_set_gets_the_one_at_work() {
        // autorewritten
        let item = |text| Item::general(Code::Records, text);
        let mut r = Report::default();
        assert_eq!(r.set, None);
        for set in [None, Some(4), Some(0)] {
            r.set = set;
            r.incomplete(item("loss"));
            r.incomplete(item("loss").in_set(3));
            r.note(item("note"));
            r.note(item("note").in_set(0));
            assert_eq!(r.set, set);
        }
        let loss = [None, Some(3), Some(4), Some(3), Some(0), Some(3)].map(|set| Item {
            set,
            ..item("loss")
        });
        let note = [None, Some(0), Some(4), Some(0), Some(0), Some(0)].map(|set| Item {
            set,
            ..item("note")
        });
        assert_eq!(r.incomplete_list().items(), loss);
        assert_eq!(r.note_list().items(), note);
    }

    #[test]
    fn the_codes_since_a_place_are_sorted_and_each_there_once() {
        // autorewritten
        let mut r = Report::default();
        for code in [Code::Mode, Code::Xattr, Code::SetDamaged, Code::Xattr] {
            r.incomplete(Item::general(code, "x"));
            r.note(Item::general(Code::Records, "x"));
        }
        for (before, want) in [
            (0, &[Code::SetDamaged, Code::Mode, Code::Xattr][..]),
            (1, &[Code::SetDamaged, Code::Xattr]),
            (3, &[Code::Xattr]),
            (4, &[]),
            (5, &[]),
            (usize::MAX, &[]),
        ] {
            assert_eq!(r.codes_since(before), want, "{before}");
        }
    }

    #[test]
    fn only_data_without_a_checksum_count_as_unsummed() {
        // autorewritten
        let mut counts = Counts::default();
        counts.data(5, false);
        counts.data(2, true);
        counts.data(0, true);
        let mut want = Counts {
            bytes: 7,
            unsummed: 2,
            unsummed_bytes: 2,
            ..Counts::default()
        };
        assert_eq!(counts, want);

        // A sparse file may claim any length.
        counts.data(u64::MAX - 1, true);
        want.bytes = u64::MAX;
        want.unsummed = 3;
        want.unsummed_bytes = u64::MAX;
        assert_eq!(counts, want);
    }

    // The bytes stop at the most a u64 holds; the plain counts are not
    // expected to get there, and a debug build says so if one does.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "attempt to add with overflow")]
    fn one_file_too_many_for_the_count_is_a_bug() {
        let mut c = Counts {
            unsummed: u64::MAX,
            ..Counts::default()
        };
        c.data(0, true);
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "attempt to add with overflow")]
    fn one_item_too_many_for_the_count_is_a_bug() {
        let mut l = List {
            cost: LIST_MAX,
            unlisted: u64::MAX,
            ..List::default()
        };
        l.push(Item::general(Code::Owner, ""));
    }

    #[test]
    fn a_refusal_holds_its_code_and_text() {
        let want = Refusal {
            code: "target",
            text: "\"why\"\n".into(),
        };
        assert_eq!(Refusal::new("target", "\"why\"\n"), want);
    }

    #[test]
    fn debug_shows_the_fields_in_their_order() {
        // autorewritten
        let mut r = Report {
            set: Some(4),
            ..Report::default()
        };
        r.incomplete(Item::about(Code::BadName, b"ab", "why"));
        r.note(Item::general(Code::Records, "odd!"));
        let (loss, note) = (size_of::<Item>() + 5, size_of::<Item>() + 4);
        let want = format!(
            "Report {{ counts: Counts {{ sets: 0, files: 0, big_files: 0, dirs: 0, symlinks: 0, \
             hard_links: 0, devices: 0, specials: 0, xattrs: 0, acls: 0, bytes: 0, unsummed: 0, \
             unsummed_bytes: 0 }}, set: Some(4), \
             incomplete: List {{ items: [Item {{ code: BadName, path: Some([97, 98]), \
             text: \"why\", set: Some(4) }}], cost: {loss}, unlisted: 0 }}, \
             notes: List {{ items: [Item {{ code: Records, path: None, \
             text: \"odd!\", set: Some(4) }}], cost: {note}, unlisted: 0 }} }}"
        );
        assert_eq!(format!("{r:?}"), want);

        let refusal = Refusal::new("target", "x");
        let want = r#"Refusal { code: "target", text: "x" }"#;
        assert_eq!(format!("{refusal:?}"), want);
    }
}
