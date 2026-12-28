//! From facts and answers to a layout: the order of it all, the answers, and
//! what the deciding parts share.

use super::btrfs::Tree;
use super::disks::Disk;
use super::facts::Facts;
use super::fs::Content;
use super::refuse::{self, Family};
use super::volumes::{self, Volumes};
use super::{
    Answers, Bad, Fault, Found, Level, Need, NotUnderstood, Note, Open, OpenKind, Origin, Stop,
    Whence, assemble, boot, disks, fs, grade, homes, left, nolog, refs, room, system, unknown,
    verify,
};
use crate::entry::show;
use crate::json::Value;
use crate::report::Refusal;
use crate::sha256;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// What the deciding parts say beside their values.
#[derive(Debug, Clone, Default)]
pub struct Marks {
    pub values: Vec<Origin>,
    pub open: Vec<Open>,
    pub notes: Vec<Note>,
    /// Collected, so that all are asked for at once.
    pub needs: Vec<Need>,
    /// The disks and volume groups that aren't made, and which open point says
    /// so.  None does where the user has said it himself.
    pub(super) away: BTreeMap<String, Option<usize>>,
}

/// The words of an open point.
#[derive(Debug, Clone, Default)]
pub(super) struct Words {
    pub what: String,
    pub why: String,
    pub risk: String,
    /// `NAME=VALUE` for `--set`, where there is one.
    pub change: Vec<String>,
    /// Where it isn't the usual one of its code.
    pub level: Option<Level>,
}

/// The level of every code: docs/design/mondo-testing.md, "The levels of
/// today's codes".  The tests hold each to its text.
pub(super) const LEVELS: [(&str, Level); 58] = [
    ("ext_inodes", Level::Stop),
    ("lvm_layout", Level::Stop),
    ("lvm_unchecked", Level::Stop),
    ("disk_size", Level::Stop),
    ("not_mounted", Level::Stop),
    ("may_not_fit", Level::Stop),
    ("system_unproven", Level::Start),
    ("ext_features", Level::Start),
    ("xfs_features", Level::Start),
    ("btrfs_features", Level::Start),
    // Better where the restored system says itself which one it means: `btrfs::default`.
    ("btrfs_default", Level::Start),
    ("f2fs_features", Level::Start),
    ("nilfs2_features", Level::Start),
    ("fat_bits", Level::Start),
    ("fs_uuid", Level::Start),
    ("boot_disk", Level::Start),
    ("efi_entry", Level::Start),
    ("efi_fallback", Level::Start),
    ("generator", Level::Start),
    ("table", Level::Start),
    ("sector_size", Level::Start),
    ("types", Level::Start),
    ("bios_boot", Level::Start),
    ("bootable", Level::Start),
    ("hardware_name", Level::Start),
    ("device_name", Level::Start),
    ("mount_missing", Level::Start),
    ("os_release_copy", Level::Start),
    ("os_answered", Level::Start),
    ("no_labels", Level::Start),
    ("fstab_differs", Level::Start),
    ("kernel_missing", Level::Start),
    ("no_entries", Level::Start),
    ("efi_shim", Level::Start),
    ("efi_grub", Level::Start),
    // Worse for a size: `risk`.
    ("overruled", Level::Start),
    ("starts", Level::Loss),
    // Worse for the boot menu's: `btrfs::say_loaders`.
    ("subvolume_differs", Level::Loss),
    ("btrfs_devices", Level::Loss),
    ("btrfs_lost", Level::Loss),
    ("swap_file", Level::Loss),
    ("nilfs2_checkpoints", Level::Loss),
    // Worse where the restored system would wait for it: `refs::not_made`.  As
    // `mount_missing` is better where it doesn't, but files are concerned.
    ("disk_left_out", Level::Loss),
    ("mount_empty", Level::Loss),
    // Worse without what a system starts with: `left::part`.
    ("part_saved", Level::Loss),
    ("empty_partition", Level::Loss),
    ("empty_lv", Level::Loss),
    ("efi_fallback_owner", Level::Loss),
    ("encrypted_home", Level::Loss),
    ("btrfs_names", Level::Differs),
    ("grub_env", Level::Differs),
    ("lvm_uuids", Level::Differs),
    ("lvm_start", Level::Differs),
    ("running_kernel", Level::Differs),
    ("not_known", Level::Differs),
    // Worse where a PARTUUID is made from it: `nolog::guesses`.
    ("disk_id", Level::Differs),
    ("much_kept", Level::Differs),
    ("not_understood", Level::Differs),
];

/// The source of a value that no record has and that nothing refers to.
pub(super) const MADE_UP: &str = "made up";
/// That of what isn't known at all.  The page leaves it out.
pub(super) const NO_RECORD: &str = "no record";

/// One that isn't in the table is as bad as can be.
fn level(code: &str) -> Level {
    let row = LEVELS.iter().find(|(c, _)| *c == code);
    row.map_or(Level::Stop, |(_, level)| *level)
}

impl Marks {
    pub(super) fn value(&mut self, path: String, from: Whence, source: &str) {
        self.checked(path, from, source, &[]);
    }

    pub(super) fn checked(
        &mut self,
        path: String,
        from: Whence,
        source: &str,
        by: &[&'static str],
    ) {
        // autorewritten
        self.values.push(Origin {
            path,
            from,
            source: source.into(),
            checked_by: by.to_vec(),
        });
    }

    /// A guess at PATHS, which get their entry among the values too.
    pub(super) fn guess(
        &mut self,
        code: &'static str,
        paths: Vec<String>,
        (from, source): (Whence, &str),
        words: Words,
    ) {
        // autorewritten
        for path in &paths {
            self.value(path.clone(), from, source);
        }
        self.open(code, OpenKind::Guess, paths, (from, source), words);
    }

    pub(super) fn left_out(
        &mut self,
        code: &'static str,
        paths: Vec<String>,
        (from, source): (Whence, &str),
        words: Words,
    ) {
        self.open(code, OpenKind::LeftOut, paths, (from, source), words);
    }

    pub(super) fn open(
        &mut self,
        code: &'static str,
        kind: OpenKind,
        paths: Vec<String>,
        (from, source): (Whence, &str),
        words: Words,
    ) {
        // autorewritten
        self.open.push(Open {
            code,
            level: words.level.unwrap_or_else(|| level(code)),
            kind,
            paths,
            from,
            source: source.into(),
            what: words.what,
            why: words.why,
            risk: words.risk,
            change: words.change,
        });
    }

    /// The answer NAME=GIVEN at PATH, where the backup says BACKUP: a value and
    /// its source.
    pub(super) fn answered(
        &mut self,
        name: &str,
        path: String,
        given: &str,
        backup: Option<(&str, &str)>,
    ) {
        // autorewritten
        let user = (Whence::User, "--set");
        self.value(path.clone(), user.0, user.1);
        let Some((backup, source)) = backup.filter(|(b, _)| *b != given) else {
            return;
        };
        // Some of the backup's own are no answer: a type fdisk has no name for.
        let change = form(name, backup).map(|v| format!("{name}={v}"));
        let (risk, level) = risk(name);
        let words = Words {
            what: format!("{name} is {given}, as you say; the backup says {backup}"),
            why: format!("you gave --set {name}={given}; the other value is from {source}"),
            risk: risk.into(),
            change: change.into_iter().collect(),
            level,
        };
        self.open("overruled", OpenKind::Answer, vec![path], user, words);
    }

    /// The disk or the volume group NAME isn't made: the last open point says
    /// so.
    pub(super) fn away(&mut self, name: &str) {
        let last = self.open.len().checked_sub(1);
        self.away.insert(name.into(), last);
    }

    /// PATH has no value because the disk or the group NAME isn't made.
    pub(super) fn lacks(&mut self, name: &str, path: String) {
        let Some(Some(place)) = self.away.get(name) else {
            return;
        };
        if let Some(open) = self.open.get_mut(*place) {
            open.paths.push(path);
        }
    }

    pub(super) fn note(&mut self, code: &'static str, text: impl Into<String>) {
        self.notes.push(Note {
            code,
            text: text.into(),
        });
    }

    /// Asks for NAME, once: who asks first says why.
    pub(super) fn need(&mut self, name: String, why: impl Into<String>, offer: Option<String>) {
        if self.needs.iter().any(|n| n.name == name) {
            return;
        }
        let why = why.into();
        self.needs.push(Need { name, why, offer });
    }
}

/// What a wrong answer for NAME does, and its level where it isn't the usual
/// one: that a disk or a place on it is too small shows only when the disks
/// are erased.
fn risk(name: &str) -> (&'static str, Option<Level>) {
    // autorewritten
    let (of, what) = name.rsplit_once('.').unwrap_or(("", name));
    match what {
        "sectors" if disks::split(of).is_none() => (
            "a disk that would do may be refused as too small, or one too small taken",
            Some(Level::Stop),
        ),
        // Of a partition or a volume.
        "sectors" | "extents" => (
            "if yours is too few, the files don't fit",
            Some(Level::Stop),
        ),
        "disk" => (
            "the BIOS starts another disk, with whatever loader is on it",
            None,
        ),
        "fs-uuid" | "uuid" | "id" => ("what names the other one doesn't find it", None),
        _ => ("if yours is wrong, the disk isn't made as it was", None),
    }
}

/// The code of an answer that can't be taken: bad arguments, not a refusal.
pub const USAGE: &str = "usage";

/// The most answers, and bytes in one.
const ANSWERS_MAX: usize = 64;
const ANSWER_MAX: usize = 256;

/// The answers, and which of them have been asked for.
#[derive(Debug)]
pub(super) struct Asked<'a> {
    answers: &'a Answers,
    used: RefCell<BTreeSet<String>>,
}

impl<'a> Asked<'a> {
    /// The answer NAME, which counts as asked for from here on.
    pub(super) fn get(&self, name: &str) -> Option<&'a str> {
        let value = self.answers.0.get(name)?;
        self.used.borrow_mut().insert(name.into());
        Some(value)
    }

    /// Whether NAME is given, without asking for it.
    pub(super) fn has(&self, name: &str) -> bool {
        self.answers.0.contains_key(name)
    }

    /// `form` has made sure that it is one.
    pub(super) fn number(&self, name: &str) -> Option<u64> {
        self.get(name)?.parse().ok()
    }

    pub(super) fn any(&self) -> bool {
        !self.answers.0.is_empty()
    }

    /// The first answer that nothing has asked for.
    fn unused(&self) -> Option<&'a String> {
        let used = self.used.borrow();
        self.answers.0.keys().find(|k| !used.contains(*k))
    }
}

impl Answers {
    /// `--set`'s NAME=VALUE, each checked for its form alone and brought to
    /// one spelling.
    ///
    /// # Errors
    ///
    /// Why one isn't an answer.
    pub fn parse<S: AsRef<str>>(list: &[S]) -> Result<Self, String> {
        // autorewritten
        if list.len() > ANSWERS_MAX {
            return Err(format!("more than {ANSWERS_MAX} answers"));
        }
        let mut all = BTreeMap::new();
        for answer in list {
            let answer = answer.as_ref();
            if answer.len() > ANSWER_MAX {
                return Err(format!("--set: an answer over {ANSWER_MAX} bytes"));
            }
            let fault = |why: &str| format!("--set {}: {why}", show(answer.as_bytes()));
            let (name, value) = answer
                .split_once('=')
                .ok_or_else(|| fault("it has the form NAME=VALUE"))?;
            let value = form(name, value).map_err(|why| fault(&why))?;
            if all.insert(name.to_string(), value).is_some() {
                return Err(format!("--set {}: given twice", show(name.as_bytes())));
            }
        }
        Ok(Self(all))
    }

    /// As `mondo.answers` has them.
    pub(super) fn list(&self) -> Vec<String> {
        self.0.iter().map(|(k, v)| format!("{k}={v}")).collect()
    }
}

/// VALUE for NAME in its one spelling, or why it is none.
fn form(name: &str, value: &str) -> Result<String, String> {
    // autorewritten
    const NO_SUCH_NAME: &str = "there is no such name";
    let needs = |what: &str, found: Option<String>| found.ok_or_else(|| format!("it needs {what}"));
    let as_it_is = |good: bool| good.then(|| value.to_string());
    let one_of = |all: &[&str]| {
        as_it_is(all.contains(&value)).ok_or_else(|| format!("it takes {}", all.join(" or ")))
    };
    match name {
        system::OS => return system::form(value),
        "boot.entry" => {
            let what = "the name of a directory in EFI/";
            return needs(what, as_it_is(efi_dir(value)));
        }
        "boot.generator" => return one_of(&["initramfs-tools", "dracut"]),
        "boot.disk" => return needs("a disk's name, such as vda", as_it_is(device(value))),
        _ => {}
    }
    // The rest are `DEVICE.WHAT` and `GROUP/VOLUME.WHAT`; a volume's name can
    // have dots of its own.
    let (of, what) = name.rsplit_once('.').ok_or(NO_SUCH_NAME)?;
    let is_device = device(of);
    let is_volume = of
        .split_once('/')
        .is_some_and(|(group, volume)| lvm_name(group) && lvm_name(volume));
    match what {
        "extents" if is_volume => needs("a number", count(value)),
        "fs-uuid" if is_volume || is_device => {
            let uuid = fs_uuid("ext4", value).or_else(|| fs_uuid("vfat", value));
            needs("a file system's UUID", uuid)
        }
        _ if !is_device => Err(NO_SUCH_NAME.into()),
        "table" => one_of(&["gpt", "dos"]),
        "sector-size" => one_of(&["512", "4096"]),
        "use" => one_of(&["yes", "no"]),
        "sectors" | "start" => needs("a number", count(value)),
        "id" => needs("a GUID", signature(value).or_else(|| guid(value))),
        "type" => match value.strip_prefix("0x") {
            Some(hex) if matches!(hex.len(), 1 | 2) => {
                needs("an MBR type such as 0x83", mbr_type(hex))
            }
            _ => needs("a GUID", guid(value)),
        },
        "uuid" => needs("a GUID", guid(value)),
        _ => Err(NO_SUCH_NAME.into()),
    }
}

/// A number from 1 on, without leading zeros.
fn count(text: &str) -> Option<String> {
    // `parse` takes a `+` too.
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    let n: u64 = text.parse().ok()?;
    (digits && n > 0).then(|| n.to_string())
}

/// The type of a partition in an MBR, from its hex digits.  0 is none.
fn mbr_type(hex: &str) -> Option<String> {
    // `from_str_radix` takes a `+` too.
    let digits = hex.bytes().all(|b| b.is_ascii_hexdigit());
    let n = u8::from_str_radix(hex, 16).ok()?;
    (digits && n > 0).then(|| format!("0x{n:02x}"))
}

/// A kernel's name for a disk or a partition: nothing that could be a path or
/// an option.
pub(super) fn device(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// A name as LVM allows it.
pub(super) fn lvm_name(name: &str) -> bool {
    (1..=127).contains(&name.len())
        && !matches!(name, "." | "..")
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+_.-".contains(&b))
}

/// A directory in `EFI/` whose name can go into a boot entry.
pub(super) fn efi_dir(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_. ".contains(&b))
}

/// Whether TEXT is hex digits in groups of these LENGTHS with a `-` between
/// them, and not all zeros: that is no id anywhere.
fn is_id(text: &str, lengths: &[usize]) -> bool {
    let groups = text.split('-').map(str::len);
    groups.eq(lengths.iter().copied())
        && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && text.bytes().any(|b| !matches!(b, b'0' | b'-'))
}

/// A GUID in lower case.  All zeros is none: to the kernel a partition of
/// that type isn't there, and blkid passes over such a UUID.
pub(super) fn guid(text: &str) -> Option<String> {
    is_id(text, &[8, 4, 4, 4, 12]).then(|| text.to_ascii_lowercase())
}

/// An MBR signature, 8 hex digits.  0 is none.
pub(super) fn signature(text: &str) -> Option<String> {
    is_id(text, &[8]).then(|| text.to_ascii_lowercase())
}

/// TEXT as the UUID of a file system of the type KIND, in blkid's spelling.
pub(super) fn fs_uuid(kind: &str, text: &str) -> Option<String> {
    if kind != "vfat" {
        return guid(text);
    }
    is_id(text, &[4, 4]).then(|| text.to_ascii_uppercase())
}

/// Hex that is this backup's and NAME's alone, for an id that isn't recorded:
/// the same backup must give the same layout.
pub(super) fn made_hex(facts: &Facts, name: &str) -> String {
    let records = &facts.records_sha256;
    let serial = facts.serial.as_deref().unwrap_or("");
    sha256::hex(format!("bko-mondo\0{records}\0{serial}\0{name}").as_bytes())
}

/// `made_hex` as a GUID, of the version for those that aren't random: the two
/// `8`s are the version and the variant, each in place of a digit.
pub(super) fn made_guid(facts: &Facts, name: &str) -> String {
    // autorewritten
    let hex = made_hex(facts, name);
    format!(
        "{}-{}-8{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

/// The machine while it is put together.
pub(super) struct Work<'a> {
    pub facts: &'a Facts,
    pub asked: Asked<'a>,
    pub marks: Marks,
    /// ID and major version, as the matrix has them.
    pub system: (&'static str, &'static str),
    /// `mondo.grade`.
    pub grade: Value,
    pub family: Family,
    pub uefi: bool,
    pub disks: Vec<Disk>,
    /// Disks with a row in the mountlist that aren't made.
    pub skipped: BTreeSet<String>,
    /// Disks the user has said aren't to be made.
    pub confirmed: BTreeSet<String>,
    pub volumes: Volumes,
    /// Where each partition is: disk, and place among its partitions.  Rows
    /// and lines are looked up in thousands.
    pub parts: BTreeMap<String, (usize, usize)>,
    /// Every name of a volume without its `/dev/`, and the volume's.
    pub lv_names: BTreeMap<String, String>,
    pub nolog: nolog::Guessed,
    /// By the device's name in the layout, `vda2` or `dm-0`.
    pub contents: BTreeMap<String, Content>,
    /// What is in each btrfs, as `storage.btrfs` has them.
    pub trees: Vec<Tree>,
}

impl Work<'_> {
    /// The name in the layout of the device at PATH.
    pub(super) fn device(&self, path: &str) -> Option<String> {
        let path = volumes::unlinked(path);
        let name = path.strip_prefix("/dev/")?;
        if self.parts.contains_key(name) {
            return Some(name.into());
        }
        self.lv_names.get(name).cloned()
    }

    /// Where the partition NAME is: disk, and place among its partitions.
    pub(super) fn part(&self, name: &str) -> Option<(usize, usize)> {
        self.parts.get(name).copied()
    }

    /// The JSON pointer of the device NAME, empty if the layout has none.
    pub(super) fn path(&self, name: &str) -> String {
        if let Some((disk, part)) = self.part(name) {
            return format!("/storage/disks/{disk}/partitions/{part}");
        }
        let place = self.volumes.lvs.iter().position(|lv| lv.name == name);
        place.map_or_else(String::new, |i| format!("/storage/dm_devices/{i}"))
    }

    /// NAME as the user knows it: an LV by its group and name.
    pub(super) fn called(&self, name: &str) -> String {
        let lv = self.volumes.lvs.iter().find(|lv| lv.name == name);
        lv.map_or_else(|| name.into(), |lv| format!("{}/{}", lv.vg, lv.volume))
    }

    /// The device whose file system was at MOUNT.
    pub(super) fn at(&self, mount: &str) -> Option<&str> {
        let found = self.contents.iter().find(|(_, c)| c.is_at(mount));
        found.map(|(name, _)| name.as_str())
    }

    /// The device that holds the files of `/boot`.
    pub(super) fn boot_device(&self) -> Option<&str> {
        self.at("/boot").or_else(|| self.at("/"))
    }
}

/// The layout with its `mondo` block, checked by `verify::structure`.  The
/// same facts and answers give the same bytes.
///
/// # Errors
///
/// A refusal, answers that are needed, or a fault of this program's own.  An
/// answer that can't be taken has the code `USAGE`.
pub fn make(facts: &Facts, answers: &Answers) -> Result<Value, Stop> {
    make_it(facts, answers).map_err(|mut stop| {
        if !matches!(stop.why.code, USAGE | "self_check") {
            stop.why = refuse::with_way_on(stop.why);
        }
        stop
    })
}

fn make_it(facts: &Facts, answers: &Answers) -> Result<Value, Stop> {
    // autorewritten
    let asked = Asked {
        answers,
        used: RefCell::default(),
    };
    let right = system::answered(fs::put_right(facts), &asked)?;
    let facts: &Facts = &right;
    let family = refuse::check(facts)?;
    system::ruled_out(facts, family)?;
    let uefi = started_with_uefi(facts)?;
    let mut work = Work {
        facts,
        asked,
        marks: Marks::default(),
        system: refuse::known_as(facts),
        grade: Value::Null,
        family,
        uefi,
        disks: Vec::new(),
        skipped: BTreeSet::new(),
        confirmed: BTreeSet::new(),
        volumes: Volumes::default(),
        parts: BTreeMap::new(),
        lv_names: BTreeMap::new(),
        nolog: nolog::Guessed::default(),
        contents: BTreeMap::new(),
        trees: Vec::new(),
    };
    let boot = decide(&mut work);
    // What a stage refuses after an answer was missing may only be for want
    // of it.
    if !work.marks.needs.is_empty() {
        return Err(needs_answer(work.marks.needs));
    }
    let boot = boot?;
    if let Some(name) = work.asked.unused() {
        let text = format!("--set {name}: this layout has nothing it could set");
        return Err(Refusal::new(USAGE, text).into());
    }
    let mut layout = assemble::layout(&work, boot, answers);
    room::plan(&mut work, &mut layout, answers);
    refuse_odd_text(&layout, &work.marks)?;
    let faults = verify::structure(&layout);
    if !faults.is_empty() {
        return Err(faulty(faults, work.asked.any()));
    }
    Ok(layout)
}

/// Whether it was UEFI that started the machine, and not the BIOS.
fn started_with_uefi(facts: &Facts) -> Result<bool, Refusal> {
    // autorewritten
    let config = facts.config.needed()?;
    let unsaid = "the backup doesn't say whether the machine started with BIOS or UEFI: \
                  mondorestore.cfg";
    let text = match config.and_then(|c| c.boot_type.as_deref()) {
        Some("BIOS") => return Ok(false),
        known if refuse::is_uefi(known) => return Ok(true),
        Some(other) => {
            let other = show(other.as_bytes());
            format!("mondorestore.cfg isn't understood: boot-type is {other}, not BIOS or UEFI")
        }
        None if config.is_some() => format!("{unsaid} has no boot-type"),
        None => format!("{unsaid} isn't in it"),
    };
    Err(Refusal::new("not_understood", text))
}

/// All stages, in this order: each goes by what those before it have put into
/// WORK.
fn decide(work: &mut Work<'_>) -> Result<boot::Boot, Refusal> {
    // autorewritten
    unread(work);
    let groups = volumes::groups(work.facts);
    disks::plan(work, &groups)?;
    volumes::plan(work, &groups)?;
    fs::plan(work)?;
    let refs = refs::plan(work)?;
    let boot = boot::plan(work, refs)?;
    unknown::plan(work, &boot.section, &boot.refs.mounts);
    homes::plan(work);
    left::plan(work);
    work.grade = grade::plan(work);
    Ok(boot)
}

fn needs_answer(needs: Vec<Need>) -> Stop {
    // autorewritten
    let mut text = String::from("the backup doesn't say");
    for Need { name, why, offer } in &needs {
        text += &format!("\n  {why}: give --set {name}=...");
        if let Some(offer) = offer {
            text += &format!(" (perhaps {offer})");
        }
    }
    Stop {
        why: Refusal::new("needs_answer", text),
        needs,
        faults: Vec::new(),
    }
}

/// None of this program's own texts is odd, and no answer: an odd one is the
/// backup's, and MARKS may know from which source.
fn refuse_odd_text(layout: &Value, marks: &Marks) -> Result<(), Refusal> {
    // autorewritten
    let sections = layout.as_object().into_iter().flatten();
    let mut sections = sections.filter(|(name, _)| *name != "mondo");
    let Some(path) = sections.find_map(|(name, v)| Some(format!("/{name}{}", odd_text(v)?))) else {
        return Ok(());
    };
    let mut origins = marks.values.iter();
    let origin = origins.find(|o| path.starts_with(&o.path));
    let source = origin.map_or("the backup", |o| &o.source);
    let path = show(path.as_bytes());
    let text = format!(
        "{source} isn't understood: the text for {path} has a control character, or is 4 KiB \
         or longer"
    );
    Err(Refusal::new("not_understood", text))
}

/// Where in V the first text is that is no name for anything: with a tab in it,
/// which the parsers let through between words, or 4 KiB long.
fn odd_text(v: &Value) -> Option<String> {
    // autorewritten
    let odd = |text: &str| text.len() >= 4096 || text.contains(char::is_control);
    match v {
        Value::Str(text) => odd(text).then(String::new),
        Value::Arr(list) => {
            let mut list = list.iter().enumerate();
            list.find_map(|(i, v)| Some(format!("/{i}{}", odd_text(v)?)))
        }
        Value::Obj(all) => all.iter().find_map(|(key, v)| {
            let below = if odd(key) {
                String::new()
            } else {
                odd_text(v)?
            };
            Some(format!("/{key}{below}"))
        }),
        _ => None,
    }
}

/// A layout with FAULTS.  Where there are answers, they are to blame: without
/// them it would have been made, or refused for another reason.
fn faulty(faults: Vec<Fault>, answered: bool) -> Stop {
    // autorewritten
    let first = format!("{}: {}", faults[0].path, faults[0].text);
    let why = if answered {
        let text = format!("the layout can't be made with these answers: {first}");
        Refusal::new(USAGE, text)
    } else {
        let text =
            format!("the layout failed its own check: {first}.  This is a fault in bko-mondo");
        Refusal::new("self_check", text)
    };
    Stop {
        why,
        needs: Vec::new(),
        faults,
    }
}

/// Every source that is there and can't be used, where that isn't refused:
/// what it would have checked wasn't checked.  A line that isn't understood is
/// for the user to look at.  A place, a size or a UUID that such a source could
/// have given is from another one, or has an open point of its own.
fn unread(work: &mut Work<'_>) {
    enum Why<'a> {
        Line(&'a NotUnderstood),
        File(String),
    }
    fn bad<'a, T>(what: &str, f: &'a Found<T>) -> Option<Why<'a>> {
        let Found::Bad(b) = f else { return None };
        Some(match b {
            Bad::NotUnderstood(n) if n.line > 0 => Why::Line(n),
            // No line of it is wrong, but the whole.
            Bad::NotUnderstood(n) => Why::File(format!("{what} ({})", show(n.text.as_bytes()))),
            Bad::Unreadable { why, .. } => Why::File(format!("{what} ({why})")),
        })
    }
    let f = work.facts;
    let mut all = vec![
        bad("i-want-my-lvm", &f.lvm_commands),
        bad("Mondo's copy of /etc/fstab", &f.fstab_copy),
        bad("BOOTLOADER.MBR", &f.mbr),
        bad("the log's list of partition tables", &f.fdisk),
        bad("the log's list of mounts", &f.mounts),
        bad("the log's kernel command line", &f.cmdline),
        bad("the log's list of swaps", &f.swaps),
        bad("the log's list of md arrays", &f.mdstat),
        bad("the log's /proc/partitions", &f.partitions),
        bad("the log's df", &f.df),
        bad("the log's df -i", &f.df_inodes),
        bad("/etc/raidtab", &f.raidtab),
        bad("mdadm.conf", &f.mdadm),
        bad("/etc/hostname", &f.hostname),
        bad("/etc/default/grub", &f.default_grub),
        bad("grubenv", &f.env_block),
        bad("/etc/kernel/cmdline", &f.kernel_cmdline),
        bad("/etc/selinux/config", &f.selinux),
        bad("/etc/initramfs-tools/conf.d/resume", &f.resume),
        bad("/etc/mke2fs.conf", &f.mke2fs),
        bad("/etc/lvm/devices/system.devices", &f.lvm_devices),
    ];
    all.extend(
        f.lvm_backups
            .iter()
            .map(|(n, b)| bad(&format!("/etc/lvm/backup/{n}"), b)),
    );
    let drop_in = |n: &String| format!("/etc/default/grub.d/{n}");
    all.extend(f.grub_drop_ins.iter().map(|(n, g)| bad(&drop_in(n), g)));
    let grub = |n: &String| format!("/{}", refuse::slashless(n));
    all.extend(f.grub_cfg.iter().map(|(n, g)| bad(&grub(n), g)));
    let entry = |n: &String| format!("/boot/loader/entries/{n}");
    all.extend(f.loader_entries.iter().map(|(n, g)| bad(&entry(n), g)));
    for e in &f.esps {
        all.extend(
            e.csv
                .iter()
                .map(|(n, c)| bad(&format!("EFI/{n}/BOOTX64.CSV"), c)),
        );
        all.extend(
            e.stubs
                .iter()
                .map(|(n, g)| bad(&format!("EFI/{n}/grub.cfg"), g)),
        );
    }
    let (mut lines, mut files) = (Vec::new(), Vec::new());
    for why in all.into_iter().flatten() {
        match why {
            Why::Line(n) => {
                let text = show(n.text.as_bytes());
                lines.push(format!("{}, line {}: {text}", n.what, n.line));
            }
            Why::File(f) => files.push(f),
        }
    }
    files.extend(f.unread.iter().map(|(what, why)| format!("{what} ({why})")));
    if !lines.is_empty() {
        let words = Words {
            what: format!("not understood, and so not used: {}", lines.join("; ")),
            why: "nothing was taken from a file or a part of the log with such a line, or \
                  checked against it"
                .into(),
            risk: "what only this file says is not in the layout; a file of the system's own \
                   comes back as it was"
                .into(),
            ..Words::default()
        };
        let from = (Whence::File, "the files named");
        work.marks
            .left_out("not_understood", Vec::new(), from, words);
    }
    if !files.is_empty() {
        let list = files.join(", ");
        work.marks.note(
            "not_read",
            format!("can't be used, so nothing was checked against it: {list}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn answers_are_held_to_their_form() {
        for good in [
            "vda.table=gpt",
            "vda.id=6FBFC5DB",
            "vda.id=48334649-CF12-462e-ac15-9e95ec9245a6",
            "nvme0n1p2.start=2048",
            "vda.sector-size=4096",
            "vda2.type=0xef",
            "vda2.uuid=48334649-cf12-462e-ac15-9e95ec9245a6",
            "a-b/c.d.extents=7",
            "a-b/c.d.fs-uuid=DF75-11F7",
            "boot.entry=Red Hat_1.0",
            "boot.generator=dracut",
            "boot.disk=sda",
            "vdb.use=no",
        ] {
            assert!(Answers::parse(&[good]).is_ok(), "{good}");
        }
        for bad in [
            "",
            "vda.table",
            "vda.table=",
            "vda.table=mbr",
            "vda.id=00000000",
            "vda.id=123",
            "vda.sectors=0",
            "vda.sectors=+5",
            "vda.sectors=5 ",
            "vda.sectors=99999999999999999999",
            "vda.sector-size=520",
            "vda2.type=0x",
            "vda2.type=0x00",
            "vda2.type=0x+1",
            "vda2.type=0x123",
            "vda2.type=linux",
            "vda.name=x",
            "../vda.id=6fbfc5db",
            "VDA.id=6fbfc5db",
            "vg/lv.sectors=5",
            "vg/.extents=5",
            "vg/-x.extents=5",
            "/lv.extents=5",
            "boot.entry=..",
            "boot.entry=a/b",
            "boot.entry=",
            "boot.generator=mkinitcpio",
            "boot.disk=/dev/sda",
            "boot.other=1",
            "vdb.use=maybe",
            "storage.disks=1",
        ] {
            assert!(Answers::parse(&[bad]).is_err(), "{bad}");
        }
        let long = format!("boot.entry={}", "a".repeat(300));
        assert!(Answers::parse(&[long]).is_err());
        assert!(Answers::parse(&["vda.use=no", "vda.use=no"]).is_err());
        let many: Vec<String> = (1..=65).map(|n| format!("vda{n}.start=1")).collect();
        assert!(Answers::parse(&many).is_err());
        assert!(Answers::parse(&many[..64]).is_ok());
    }

    #[test]
    fn an_answer_has_one_spelling() {
        let list = [
            "vda.id=6FBFC5DB",
            "vda.sectors=007",
            "vda2.type=0xE",
            "a.use=no",
        ];
        let all = answers(&list).list();
        let want = [
            "a.use=no",
            "vda.id=6fbfc5db",
            "vda.sectors=7",
            "vda2.type=0x0e",
        ];
        assert_eq!(all, want);
        // What is in a layout is read again as it is.
        assert_eq!(Answers::parse(&all).unwrap().list(), all);
    }

    #[test]
    fn the_same_facts_give_the_same_bytes() {
        for f in [deb(), ubuefi(), rlvm(), no_log(rlvm())] {
            assert_eq!(made(&f, &[]).pretty(), made(&f, &[]).pretty());
        }
    }

    #[test]
    fn the_real_machines_need_what_the_design_says() {
        assert_eq!(open(&made(&deb(), &[])), ["ext_features"]);
        assert_eq!(open(&made(&ubuefi(), &[])), ["efi_entry", "ext_features"]);
        assert_eq!(open(&made(&rlvm(), &[])), ["xfs_features"]);
    }

    #[test]
    fn every_path_leads_to_a_value() {
        let without = no_log(rlvm());
        let mut group = rlvm();
        group.lvm_backups.clear();
        for f in [deb(), ubuefi(), rlvm(), without, group] {
            let v = made(&f, &[]);
            for o in v.arr_at(&["mondo", "values"]) {
                at(&v, o.get_str("path").unwrap());
            }
            for o in v.arr_at(&["mondo", "open"]) {
                for p in o.arr_at(&["paths"]).iter().filter_map(Value::as_str) {
                    // What is left to mkfs isn't there, nor what isn't known.
                    let not = p.ends_with("/inodes") || o.get_str("code") == Some("not_known");
                    at(
                        &v,
                        if not {
                            p.rsplit_once('/').unwrap().0
                        } else {
                            p
                        },
                    );
                }
                for key in ["what", "why", "risk", "from", "source", "level"] {
                    assert!(!o.get_str(key).unwrap().is_empty(), "{}", o.compact());
                }
            }
        }
    }

    #[test]
    fn all_that_is_missing_is_asked_for_at_once() {
        let mut f = no_log(rlvm());
        f.lvm_backups.clear();
        f.names.kept.retain(|n, _| !n.contains("dracut"));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        let names: Vec<&str> = s.needs.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "rl_rocky10-lvm/swap.extents",
                "rl_rocky10-lvm/root.extents",
                "boot.generator"
            ]
        );
        assert_eq!(s.why.text.lines().count(), 4);
    }

    #[test]
    fn made_up_ids_are_this_backups_alone() {
        let f = deb();
        let id = made_guid(&f, "vda");
        assert_eq!(guid(&id).as_deref(), Some(id.as_str()));
        assert_eq!(id, made_guid(&f, "vda"));
        assert_ne!(id, made_guid(&f, "vdb"));
        assert_ne!(id, made_guid(&rlvm(), "vda"));
    }

    #[test]
    fn a_text_with_a_control_character_is_the_backups_fault() {
        let mut f = deb();
        f.hostname = Found::Here("a\u{1b}[2Jb".into());
        refused(&f, &[], "not_understood", "/host/hostname");
        // An answer isn't one that can bring such a text.
        refused(&f, &["vda.use=yes"], "not_understood", "/etc/hostname");
        // Between words `/etc/default/grub` may have a tab.
        let mut f = deb();
        let d = here(&mut f.default_grub);
        d.insert("GRUB_DISTRIBUTOR".into(), "a\tb".into());
        let v = made(&f, &[]);
        assert_eq!(v.compact().matches("\"a b\"").count(), 1);
    }
}
