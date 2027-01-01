//! From facts and answers to a layout: the order of it all, the answers, and
//! what the deciding parts share.

use super::btrfs::Tree;
use super::disks::Disk;
use super::facts::Facts;
use super::fs::Content;
use super::refuse::{self, Family};
use super::volumes::{self, Volumes};
use super::{
    Answers, Bad, Fault, Found, Level, Need, Note, Open, OpenKind, Origin, Stop, Whence, assemble,
    boot, disks, fs, grade, homes, left, nolog, refs, room, system, unknown, verify,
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

/// The sources that are there and can't be used.
#[derive(Default)]
struct Unread {
    /// The lines that aren't understood.
    lines: Vec<String>,
    /// What can't be read, or where no line is wrong, but the whole.
    files: Vec<String>,
}

impl Unread {
    /// Takes SOURCE, which the user knows as NAME, if it is bad.
    fn add<T>(&mut self, name: &str, source: &Found<T>) {
        // autorewritten
        match source {
            Found::Here(_) | Found::Absent => {}
            Found::Bad(Bad::Unreadable { why, .. }) => self.files.push(format!("{name} ({why})")),
            Found::Bad(Bad::NotUnderstood(n)) => {
                let text = show(n.text.as_bytes());
                if n.line == 0 {
                    self.files.push(format!("{name} ({text})"));
                } else {
                    let line = format!("{}, line {}: {text}", n.what, n.line);
                    self.lines.push(line);
                }
            }
        }
    }
}

/// Every source that is there and can't be used, where that isn't refused:
/// what it would have checked wasn't checked.  A line that isn't understood is
/// for the user to look at.  A place, a size or a UUID that such a source could
/// have given is from another one, or has an open point of its own.
fn unread(work: &mut Work<'_>) {
    // autorewritten
    let f = work.facts;
    let mut bad = Unread::default();
    bad.add("i-want-my-lvm", &f.lvm_commands);
    bad.add("Mondo's copy of /etc/fstab", &f.fstab_copy);
    bad.add("BOOTLOADER.MBR", &f.mbr);
    bad.add("the log's list of partition tables", &f.fdisk);
    bad.add("the log's list of mounts", &f.mounts);
    bad.add("the log's kernel command line", &f.cmdline);
    bad.add("the log's list of swaps", &f.swaps);
    bad.add("the log's list of md arrays", &f.mdstat);
    bad.add("the log's /proc/partitions", &f.partitions);
    bad.add("the log's df", &f.df);
    bad.add("the log's df -i", &f.df_inodes);
    bad.add("/etc/raidtab", &f.raidtab);
    bad.add("mdadm.conf", &f.mdadm);
    bad.add("/etc/hostname", &f.hostname);
    bad.add("/etc/default/grub", &f.default_grub);
    bad.add("grubenv", &f.env_block);
    bad.add("/etc/kernel/cmdline", &f.kernel_cmdline);
    bad.add("/etc/selinux/config", &f.selinux);
    bad.add("/etc/initramfs-tools/conf.d/resume", &f.resume);
    bad.add("/etc/mke2fs.conf", &f.mke2fs);
    bad.add("/etc/lvm/devices/system.devices", &f.lvm_devices);
    for (name, text) in &f.lvm_backups {
        bad.add(&format!("/etc/lvm/backup/{name}"), text);
    }
    for (name, settings) in &f.grub_drop_ins {
        bad.add(&format!("/etc/default/grub.d/{name}"), settings);
    }
    for (path, grub) in &f.grub_cfg {
        bad.add(&format!("/{}", refuse::slashless(path)), grub);
    }
    for (name, entry) in &f.loader_entries {
        bad.add(&format!("/boot/loader/entries/{name}"), entry);
    }
    for esp in &f.esps {
        for (dir, csv) in &esp.csv {
            bad.add(&format!("EFI/{dir}/BOOTX64.CSV"), csv);
        }
        for (dir, stub) in &esp.stubs {
            bad.add(&format!("EFI/{dir}/grub.cfg"), stub);
        }
    }
    let Unread { lines, mut files } = bad;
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
        let text = format!("can't be used, so nothing was checked against it: {list}");
        work.marks.note("not_read", text);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::super::{NotUnderstood, volumes::Lv};
    use super::*;

    const GUID: &str = "48334649-cf12-462e-ac15-9e95ec9245a6";
    const LOG: (Whence, &str) = (Whence::Log, "the log");

    fn words(what: &str) -> Words {
        Words {
            what: what.into(),
            ..Words::default()
        }
    }

    #[test]
    fn an_open_point_has_its_codes_level_or_its_own() {
        // autorewritten
        let mut m = Marks::default();
        let paths = || vec!["/a".to_string(), "/b".to_string()];
        m.guess("starts", paths(), LOG, words("guess"));
        m.left_out("not_known", paths(), LOG, words("left out"));
        let own = Words {
            level: Some(Level::Stop),
            ..words("worse")
        };
        m.open("not_known", OpenKind::Possible, paths(), LOG, own);
        m.left_out("no such code", paths(), LOG, words("new"));

        let got = m.open.iter().map(|o| (&*o.what, o.kind, o.level));
        let want = [
            ("guess", OpenKind::Guess, Level::Loss),
            ("left out", OpenKind::LeftOut, Level::Differs),
            ("worse", OpenKind::Possible, Level::Stop),
            ("new", OpenKind::LeftOut, Level::Stop),
        ];
        assert_eq!(got.collect::<Vec<_>>(), want);
        // A guess alone gives its paths a value.
        let value = |path: &str| Origin {
            path: path.into(),
            from: Whence::Log,
            source: "the log".into(),
            checked_by: Vec::new(),
        };
        assert_eq!(m.values, ["/a", "/b"].map(value));
    }

    /// What `answered` leaves: the open point, if there is one.
    fn overruled(name: &str, given: &str, backup: Option<&str>) -> Option<Open> {
        let mut m = Marks::default();
        m.answered(name, "/x".into(), given, backup.map(|b| (b, "the log")));
        let value = &m.values[0];
        assert_eq!((&*value.path, value.from), ("/x", Whence::User));
        assert_eq!((&*value.source, m.values.len()), ("--set", 1));
        m.open.pop()
    }

    #[test]
    fn an_answer_against_the_backup_is_an_open_point() {
        // autorewritten
        assert_eq!(overruled("vda.id", "6fbfc5db", None), None);
        assert_eq!(overruled("vda.id", "6fbfc5db", Some("6fbfc5db")), None);
        let want = Open {
            code: "overruled",
            level: Level::Start,
            kind: OpenKind::Answer,
            paths: vec!["/x".into()],
            from: Whence::User,
            source: "--set".into(),
            what: "vda.id is 11223344, as you say; the backup says 6FBFC5DB".into(),
            why: "you gave --set vda.id=11223344; the other value is from the log".into(),
            risk: "what names the other one doesn't find it".into(),
            change: vec!["vda.id=6fbfc5db".into()],
        };
        assert_eq!(
            overruled("vda.id", "11223344", Some("6FBFC5DB")),
            Some(want)
        );
        // What would be no answer isn't offered.
        let open = overruled("vda1.type", "0x83", Some("Linux")).unwrap();
        assert!(open.change.is_empty());
    }

    #[test]
    fn a_wrong_size_is_worse_than_other_wrong_answers() {
        // autorewritten
        for (name, level, risk) in [
            ("vg/lv.extents", Level::Stop, "the files don't fit"),
            ("vda1.sectors", Level::Stop, "the files don't fit"),
            ("vda.sectors", Level::Stop, "refused as too small"),
            ("boot.disk", Level::Start, "the BIOS starts another disk"),
            ("vda1.fs-uuid", Level::Start, "doesn't find it"),
            ("vda1.uuid", Level::Start, "doesn't find it"),
            ("vda1.start", Level::Start, "isn't made as it was"),
            ("os", Level::Start, "isn't made as it was"),
        ] {
            let open = overruled(name, "mine", Some("theirs")).unwrap();
            assert_eq!(open.level, level, "{name}");
            assert!(open.risk.contains(risk), "{name}: {}", open.risk);
        }
    }

    #[test]
    fn what_goes_with_a_disk_is_in_its_open_point() {
        // autorewritten
        let mut m = Marks::default();
        // The user has said so himself: no open point does.
        m.away("vda");
        for name in ["vdb", "vdc"] {
            m.left_out("disk_left_out", vec![name.into()], LOG, words(""));
            m.away(name);
        }
        for name in ["vda", "vdb", "vdx"] {
            m.lacks(name, format!("{name}1"));
        }
        assert_eq!(m.open[0].paths, ["vdb", "vdb1"]);
        assert_eq!(m.open[1].paths, ["vdc"]);
    }

    #[test]
    fn a_name_is_asked_for_once() {
        // autorewritten
        let mut m = Marks::default();
        m.need("vda.id".into(), "first", None);
        m.need("vda.id".into(), "second", Some("6fbfc5db".into()));
        m.need("vdb.id".into(), "third", None);
        let need = |name: &str, why: &str| Need {
            name: name.into(),
            why: why.into(),
            offer: None,
        };
        assert_eq!(m.needs, [need("vda.id", "first"), need("vdb.id", "third")]);
    }

    #[test]
    fn answers_are_held_to_their_form() {
        // autorewritten
        for good in [
            "vda.table=gpt",
            "vda.table=dos",
            "vda.id=6fbfc5db",
            "nvme0n1p2.start=2048",
            "vda.sectors=1",
            "vda.sectors=18446744073709551615",
            "vda.sector-size=512",
            "vda.sector-size=4096",
            "vda2.type=0x01",
            "vda2.type=0xff",
            "a-b/c.d.extents=7",
            "a-b/c.d.fs-uuid=DF75-11F7",
            "boot.entry=Red Hat_1.0",
            "boot.generator=dracut",
            "boot.generator=initramfs-tools",
            "boot.disk=sda",
            "vdb.use=no",
            "vdb.use=yes",
            "os=debian:12",
            // A disk could be called so.
            "boot.table=gpt",
            "os.id=6fbfc5db",
        ] {
            assert_eq!(answers(&[good]).list(), [good]);
        }
        for (bad, why) in [
            ("", "it has the form NAME=VALUE"),
            ("vda.table", "it has the form NAME=VALUE"),
            ("vda.table=", "it takes gpt or dos"),
            ("vda.table=mbr", "it takes gpt or dos"),
            ("vda.id=00000000", "it needs a GUID"),
            ("vda.id=123", "it needs a GUID"),
            ("os.id=ubuntu", "it needs a GUID"),
            ("vda2.uuid=6fbfc5db", "it needs a GUID"),
            ("vda2.fs-uuid=6fbfc5db", "it needs a file system's UUID"),
            ("vda.sectors=", "it needs a number"),
            ("vda.sectors=0", "it needs a number"),
            ("vda.sectors=+5", "it needs a number"),
            ("vda.sectors=5 ", "it needs a number"),
            ("vda.sectors=18446744073709551616", "it needs a number"),
            ("vda1.start=x", "it needs a number"),
            ("vg/lv.extents=0", "it needs a number"),
            ("vda.sector-size=520", "it takes 512 or 4096"),
            ("vda.sector-size=0512", "it takes 512 or 4096"),
            ("vda2.type=0x0", "it needs an MBR type such as 0x83"),
            ("vda2.type=0x00", "it needs an MBR type such as 0x83"),
            ("vda2.type=0x+1", "it needs an MBR type such as 0x83"),
            ("vda2.type=0x\u{e9}", "it needs an MBR type such as 0x83"),
            ("vda2.type=0x", "it needs a GUID"),
            ("vda2.type=0x123", "it needs a GUID"),
            ("vda2.type=0X83", "it needs a GUID"),
            ("vda2.type=linux", "it needs a GUID"),
            ("vda.name=x", "there is no such name"),
            ("vda.extents=5", "there is no such name"),
            ("vda=x", "there is no such name"),
            ("../vda.id=6fbfc5db", "there is no such name"),
            ("VDA.id=6fbfc5db", "there is no such name"),
            (" vda.use=no", "there is no such name"),
            ("vg/lv.sectors=5", "there is no such name"),
            ("vg/.extents=5", "there is no such name"),
            ("vg/-x.extents=5", "there is no such name"),
            ("/lv.extents=5", "there is no such name"),
            ("a/b/c.extents=5", "there is no such name"),
            ("boot.entry=..", "the name of a directory in EFI/"),
            ("boot.entry=a/b", "the name of a directory in EFI/"),
            ("boot.entry=", "the name of a directory in EFI/"),
            // The first `=` is the one between them.
            ("boot.entry=a=b", "the name of a directory in EFI/"),
            ("boot.generator=mkinitcpio", "initramfs-tools or dracut"),
            ("boot.disk=/dev/sda", "it needs a disk's name, such as vda"),
            ("boot.other=1", "there is no such name"),
            ("vdb.use=maybe", "it takes yes or no"),
            ("storage.disks=1", "there is no such name"),
            ("os=debian:", "it needs ID:VERSION, such as debian:12"),
        ] {
            let said = Answers::parse(&[bad]).unwrap_err();
            assert!(said.starts_with("--set "), "{bad}: {said}");
            assert!(said.ends_with(why), "{bad}: {said}");
        }
    }

    #[test]
    fn an_answer_has_one_spelling() {
        // autorewritten
        let list = [
            "vda.id=6FBFC5DB",
            "vda.sectors=007",
            "vda2.type=0xE",
            "vda2.fs-uuid=df75-11f7",
            "a.use=no",
        ];
        let all = answers(&list).list();
        let want = [
            "a.use=no",
            "vda.id=6fbfc5db",
            "vda.sectors=7",
            "vda2.fs-uuid=DF75-11F7",
            "vda2.type=0x0e",
        ];
        assert_eq!(all, want);
        // What is in a layout is read again as it is.
        assert_eq!(Answers::parse(&all).unwrap().list(), all);
        for name in ["vda.id", "vda2.type", "vda2.uuid", "vda2.fs-uuid"] {
            let upper = format!("{name}={}", GUID.to_uppercase());
            assert_eq!(answers(&[&upper]).list(), [format!("{name}={GUID}")]);
        }
    }

    #[test]
    fn the_first_answer_that_is_wrong_is_told_of() {
        // autorewritten
        let why = |list: &[&str]| Answers::parse(list).unwrap_err();
        assert_eq!(
            why(&["a.use=no", "a.use=no", "x"]),
            "--set a.use: given twice"
        );
        assert_eq!(
            why(&["a.use=no", "a.use=maybe", "x"]),
            "--set a.use=maybe: it takes yes or no"
        );
        assert_eq!(
            why(&["a\tb", "a.use=maybe"]),
            "--set a\\011b: it has the form NAME=VALUE"
        );
        assert_eq!(why(&["x"; 65]), "more than 64 answers");
        let many: Vec<String> = (1..=64).map(|n| format!("vda{n}.start=1")).collect();
        assert_eq!(Answers::parse(&many).unwrap().list().len(), 64);

        // Bytes count, not characters.
        let start = |bytes: usize| format!("a.start={:0>1$}", 1, bytes - "a.start=".len());
        assert_eq!(answers(&[&start(256)]).list(), ["a.start=1"]);
        for long in [&start(257), &"\u{e9}".repeat(129)] {
            assert_eq!(why(&[long]), "--set: an answer over 256 bytes");
        }
    }

    #[test]
    fn what_was_asked_for_is_known() {
        // autorewritten
        let answers = answers(&["vdb.use=no", "vda.sectors=7"]);
        let asked = Asked {
            answers: &answers,
            used: RefCell::default(),
        };
        assert!(asked.any() && asked.has("vda.sectors") && !asked.has("vda.use"));
        assert_eq!(asked.get("vda.use"), None);
        assert_eq!(asked.unused().unwrap(), "vda.sectors");
        assert_eq!(asked.number("vda.sectors"), Some(7));
        assert_eq!(asked.unused().unwrap(), "vdb.use");
        assert_eq!(asked.get("vdb.use"), Some("no"));
        assert_eq!(asked.unused(), None);
    }

    #[test]
    fn names_are_no_paths_and_no_options() {
        // autorewritten
        let of = |n: usize| "a".repeat(n);
        for good in ["a", "vda", "nvme0n1p2", &of(32)] {
            assert!(device(good), "{good}");
        }
        for bad in ["", "1a", "dm-0", "Vda", "vdA", "a/b", "\u{e9}", &of(33)] {
            assert!(!device(bad), "{bad}");
        }
        for good in ["a", "0", "_a-B.c+", ".a", "...", &of(127)] {
            assert!(lvm_name(good), "{good}");
        }
        for bad in ["", ".", "..", "-a", "a/b", "a b", "\u{e9}", &of(128)] {
            assert!(!lvm_name(bad), "{bad}");
        }
        for good in ["a", " ", "...", "-a", "Red Hat_1.0", &of(64)] {
            assert!(efi_dir(good), "{good}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "a+b", "\u{e9}", &of(65)] {
            assert!(!efi_dir(bad), "{bad}");
        }
    }

    #[test]
    fn an_id_has_its_form_and_is_not_all_zeros() {
        // autorewritten
        assert_eq!(guid(&GUID.to_uppercase()).as_deref(), Some(GUID));
        assert!(guid("00000000-0000-0000-0000-000000000001").is_some());
        for bad in [
            "00000000-0000-0000-0000-000000000000",
            "48334649cf12462eac159e95ec9245a6",
            "4833464-9cf12-462e-ac15-9e95ec9245a6",
            "48334649-cf12-462e-ac15-9e95ec9245a6-",
            "48334649-cf12-462e-ac15-9e95ec9245g6",
        ] {
            assert_eq!(guid(bad), None, "{bad}");
        }
        assert_eq!(signature("6FBFC5DB").as_deref(), Some("6fbfc5db"));
        for bad in [
            "",
            "00000000",
            "6fbfc5d",
            "6fbfc5db0",
            "6fbfc5dg",
            "6fbf-c5d",
        ] {
            assert_eq!(signature(bad), None, "{bad}");
        }
        assert_eq!(fs_uuid("vfat", "df75-11f7").as_deref(), Some("DF75-11F7"));
        for bad in [
            "0000-0000",
            "df7511f7",
            "df7-511f7",
            "df75-11g7",
            "df75-11f7-",
            GUID,
        ] {
            assert_eq!(fs_uuid("vfat", bad), None, "{bad}");
        }
        assert_eq!(fs_uuid("zfs", GUID).as_deref(), Some(GUID));
        assert_eq!(fs_uuid("ext4", "DF75-11F7"), None);
    }

    /// Users have layouts with such ids: another one is another machine.
    #[test]
    fn made_up_ids_are_this_backups_alone() {
        // autorewritten
        let f = Facts {
            records_sha256: "records".into(),
            serial: Some("serial".into()),
            ..Facts::default()
        };
        // printf 'bko-mondo\0records\0serial\0vda' | sha256sum
        let hex = "9be25da24043ca4bc26214575f7a8826c02775b507acbc8ba79026388dfb7b1b";
        assert_eq!(made_hex(&f, "vda"), hex);
        let id = made_guid(&f, "vda");
        assert_eq!(id, "9be25da2-4043-8a4b-8262-14575f7a8826");
        assert_eq!(guid(&id), Some(id));
        let serial = |s: Option<&str>| Facts {
            serial: s.map(Into::into),
            ..f.clone()
        };
        assert_eq!(
            made_hex(&serial(None), "vda"),
            made_hex(&serial(Some("")), "vda")
        );

        let f = deb();
        let id = made_guid(&f, "vda");
        assert_ne!(id, made_guid(&f, "vdb"));
        assert_ne!(id, made_guid(&rlvm(), "vda"));
    }

    #[test]
    fn a_device_is_found_by_its_path_and_its_mount() {
        // autorewritten
        let lv = |name: &str, volume: &str| Lv {
            name: name.into(),
            vg: "vg".into(),
            volume: volume.into(),
            dm_name: format!("vg-{volume}"),
            bytes: 0,
            slaves: Vec::new(),
        };
        let on = |device: &str, mount: &str| {
            let content = Content {
                mount: Some(mount.into()),
                ..Content::default()
            };
            (device.to_string(), content)
        };
        let (facts, answers) = (Facts::default(), Answers::default());
        let mut work = Work {
            facts: &facts,
            asked: Asked {
                answers: &answers,
                used: RefCell::default(),
            },
            marks: Marks::default(),
            system: ("", ""),
            grade: Value::Null,
            family: Family::Debian,
            uefi: false,
            disks: Vec::new(),
            skipped: BTreeSet::new(),
            confirmed: BTreeSet::new(),
            volumes: Volumes {
                groups: Vec::new(),
                lvs: vec![lv("dm-0", "root"), lv("dm-1", "swap")],
            },
            parts: BTreeMap::from([("vda1".into(), (0, 0)), ("vdb2".into(), (1, 3))]),
            lv_names: BTreeMap::from(
                [
                    ("vg/swap", "dm-1"),
                    ("mapper/vg-swap", "dm-1"),
                    ("vda1", "dm-0"),
                ]
                .map(|(name, lv)| (name.into(), lv.into())),
            ),
            nolog: nolog::Guessed::default(),
            contents: BTreeMap::from([on("vdb2", "/"), on("dm-1", "/"), on("vda1", "/boot")]),
            trees: Vec::new(),
        };
        for (path, device) in [
            ("/dev/vda1", Some("vda1")),
            ("/dev/vg/swap", Some("dm-1")),
            ("/dev/disk/by-id/dm-name-vg-swap", Some("dm-1")),
            ("/dev/vda", None),
            ("vda1", None),
        ] {
            assert_eq!(work.device(path).as_deref(), device, "{path}");
        }
        assert_eq!(work.part("vdb2"), Some((1, 3)));
        assert_eq!(work.path("vdb2"), "/storage/disks/1/partitions/3");
        assert_eq!(work.path("dm-1"), "/storage/dm_devices/1");
        assert_eq!(work.path("vdb"), "");
        assert_eq!(work.called("dm-1"), "vg/swap");
        assert_eq!(work.called("vdb"), "vdb");

        assert_eq!(work.at("/"), Some("dm-1"));
        assert_eq!(work.at("/home"), None);
        assert_eq!(work.boot_device(), Some("vda1"));
        work.contents.remove("vda1");
        assert_eq!(work.boot_device(), Some("dm-1"));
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
        // autorewritten
        let without = no_log(rlvm());
        let mut group = rlvm();
        group.lvm_backups.clear();
        for f in [deb(), ubuefi(), rlvm(), without, group] {
            let v = made(&f, &[]);
            for o in v.arr_at(&["mondo", "values"]) {
                at(&v, o.get_str("path").unwrap());
            }
            for o in v.arr_at(&["mondo", "open"]) {
                for path in o.arr_at(&["paths"]).iter().filter_map(Value::as_str) {
                    // What is left to mkfs isn't there, nor what isn't known.
                    let not = path.ends_with("/inodes") || o.get_str("code") == Some("not_known");
                    let above = path.rsplit_once('/').unwrap().0;
                    at(&v, if not { above } else { path });
                }
                for key in ["what", "why", "risk", "from", "source", "level"] {
                    assert!(!o.get_str(key).unwrap().is_empty(), "{}", o.compact());
                }
            }
        }
    }

    #[test]
    fn all_that_is_missing_is_asked_for_at_once() {
        // autorewritten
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
        let lines: Vec<&str> = s.why.text.lines().collect();
        assert_eq!((lines[0], lines.len()), ("the backup doesn't say", 4));
        assert!(lines[1].starts_with("  how many "), "{}", lines[1]);
        let end = ": give --set rl_rocky10-lvm/swap.extents=...";
        assert!(lines[1].ends_with(end), "{}", lines[1]);
        let offer = ": give --set boot.generator=... (perhaps dracut)";
        assert!(lines[3].contains(offer), "{}", lines[3]);
    }

    #[test]
    fn what_is_missing_is_asked_for_before_all_else_is_told() {
        // autorewritten
        let lost = |mut f: Facts| {
            f.lvm_backups.clear();
            no_log(f)
        };
        // A later stage's refusal may only be for want of the answer.
        let mut f = rlvm();
        here(&mut f.config).loader_name = Some("LILO".into());
        refused(&f, &[], "loader", "only GRUB 2 is supported");
        refused(&lost(f), &[], "needs_answer", "root.extents");

        let unused = ["vdz.use=no", "boot.entry=x"];
        refused(&lost(rlvm()), &unused, "needs_answer", "root.extents");
        let why = stopped(&rlvm(), &unused).why;
        // The first in the names' order.
        let text = "--set boot.entry: this layout has nothing it could set";
        assert_eq!((why.code, &*why.text), (USAGE, text));
    }

    #[test]
    fn how_the_machine_started_must_be_known() {
        // autorewritten
        let with = |boot_type: Option<&str>| {
            let mut f = ubuefi();
            here(&mut f.config).boot_type = boot_type.map(Into::into);
            f
        };
        let same = |f: &Facts| made(f, &[]).pretty();
        assert_eq!(same(&with(Some("EFI"))), same(&ubuefi()));
        for (boot_type, why) in [
            (None, "BIOS or UEFI: mondorestore.cfg has no boot-type"),
            (Some("bios"), "boot-type is bios, not BIOS or UEFI"),
            (Some("a\tb"), "boot-type is a\\011b, not BIOS or UEFI"),
        ] {
            refused(&with(boot_type), &[], "not_understood", why);
        }
        let mut f = ubuefi();
        f.config = Found::Absent;
        let why = "the backup doesn't say whether the machine started with BIOS or UEFI: \
                   mondorestore.cfg isn't in it";
        refused(&f, &[], "not_understood", why);
        // An answer that can't be right comes first.
        f.os_release = Found::Absent;
        refused(&f, &["os=rocky:10"], USAGE, "--set os=rocky:10");
    }

    #[test]
    fn a_text_with_a_control_character_is_the_backups_fault() {
        // autorewritten
        for odd in ["a\u{1b}[2Jb", "a\n", "a\u{7f}", "a\u{85}"] {
            let mut f = deb();
            f.hostname = Found::Here(odd.into());
            refused(&f, &[], "not_understood", "/host/hostname");
            // An answer isn't one that can bring such a text.
            refused(&f, &["vda.use=yes"], "not_understood", "/etc/hostname");
        }
        // Between words `/etc/default/grub` may have a tab.
        let mut f = deb();
        let d = here(&mut f.default_grub);
        d.insert("GRUB_DISTRIBUTOR".into(), "a\tb".into());
        let v = made(&f, &[]);
        assert_eq!(v.compact().matches("\"a b\"").count(), 1);
    }

    #[test]
    fn a_text_of_4_kib_is_the_backups_fault() {
        // autorewritten
        let with = |options: String| {
            let mut f = deb();
            here(&mut f.fstab)[1].options = options;
            f
        };
        made(&with("a".repeat(4095)), &[]);
        let mut f = with("a".repeat(4096));
        // No value has this path, so there is no source to name.
        let why = "the backup isn't understood: the text for /storage/fstab/1/options has a \
                   control character, or is 4 KiB or longer.  The files";
        refused(&f, &[], "not_understood", why);
        // The first one is told of.
        f.hostname = Found::Here("\t".into());
        let why = "/etc/hostname isn't understood: the text for /host/hostname has";
        refused(&f, &[], "not_understood", why);
    }

    #[test]
    fn a_layout_with_faults_is_never_given() {
        // autorewritten
        let mut f = deb();
        for line in &mut here(&mut f.fstab)[..2] {
            line.options = "a b".into();
        }
        for (set, code, what) in [
            (&[][..], "self_check", "the layout failed its own check: "),
            (
                &["vda.use=yes"],
                USAGE,
                "the layout can't be made with these answers: ",
            ),
        ] {
            let s = stopped(&f, set);
            let paths: Vec<&str> = s.faults.iter().map(|f| &*f.path).collect();
            assert_eq!(paths, ["/storage/fstab/0", "/storage/fstab/1"]);
            assert_eq!(s.why.code, code);
            let first = format!("{what}/storage/fstab/0: {}", s.faults[0].text);
            assert!(s.why.text.starts_with(&first), "{}", s.why.text);
            // The way on is for where the backup is to blame.
            assert!(!s.why.text.contains("bko-mondo unpack"), "{}", s.why.text);
        }
    }

    /// What the user is told of the sources that can't be read.
    fn not_read(f: &Facts) -> String {
        let v = made(f, &[]);
        let mut notes = v.arr_at(&["mondo", "notes"]).iter();
        let note = notes.find(|n| n.get_str("code") == Some("not_read"));
        let text = note.and_then(|n| n.get_str("text")).unwrap();
        let what = text.strip_prefix("can't be used, so nothing was checked against it: ");
        what.unwrap().to_string()
    }

    #[test]
    fn every_source_that_cannot_be_read_is_named() {
        // autorewritten
        let mut f = ubuefi();
        f.lvm_commands = bad("1");
        f.fstab_copy = bad("2");
        f.mbr = bad("3");
        f.fdisk = bad("4");
        f.mounts = bad("5");
        f.cmdline = bad("6");
        f.swaps = bad("7");
        f.mdstat = bad("8");
        f.partitions = bad("9");
        f.df = bad("10");
        f.df_inodes = bad("11");
        f.hostname = bad("12");
        f.default_grub = bad("13");
        f.env_block = bad("14");
        f.kernel_cmdline = bad("15");
        f.selinux = bad("16");
        f.resume = bad("17");
        f.mke2fs = bad("18");
        f.lvm_devices = bad("19");
        f.lvm_backups = BTreeMap::from([("vg".into(), bad("20"))]);
        f.grub_drop_ins = BTreeMap::from([("a.cfg".into(), bad("21"))]);
        f.grub_cfg.insert("//boot/x".into(), bad("22"));
        f.loader_entries = BTreeMap::from([("a.conf".into(), bad("23"))]);
        f.esps[0].csv = BTreeMap::from([("BOOT".into(), bad("24"))]);
        f.esps[0].stubs = BTreeMap::from([("BOOT".into(), bad("25"))]);
        f.unread.push(("a copy".into(), "26".into()));
        let all = [
            "i-want-my-lvm (1)",
            "Mondo's copy of /etc/fstab (2)",
            "BOOTLOADER.MBR (3)",
            "the log's list of partition tables (4)",
            "the log's list of mounts (5)",
            "the log's kernel command line (6)",
            "the log's list of swaps (7)",
            "the log's list of md arrays (8)",
            "the log's /proc/partitions (9)",
            "the log's df (10)",
            "the log's df -i (11)",
            "/etc/hostname (12)",
            "/etc/default/grub (13)",
            "grubenv (14)",
            "/etc/kernel/cmdline (15)",
            "/etc/selinux/config (16)",
            "/etc/initramfs-tools/conf.d/resume (17)",
            "/etc/mke2fs.conf (18)",
            "/etc/lvm/devices/system.devices (19)",
            "/etc/lvm/backup/vg (20)",
            "/etc/default/grub.d/a.cfg (21)",
            "/boot/x (22)",
            "/boot/loader/entries/a.conf (23)",
            "EFI/BOOT/BOOTX64.CSV (24)",
            "EFI/BOOT/grub.cfg (25)",
            "a copy (26)",
        ];
        assert_eq!(not_read(&f), all.join(", "));

        // These two are refused where the log's list of arrays can't be read either.
        let mut f = ubuefi();
        f.df_inodes = bad("1");
        f.raidtab = bad("2");
        f.mdadm = bad("3");
        f.hostname = bad("4");
        let all = "the log's df -i (1), /etc/raidtab (2), mdadm.conf (3), /etc/hostname (4)";
        assert_eq!(not_read(&f), all);
    }

    #[test]
    fn a_line_that_is_not_understood_is_an_open_point() {
        // autorewritten
        fn odd<T>(what: &str, line: u32) -> Found<T> {
            Found::Bad(Bad::NotUnderstood(NotUnderstood {
                what: what.into(),
                line,
                text: "a\tb".into(),
            }))
        }
        let mut f = deb();
        f.selinux = odd("its config", 7);
        f.hostname = odd("its name", 1);
        // No line of this one is wrong, but the whole.
        f.resume = odd("its resume", 0);
        let v = made(&f, &[]);
        assert_eq!(
            told(&v, "not_understood", "what"),
            "not understood, and so not used: its name, line 1: a\\011b; its config, line 7: a\\011b"
        );
        assert_eq!(told(&v, "not_understood", "from"), "file");
        assert_eq!(told(&v, "not_understood", "source"), "the files named");
        assert_eq!(not_read(&f), "/etc/initramfs-tools/conf.d/resume (a\\011b)");

        let v = made(&deb(), &[]);
        assert!(!open(&v).contains(&"not_understood"));
        assert!(!notes(&v).contains(&"not_read"));
    }
}
