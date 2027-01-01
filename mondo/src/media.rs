//! The media: which ones there are, that they belong together, and where on
//! them each set, list and slice is.  All of it before anything is written.

use crate::codec::{Codec, STREAM_MAX, Tools};
use crate::entry::{Entry, Kind, no_slash, show};
use crate::gzip::Gunzip;
use crate::layout::{Names, Small, mountlist};
use crate::lists::{self, FILELIST_MAX};
use crate::report::{Code, Item, Refusal};
use crate::room;
use crate::set::{self, DataError, DataSink, SetDamage, SetReader, SinkError, Step};
use crate::slices::{BigFile, Part, is_device, parse_slice0};
use crate::source::{FileSource, Range, Source, open_regular};
use crate::star;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The most `images/all.tar.gz` may unpack to; the real one has 27 MB.
const RECORDS_MAX: u64 = 4 << 30;
const CFG_MAX: u64 = 1 << 20;
/// Room for any of the small files, slice 0 included.
const SMALL_MAX: u64 = 4096;

/// What `layout` reads of `images/all.tar.gz`, and the most of each.
pub(crate) const LAYOUT_RECORDS: [&str; 7] = [
    "tmp/mondorestore.cfg",
    "tmp/mountlist.txt",
    "tmp/i-want-my-lvm",
    "etc/fstab",
    "etc/mke2fs.conf",
    "etc/raidtab",
    "BOOTLOADER.MBR",
];
const LAYOUT_RECORD_MAX: u64 = 1 << 20;

/// Why `small_files` gives nothing for a name that is no file.  Whoever asked
/// for it may have another name to try, or have wanted to know just this.
pub(crate) const IS_LINK: &str = "it is a symbolic link";
pub(crate) const IS_DIR: &str = "it is a directory";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Afio,
    Star,
}

/// A file on one of the media.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Index into `Media::discs`.
    pub medium: usize,
    /// Below that medium's directory, made by us from a number.
    pub rel: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetFile {
    pub number: u32,
    pub format: Format,
    /// From the name.  For star it says nothing (always bzip2): the first
    /// bytes decide there.
    pub codec: Option<Codec>,
    pub place: Place,
    pub size: u64,
    pub filelist: Option<Place>,
    pub xattrs: Option<Place>,
    pub acls: Option<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Medium {
    /// `THIS-CD-NUMBER`, from 1.
    pub number: u32,
    pub dir: PathBuf,
}

/// What `mondorestore.cfg` says that matters here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Records {
    pub files: Option<u64>,
    pub last_set: Option<u32>,
    pub media_type: Option<String>,
    /// `acl` and `xattr`: whether the backup was made with `-z`.
    pub acl: bool,
    pub xattr: bool,
    pub made: Option<String>,
}

/// A backup that passed every check that comes before writing.
#[derive(Debug)]
pub struct Media {
    /// By number, 1 to the last with none missing.
    pub discs: Vec<Medium>,
    pub serial: Option<String>,
    pub records: Records,
    /// By number, 0 to the last with none missing.
    pub sets: Vec<SetFile>,
    /// By number.  Partition images are among them (`Slice0::is_image`).
    pub bigs: Vec<BigFile>,
    /// Lines of `biggielist.txt` no slice 0 has the name of.
    pub missing_bigs: Vec<Vec<u8>>,
    /// The file lists have fewer names than the records count, or nobody can say.
    pub short_lists: bool,
    pub big_xattrs: Option<Place>,
    pub big_acls: Option<Place>,
    /// `archives/0.mondoarchive.log` of the last medium that has one: the
    /// fullest.  For `layout`, as the next.
    pub log: Option<Place>,
    /// What `layout` reads of `images/all.tar.gz`, by its name there: all it
    /// looks for, also what isn't there.
    pub record_files: BTreeMap<String, Small>,
    /// Disagreements that do no harm, for the report.
    pub notes: Vec<Item>,
}

/// A number as Mondo writes it: digits alone, no sign.  Leading zeros pass.
fn parse<T: std::str::FromStr>(b: &[u8]) -> Option<T> {
    if !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(b).ok()?.parse().ok()
}

/// Numbers that aren't there; hostile ones can leave four billion out.
#[derive(Default)]
struct Gaps {
    count: u64,
    shown: Vec<String>,
}

impl Gaps {
    /// FROM up to and without TO; nothing if there's nothing between.
    fn add(&mut self, from: u64, to: u64) {
        // autorewritten
        if from >= to {
            return;
        }
        self.count += to - from;
        let last = to - 1;
        match self.shown.len() {
            0..10 if from == last => self.shown.push(from.to_string()),
            0..10 => self.shown.push(format!("{from} to {last}")),
            10 => self.shown.push("and more".into()),
            _ => {}
        }
    }

    fn show(&self) -> String {
        self.shown.join(", ")
    }

    fn refuse(&self, code: &'static str, what: &str) -> Result<(), Refusal> {
        if self.count == 0 {
            return Ok(());
        }
        let text = format!("these {what} are missing: {}", self.show());
        Err(Refusal::new(code, text))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum List {
    Files,
    Xattrs,
    Acls,
}

/// What the media hold, by number.
#[derive(Default)]
struct Found {
    sets: BTreeMap<u32, (Format, Option<Codec>, Place)>,
    /// By the big file's number, then the slice's.
    slices: BTreeMap<u32, BTreeMap<u32, (Option<Codec>, Place)>>,
    /// No number: the big files'.
    lists: HashMap<(List, Option<u32>), Place>,
}

/// What a file in `archives/` is, by its name.
#[derive(Debug, PartialEq, Eq)]
enum Name<'a> {
    /// Number, format, suffix.
    Set(u32, Format, &'a str),
    /// `.tar.bz2`, from before Mondo 1.12.
    OldSet,
    List(List, Option<u32>),
    /// The file's number, the slice's, the suffix.
    Slice(u32, u32, &'a str),
    /// Mondo's too, and not needed.
    Other,
    Unknown,
}

impl<'a> Name<'a> {
    fn of(name: &'a str) -> Self {
        Self::known(name).unwrap_or(Self::Unknown)
    }

    fn known(name: &'a str) -> Option<Self> {
        // autorewritten
        if matches!(
            name,
            "THIS-CD-NUMBER"
                | "SERIAL-STRING"
                | "NOT-THE-LAST"
                | "filelist.full.gz"
                | "filelist.full"
                | "biggielist.txt"
                | "mondoarchive.log"
        ) {
            return Some(Self::Other);
        }
        if let Some(rest) = name.strip_prefix("slice-") {
            return Self::slice(rest);
        }
        if let Some(n) = name.strip_prefix("filelist.") {
            return Some(Self::List(List::Files, Some(Self::number(n, 1)?)));
        }
        for (prefix, kind) in [("xattr_list.", List::Xattrs), ("acl_list.", List::Acls)] {
            if let Some(rest) = name.strip_prefix(prefix) {
                let n = match rest.strip_suffix(".gz")? {
                    "big" => None,
                    n => Some(Self::number(n, 1)?),
                };
                return Some(Self::List(kind, n));
            }
        }
        let (n, rest) = name.split_once('.')?;
        let n = Self::number(n, 1)?;
        // Level 0 leaves a dot at the end, which some file systems drop.
        let (format, suffix) = rest.split_once('.').unwrap_or((rest, ""));
        match format {
            "afio" => Some(Self::Set(n, Format::Afio, suffix)),
            "star" => Some(Self::Set(n, Format::Star, suffix)),
            "tar" => Some(Self::OldSet),
            "mondoarchive" if suffix == "log" => Some(Self::Other),
            _ => None,
        }
    }

    /// `0000001.00002.dat.gz`: what follows `slice-`.
    fn slice(rest: &'a str) -> Option<Self> {
        let mut words = rest.splitn(4, '.');
        let file = Self::number(words.next()?, 7)?;
        let part = Self::number(words.next()?, 5)?;
        if words.next()? != "dat" {
            return None;
        }
        // As with the sets, the dot can be there without a suffix.
        Some(Self::Slice(file, part, words.next().unwrap_or_default()))
    }

    /// The number S, filled up with zeros to WIDTH digits.  With more or
    /// fewer zeros it's none, or two names would be one set.
    fn number(s: &str, width: usize) -> Option<u32> {
        let n: u32 = parse(s.as_bytes())?;
        (format!("{n:0width$}") == s).then_some(n)
    }
}

fn twice(what: &str, a: &Place, b: &Place, discs: &[Medium]) -> Refusal {
    let show = |p: &Place| format!("{} on medium {}", p.rel, discs[p.medium].number);
    let text = format!("{what} is there twice: {} and {}", show(a), show(b));
    Refusal::new("set_twice", text)
}

fn small_file(top: &Path, rel: &str) -> io::Result<Vec<u8>> {
    let src = open_regular(top, rel)?;
    if src.size() > SMALL_MAX {
        return Err(io::Error::other("it is too long"));
    }
    let mut b = Vec::new();
    Range::whole(Arc::new(src)).read_to_end(&mut b)?;
    Ok(b)
}

/// The medium in DIR, by the number it gives itself.
fn medium(dir: &Path) -> Result<Medium, Refusal> {
    // autorewritten
    const REL: &str = "archives/THIS-CD-NUMBER";
    let no = |why: String| {
        let text = format!("{} isn't a Mondo medium: {why}", dir.display());
        Refusal::new("not_a_medium", text)
    };
    let text = small_file(dir, REL).map_err(|e| no(format!("{REL}: {e}")))?;
    let number = parse(text.trim_ascii()).filter(|&n| n > 0);
    Ok(Medium {
        number: number.ok_or_else(|| no(format!("{REL} holds no number")))?,
        dir: dir.to_owned(),
    })
}

/// The media in DIRS by number: 1 to the last, none missing or twice.
fn discs(dirs: &[PathBuf]) -> Result<Vec<Medium>, Refusal> {
    // autorewritten
    let discs: Result<Vec<_>, _> = dirs.iter().map(|d| medium(d)).collect();
    let mut discs = discs?;
    discs.sort_by_key(|d| d.number);
    for pair in discs.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if a.number == b.number {
            let (n, a, b) = (a.number, a.dir.display(), b.dir.display());
            let text = format!("{a} and {b} are both medium {n}");
            return Err(Refusal::new("medium_twice", text));
        }
    }
    let mut missing = Gaps::default();
    let mut next = 1;
    for d in &discs {
        missing.add(next, d.number.into());
        next = u64::from(d.number) + 1;
    }
    missing.refuse("medium_missing", "media")?;
    let Some(last) = discs.last().map(|d| d.number) else {
        return Err(Refusal::new("medium_missing", "no medium was given"));
    };
    for d in &discs {
        let n = d.number;
        // Only that it exists counts, as for Mondo.
        let mark = d.dir.join("archives/NOT-THE-LAST");
        let more = mark.symlink_metadata().is_ok();
        let text = match (more, n == last) {
            (true, true) => format!("medium {n} isn't the last one; the ones after it are missing"),
            (false, false) => format!("medium {n} says it is the last one, and it isn't"),
            _ => continue,
        };
        return Err(Refusal::new("medium_missing", text));
    }
    Ok(discs)
}

/// What is needed of `images/all.tar.gz`.  Of a name that is there twice, the last one.
#[derive(Default)]
struct AllTar {
    cfg: Option<Vec<u8>>,
    bigs: Option<Vec<u8>>,
    /// The other `LAYOUT_RECORDS` that are there.
    for_layout: BTreeMap<String, Small>,
}

impl AllTar {
    /// Takes them out of TAR.  The error says why TAR can't be read to its end, or why one
    /// of the two that `unpack` goes by can't; what came before stays.
    fn fill(&mut self, tar: &mut star::Reader) -> Result<(), String> {
        // autorewritten
        loop {
            let e = match tar.step().map_err(|e| e.text)? {
                Step::Entry(e) => e,
                Step::Skipped { .. } => continue,
                Step::End(_) => return Ok(()),
            };
            let mut whole = |max| {
                let mut keep = Keep::new(max);
                match tar.data(&mut keep) {
                    Ok(_) => Ok(keep.bytes),
                    Err(e) => Err(format!("one of the records: {}", why(e))),
                }
            };
            let name = std::str::from_utf8(e.path.bytes()).unwrap_or_default();
            match (name, &e.kind) {
                ("tmp/mondorestore.cfg", Kind::File) => self.cfg = Some(whole(CFG_MAX)?),
                ("tmp/biggielist.txt", Kind::File) => self.bigs = Some(whole(FILELIST_MAX)?),
                (name, kind) if LAYOUT_RECORDS.contains(&name) => {
                    // `unpack` has no use for it: a bad one is no damage to
                    // tell of, unless the next step finds it too.
                    let small = if *kind == Kind::File {
                        let mut keep = Keep::new(LAYOUT_RECORD_MAX);
                        let got = tar.data(&mut keep);
                        keep.small(got.map(|_| ()))
                    } else {
                        no_file(kind)
                    };
                    self.for_layout.insert(name.into(), small);
                }
                _ => {}
            }
        }
    }
}

impl Media {
    /// The media in DIRS, in any order.
    ///
    /// # Errors
    ///
    /// Every reason not to start: docs/design/mondo-unpack.md, "Refusals".
    pub fn open(dirs: &[PathBuf], tools: &Tools) -> Result<Self, Refusal> {
        // autorewritten
        let mut m = Self {
            discs: discs(dirs)?,
            serial: None,
            records: Records::default(),
            sets: Vec::new(),
            bigs: Vec::new(),
            missing_bigs: Vec::new(),
            short_lists: false,
            big_xattrs: None,
            big_acls: None,
            log: None,
            record_files: BTreeMap::new(),
            notes: Vec::new(),
        };
        m.serial = m.one_serial()?;
        let big_names = m.read_records()?;
        let found = m.scan()?;
        m.take_sets(&found, big_names.as_deref())?;
        m.take_bigs(&found)?;
        m.big_xattrs = found.lists.get(&(List::Xattrs, None)).cloned();
        m.big_acls = found.lists.get(&(List::Acls, None)).cloned();
        m.compare(big_names.as_deref());
        m.programs(tools)?;
        Ok(m)
    }

    fn note(&mut self, text: impl Into<String>) {
        self.notes.push(Item::general(Code::Records, text));
    }

    /// The serial string that all media have, to be shown.
    fn one_serial(&mut self) -> Result<Option<String>, Refusal> {
        // autorewritten
        // An empty one says as little as none.
        let serial = |d: &Medium| {
            let text = small_file(&d.dir, "archives/SERIAL-STRING").ok()?;
            Some(text.trim_ascii().to_vec()).filter(|s| !s.is_empty())
        };
        let first = serial(&self.discs[0]);
        for d in &self.discs[1..] {
            let text = match (&first, &serial(d)) {
                (Some(a), Some(b)) if a == b => continue,
                (Some(_), Some(_)) => {
                    format!("medium {} is from another backup than medium 1", d.number)
                }
                _ => "not every medium has a serial string".into(),
            };
            return Err(Refusal::new("mixed_backups", text));
        }
        if first.is_none() {
            self.note("the medium has no serial string, so nothing says which backup it is of");
        }
        Ok(first.map(|s| show(&s)))
    }

    /// `images/all.tar.gz`: the configuration, checked, and the names of the
    /// big files.
    fn read_records(&mut self) -> Result<Option<Vec<Vec<u8>>>, Refusal> {
        // autorewritten
        const REL: &str = "images/all.tar.gz";
        let no = |text: String| Refusal::new("no_records", text);
        let src = open_regular(&self.discs[0].dir, REL)
            .map_err(|e| no(format!("medium 1 has no {REL} that can be read: {e}")))?;
        let unpacked = Gunzip::new(Range::whole(Arc::new(src)), RECORDS_MAX);
        let mut tar = star::Reader::new(star::Input::Packed(Box::new(unpacked)));
        let mut all = AllTar::default();
        let damage = all.fill(&mut tar).err();

        let Some(cfg) = all.cfg else {
            let why = damage.map_or_else(String::new, |e| format!(": {e}"));
            return Err(no(format!("{REL} has no mondorestore.cfg{why}")));
        };
        // Past the damage nobody knows what there was.
        let unseen = damage.as_ref().map_or(Small::Absent, |e| {
            Small::Unreadable(format!("{REL} is damaged before it: {e}"))
        });
        self.record_files = LAYOUT_RECORDS
            .map(|name| (name.to_owned(), unseen.clone()))
            .into();
        self.record_files.extend(all.for_layout);
        let name = LAYOUT_RECORDS[0].to_owned();
        self.record_files.insert(name, Small::Bytes(cfg.clone()));

        if let Some(e) = damage {
            self.note(format!("{REL} is damaged after its configuration: {e}"));
        }
        self.configure(&cfg)?;
        let bigs = all.bigs.or_else(|| self.last_biggielist());
        bigs.map(|b| lists::names(&mut b.as_slice()))
            .transpose()
            .map_err(|e| no(format!("the list of big files can't be used: {e}")))
    }

    /// The list of the big files that the last medium has by itself.
    fn last_biggielist(&self) -> Option<Vec<u8>> {
        let src = open_regular(&self.discs.last()?.dir, "archives/biggielist.txt").ok()?;
        // One byte more than it may have: a longer one is to be refused, not cut.
        let mut src = Range::new(Arc::new(src), 0, FILELIST_MAX + 1);
        let mut b = Vec::new();
        src.read_to_end(&mut b).ok()?;
        Some(b)
    }

    /// `mondorestore.cfg`: `key value`, one a line.
    fn configure(&mut self, cfg: &[u8]) -> Result<(), Refusal> {
        // autorewritten
        let r = &mut self.records;
        let mut full = false;
        for line in String::from_utf8_lossy(cfg).lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            let value = value.trim();
            let yes = || matches!(&value.to_ascii_lowercase()[..], "true" | "yes" | "1");
            match key {
                "files-in-filelist" => r.files = value.parse().ok(),
                "last-filelist-number" => r.last_set = value.parse().ok(),
                "backup-media-type" => r.media_type = Some(value.to_owned()),
                "acl" => r.acl = yes(),
                "xattr" => r.xattr = yes(),
                "datestamp" => r.made = Some(value.to_owned()).filter(|v| !v.is_empty()),
                "differential" if value == "0" => full = true,
                "differential" => {
                    let text = format!(
                        "the backup is marked differential (\"{}\"): it only has what \
                         changed since a full one.  Mondo also marks one so that was \
                         made with -D before there was a full one, though it is full; \
                         the media don't tell which it is",
                        show(value.as_bytes())
                    );
                    return Err(Refusal::new("differential", text));
                }
                _ => {}
            }
        }
        if let Some(t @ ("tape" | "udev" | "cdstream")) = r.media_type.as_deref() {
            let text = format!("backups of the kind \"{t}\" can't be read");
            return Err(Refusal::new("media_type", text));
        }
        if r.last_set.is_none() {
            let top = small_file(&self.discs[0].dir, "LAST-FILELIST-NUMBER").ok();
            r.last_set = top.and_then(|b| parse(b.trim_ascii()));
        }
        if !full {
            self.note("the records don't say whether the backup is differential; taken as full");
        }
        Ok(())
    }

    /// What is in every medium's `archives/`, by name.
    fn scan(&mut self) -> Result<Found, Refusal> {
        // autorewritten
        let mut found = Found::default();
        let (mut odd, mut odd_shown) = (0u64, Vec::new());
        for (medium, d) in self.discs.iter().enumerate() {
            let top = d.dir.join("archives");
            let gone = |e: io::Error| {
                let text = format!("{} can't be read: {e}", top.display());
                Refusal::new("not_a_medium", text)
            };
            for e in top.read_dir().map_err(gone)? {
                let raw = e.map_err(gone)?.file_name();
                // One that isn't UTF-8 is as unknown as an empty one.
                let name = raw.to_str().unwrap_or_default();
                let kind = Name::of(name);
                if kind == Name::Unknown {
                    odd += 1;
                    if odd_shown.len() < 5 {
                        odd_shown.push(show(raw.as_encoded_bytes()));
                    }
                    continue;
                }
                let place = Place {
                    medium,
                    rel: format!("archives/{name}"),
                };
                if name == "0.mondoarchive.log" {
                    self.log = Some(place);
                } else {
                    self.sort_in(&mut found, &kind, place)?;
                }
            }
        }
        if odd > 0 {
            let shown = odd_shown.join(", ");
            self.note(format!(
                "{odd} files in archives/ aren't Mondo's and weren't read: {shown}"
            ));
        }
        Ok(found)
    }

    /// Puts the file at PLACE where its name says it belongs.
    fn sort_in(&self, found: &mut Found, name: &Name<'_>, place: Place) -> Result<(), Refusal> {
        // autorewritten
        let refused = |why: &str| {
            // The suffix can be anything.
            let text = format!("{} {why}", show(place.rel.as_bytes()));
            Refusal::new("unknown_suffix", text)
        };
        let codec = |suffix: &str| {
            Codec::from_suffix(suffix).ok_or_else(|| refused("isn't packed in a way Mondo has"))
        };
        match *name {
            Name::Set(n, format, suffix) => {
                let set = (format, codec(suffix)?, place.clone());
                if let Some((.., other)) = found.sets.insert(n, set) {
                    return Err(twice(&format!("set {n}"), &other, &place, &self.discs));
                }
            }
            Name::OldSet => return Err(refused("is of a kind only very old Mondos made")),
            Name::List(kind, n) => {
                // Every later medium has the big files' again.
                found.lists.insert((kind, n), place);
            }
            Name::Slice(n, part, suffix) => {
                let slice = (codec(suffix)?, place.clone());
                if let Some((_, other)) = found.slices.entry(n).or_default().insert(part, slice) {
                    let what = format!("slice {part} of big file {n}");
                    return Err(twice(&what, &other, &place, &self.discs));
                }
            }
            Name::Other | Name::Unknown => {}
        }
        Ok(())
    }

    fn take_sets(&mut self, found: &Found, bigs: Option<&[Vec<u8>]>) -> Result<(), Refusal> {
        // autorewritten
        let mut missing = Gaps::default();
        // One past the last set that is there.
        let mut next = 0;
        for (&n, (format, codec, place)) in &found.sets {
            missing.add(next, n.into());
            next = u64::from(n) + 1;
            let size = self.size(place, "set_missing")?;
            let list = |kind| found.lists.get(&(kind, Some(n))).cloned();
            self.sets.push(SetFile {
                number: n,
                format: *format,
                codec: *codec,
                place: place.clone(),
                size,
                filelist: list(List::Files),
                xattrs: list(List::Xattrs),
                acls: list(List::Acls),
            });
        }
        // One past the last set by the lists: Mondo makes a set's only if there is such a set.
        let lists = found.lists.keys().filter_map(|&(_, n)| n).max();
        let lists = lists.map_or(0, |n| u64::from(n) + 1);
        // And by the records.
        let end = match self.records.last_set {
            Some(last) => self.end_by_records(last.into(), next, bigs),
            // There is always a set 0.
            None => 1,
        };
        missing.add(next, end.max(lists));
        missing.refuse("set_missing", "file sets")?;
        if self.records.last_set.is_none() {
            self.without_last_set(next - 1, bigs)?;
        }
        let mut unlisted = Gaps::default();
        for s in self.sets.iter().filter(|s| s.filelist.is_none()) {
            unlisted.add(s.number.into(), u64::from(s.number) + 1);
        }
        if unlisted.count > 0 {
            self.note(format!(
                "no file list for these sets, so nothing says if a file is missing from them: {}",
                unlisted.show()
            ));
        }
        Ok(())
    }

    /// One past the last set there has to be, when the records say it is LAST and the
    /// sets that are there end before NEXT.
    fn end_by_records(&mut self, last: u64, next: u64, bigs: Option<&[Vec<u8>]>) -> u64 {
        // autorewritten
        let end = last + 1;
        if next > end {
            let more = next - end;
            self.note(format!(
                "{more} sets past the last one the records have ({last}); they're restored too"
            ));
        }
        // Mondo drops an empty last list without lowering the number.
        // A lost set looks the same, but for the files it takes away.
        let counts = || (self.records.files, self.count_listed(bigs));
        let none_lost = || matches!(counts(), (Some(all), Some(listed)) if all <= listed);
        if next > 0 && next == last && none_lost() {
            self.note(format!(
                "the records count set {last}, which had no files in it and isn't there"
            ));
            return last;
        }
        end
    }

    /// The records don't say which set is the last.  Their count of files can still tell
    /// that more is missing after LAST, the last one there is.
    fn without_last_set(&mut self, last: u64, bigs: Option<&[Vec<u8>]>) -> Result<(), Refusal> {
        // autorewritten
        match (self.records.files, self.count_listed(bigs)) {
            (Some(all), Some(listed)) if all > listed => {
                let text = format!(
                    "the records count {all} files, the file lists {listed}, and nothing \
                     says how many sets there were: some are missing after set {last}"
                );
                Err(Refusal::new("set_missing", text))
            }
            _ => {
                self.note(
                    "the records don't say how many file sets there are, so one missing at the \
                     end may go unseen",
                );
                Ok(())
            }
        }
    }

    /// The files in the sets' lists and in BIGS, Mondo's list of the big
    /// ones: what the records' own count is of.  `None` as `count_names`.
    fn count_listed(&self, bigs: Option<&[Vec<u8>]>) -> Option<u64> {
        let bigs = bigs.unwrap_or_default().iter();
        let regular = bigs.filter(|n| !is_device(n)).count() as u64;
        Some(self.count_names()?.saturating_add(regular))
    }

    /// The lines of all the sets' file lists; `None` if one can't be read,
    /// which the comparison with its set will say.
    fn count_names(&self) -> Option<u64> {
        // autorewritten
        let mut lines = 0;
        // They can be long, so none is held whole.
        let mut buf = vec![0; 64 << 10];
        for s in &self.sets {
            let list = self.file(s.filelist.as_ref()?).ok()?;
            let list = Range::whole(Arc::new(list));
            let (mut at, mut last) = (0, b'\n');
            loop {
                let n = list.peek(at, &mut buf).ok()?;
                let Some(&end) = buf[..n].last() else {
                    break;
                };
                lines += buf[..n].iter().map(|&b| u64::from(b == b'\n')).sum::<u64>();
                last = end;
                at += n as u64;
            }
            // The last line may have no newline.
            lines += u64::from(last != b'\n');
        }
        Some(lines)
    }

    /// The mount points by Mondo's list, and whether each one's file system
    /// finds a file's blocks by a map, as ext2 does.
    fn mounts(&self) -> Vec<(Vec<u8>, bool)> {
        // autorewritten
        let Some(Small::Bytes(list)) = self.record_files.get("tmp/mountlist.txt") else {
            return Vec::new();
        };
        let rows = mountlist::parse(list).unwrap_or_default();
        rows.iter()
            .filter_map(|r| {
                let at = r.mount.strip_prefix('/')?;
                let on_map = matches!(r.format.as_str(), "ext2" | "ext3");
                Some((at.into(), on_map))
            })
            .collect()
    }

    fn take_bigs(&mut self, found: &Found) -> Result<(), Refusal> {
        // autorewritten
        let mounts = self.mounts();
        for (&number, slices) in &found.slices {
            let no = |text: String| {
                Refusal::new("slice0", format!("slice 0 of big file {number}: {text}"))
            };
            // A packed one counts as missing too.
            let Some((None, first)) = slices.get(&0) else {
                return Err(no("it's missing, and only it says what the file is".into()));
            };
            let bytes = small_file(&self.discs[first.medium].dir, &first.rel)
                .map_err(|e| no(format!("can't be read: {e}")))?;
            let info = parse_slice0(&bytes).map_err(no)?;
            let (parts, cut) = self.parts(slices, &info.name)?;
            let places = mounts.iter().map(|(at, _)| at.as_slice());
            let on = room::deepest(places, no_slash(&info.name));
            self.bigs.push(BigFile {
                had_holes: info.had_holes(on.is_some_and(|i| mounts[i].1)),
                number,
                info,
                parts,
                cut,
            });
        }
        Ok(())
    }

    /// The data slices of the big file NAME, from 1 to the empty one that
    /// ends it; or up to one that is missing, and that this cuts it.
    fn parts(
        &mut self,
        slices: &BTreeMap<u32, (Option<Codec>, Place)>,
        name: &[u8],
    ) -> Result<(Vec<Part>, Option<String>), Refusal> {
        // autorewritten
        let mut parts = Vec::new();
        for n in 1.. {
            let Some((codec, place)) = slices.get(&n) else {
                return Ok((parts, Some(format!("slice {n} is missing"))));
            };
            let size = self.size(place, "slice0")?;
            // A packed one is never the end, even with no bytes in it.
            if size == 0 && codec.is_none() {
                let after = slices.range(n..).count() - 1;
                if after > 0 {
                    let name = show(name);
                    self.note(format!("{after} slices after the end of {name}; not read"));
                }
                break;
            }
            parts.push(Part {
                medium: place.medium,
                rel: place.rel.clone(),
                codec: *codec,
                size,
            });
        }
        Ok((parts, None))
    }

    fn size(&self, place: &Place, code: &'static str) -> Result<u64, Refusal> {
        match self.file(place) {
            Ok(f) => Ok(f.size()),
            Err(e) => Err(Refusal::new(
                code,
                format!("{} can't be read: {e}", place.rel),
            )),
        }
    }

    /// The records' counts and names against what is there.
    fn compare(&mut self, big_names: Option<&[Vec<u8>]>) {
        // autorewritten
        let listed = big_names.unwrap_or_default();
        let known: HashSet<&[u8]> = listed.iter().map(Vec::as_slice).collect();
        let there: HashSet<&[u8]> = self.bigs.iter().map(|b| &b.info.name[..]).collect();
        let extra = there.difference(&known).count();
        let missing = listed.iter().filter(|n| !there.contains(&n[..]));
        self.missing_bigs = missing.cloned().collect();
        if big_names.is_none() {
            self.note("there is no list of the big files, so nothing says if one is missing");
        } else if extra > 0 {
            self.note(format!("{extra} big files aren't in Mondo's list of them"));
        }

        let files = self.records.files;
        let listed = self.count_listed(big_names);
        self.short_lists = listed.is_none_or(|n| files.is_some_and(|all| n < all));
        if let Some((files, listed)) = files.zip(listed).filter(|(all, n)| all != n) {
            self.note(format!(
                "the records count {files} files, the file lists {listed}"
            ));
        }
    }

    /// Every program the backup needs is there.
    fn programs(&self, tools: &Tools) -> Result<(), Refusal> {
        // autorewritten
        let sets = self.sets.iter().filter_map(|s| match s.format {
            Format::Afio => s.codec,
            Format::Star => self.codec_of_star(&s.place),
        });
        let written = self.bigs.iter().filter(|b| !b.info.is_image());
        let slices = written.flat_map(|b| &b.parts).filter_map(|p| p.codec);
        let mut missing: Vec<_> = sets
            .chain(slices)
            .filter_map(|codec| tools.missing(codec))
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if missing.is_empty() {
            return Ok(());
        }
        let text = format!(
            "the backup needs a program that isn't here: {}",
            missing.join(", ")
        );
        Err(Refusal::new("no_program", text))
    }

    /// How the star set at PLACE is packed, by its first bytes: its name says
    /// what the user chose, not what star did.  One that can't be read needs
    /// no program.
    fn codec_of_star(&self, place: &Place) -> Option<Codec> {
        // As long as the longest magic number, lzop's.
        let mut head = [0; 9];
        let set = Range::whole(Arc::new(self.file(place).ok()?));
        let n = set.peek(0, &mut head).ok()?;
        Codec::from_magic(&head[..n])
    }

    /// # Errors
    ///
    /// The file is gone, or isn't a regular file.
    pub fn file(&self, place: &Place) -> io::Result<FileSource> {
        let Some(disc) = self.discs.get(place.medium) else {
            return Err(io::Error::other("a medium that isn't there"));
        };
        open_regular(&disc.dir, &place.rel)
    }

    /// The reader for SET, with its file list to look names up in (a star
    /// set can have cut ones).
    ///
    /// # Errors
    ///
    /// The set can't be opened.
    pub fn reader(&self, set: &SetFile, tools: &Tools) -> Result<Box<dyn SetReader>, SetDamage> {
        // autorewritten
        let src = self.file(&set.place).map_err(|e| SetDamage {
            offset: 0,
            text: format!("can't be opened: {e}"),
        })?;
        let src = Arc::new(src);
        if set.format == Format::Afio {
            return set::open(src, set, tools);
        }
        // Whether it can be opened matters only once a name is looked up.
        let list = set.filelist.as_ref().map(|p| self.file(p));
        let names = move || match list {
            Some(Ok(f)) => names_in(f),
            Some(Err(e)) => Err(e.to_string()),
            None => Err("the set has no file list".into()),
        };
        let star = star::open(src, tools)?.with_names(Box::new(names));
        Ok(Box::new(star))
    }

    /// The names in SET's file list; `None` if it has none.
    ///
    /// # Errors
    ///
    /// It can't be read, or is too long to be one.
    pub fn names(&self, set: &SetFile) -> Result<Option<Vec<Vec<u8>>>, String> {
        let Some(place) = &set.filelist else {
            return Ok(None);
        };
        let list = self.file(place).map_err(|e| e.to_string())?;
        names_in(list).map(Some)
    }

    /// An attribute list, unpacked.
    ///
    /// # Errors
    ///
    /// It can't be opened.
    pub fn list(&self, place: &Place) -> io::Result<impl BufRead + use<>> {
        let f = self.file(place)?;
        let unpacked = Gunzip::new(Range::whole(Arc::new(f)), STREAM_MAX);
        Ok(BufReader::with_capacity(64 << 10, unpacked))
    }

    /// The bytes of the sets and slices, for the progress lines.
    pub fn total(&self) -> u64 {
        let sets = self.sets.iter().map(|s| s.size);
        let parts = self.bigs.iter().flat_map(|b| &b.parts).map(|p| p.size);
        sets.chain(parts).fold(0, u64::saturating_add)
    }

    /// Small files of the system, out of the sets NAMES has them in; WANTED
    /// has each path and the most bytes it may have, and all of them together
    /// may have TOTAL.  Every path wanted is in what comes back.  A set is
    /// walked no further than its last one.
    pub fn small_files(
        &self,
        tools: &Tools,
        names: &Names,
        wanted: &[(String, u64)],
        total: u64,
    ) -> BTreeMap<String, Small> {
        // autorewritten
        let mut taken = Taken {
            files: BTreeMap::new(),
            left: total,
        };
        let mut sets: BTreeMap<u32, BTreeMap<&str, u64>> = BTreeMap::new();
        for (path, max) in wanted {
            let small = match names.kept.get(path) {
                Some(Some(n)) => {
                    sets.entry(*n).or_default().insert(path, *max);
                    continue;
                }
                Some(None) => Small::Unreadable("it was backed up as a big file".into()),
                None => Small::Absent,
            };
            taken.files.insert(path.clone(), small);
        }
        for (n, want) in sets {
            let why = match self.sets.iter().find(|s| s.number == n) {
                Some(set) => match self.take_small(set, tools, &want, &mut taken) {
                    Ok(()) => format!("the file list of set {n} has it, the set doesn't"),
                    Err(e) => format!("set {n} is damaged before it: {}", e.text),
                },
                None => format!("there is no set {n}"),
            };
            for path in want.into_keys() {
                let file = taken.files.entry(path.to_owned());
                file.or_insert_with(|| Small::Unreadable(why.clone()));
            }
        }
        taken.files
    }

    /// Those of WANT that SET has, into TAKEN.
    ///
    /// # Errors
    ///
    /// The last damage met.  What came before it is taken all the same.
    fn take_small(
        &self,
        set: &SetFile,
        tools: &Tools,
        want: &BTreeMap<&str, u64>,
        taken: &mut Taken,
    ) -> Result<(), SetDamage> {
        // autorewritten
        let mut links = Links::new();
        let by_name = taken.by_name(&mut *self.reader(set, tools)?, want, &mut links);
        if links.is_empty() {
            return by_name;
        }
        // Their data came with another name, before them: they are taken from there.
        let by_link = taken.by_link(&mut *self.reader(set, tools)?, links);
        by_link.and(by_name)
    }
}

/// The names in the file list F.
fn names_in(f: FileSource) -> Result<Vec<Vec<u8>>, String> {
    lists::names(&mut BufReader::new(Range::whole(Arc::new(f))))
}

/// The next member that is an entry; `None` at the set's end.
fn next_entry(set: &mut dyn SetReader) -> Result<Option<Box<Entry>>, SetDamage> {
    loop {
        match set.step()? {
            Step::Entry(e) => return Ok(Some(e)),
            Step::Skipped { .. } => {}
            Step::End(_) => return Ok(None),
        }
    }
}

fn has_data(e: &Entry) -> bool {
    e.kind == Kind::File || e.has_data
}

/// Files wanted by the name of a link that has no data, by `Entry::file`: the most bytes
/// one may have, which is the most that any of its names may, and those names.
type Links<'a> = BTreeMap<u64, (u64, Vec<&'a str>)>;

/// What `small_files` has so far.
struct Taken {
    files: BTreeMap<String, Small>,
    /// The bytes that all the files still to come may have together.
    left: u64,
}

impl Taken {
    /// Those of WANT that SET has, each as its first member has it.  Links whose data
    /// aren't there go to LINKS.
    fn by_name<'a>(
        &mut self,
        set: &mut dyn SetReader,
        want: &BTreeMap<&'a str, u64>,
        links: &mut Links<'a>,
    ) -> Result<(), SetDamage> {
        // autorewritten
        // A link that is there twice counts twice, and then the walk can end before the
        // last name wanted.
        let mut met = 0;
        while met < want.len() {
            let Some(e) = next_entry(set)? else {
                break;
            };
            let name = std::str::from_utf8(e.path.bytes()).unwrap_or_default();
            let Some((&path, &max)) = want.get_key_value(name) else {
                continue;
            };
            if self.files.contains_key(path) {
                continue;
            }
            met += 1;
            let small = match (&e.kind, e.file) {
                _ if has_data(&e) => self.data(set, max),
                (Kind::HardLink { .. }, Some(file)) => {
                    let (most, paths) = links.entry(file).or_default();
                    *most = max.max(*most);
                    paths.push(path);
                    continue;
                }
                (kind, _) => no_file(kind),
            };
            self.files.insert(path.to_owned(), small);
        }
        Ok(())
    }

    /// The files of LINKS, out of a SET that is read from its start again.
    fn by_link(&mut self, set: &mut dyn SetReader, mut links: Links<'_>) -> Result<(), SetDamage> {
        // autorewritten
        while !links.is_empty() {
            let Some(e) = next_entry(set)? else {
                break;
            };
            let file = e.file.filter(|_| has_data(&e));
            let Some((max, paths)) = file.and_then(|f| links.remove(&f)) else {
                continue;
            };
            let small = self.data(set, max);
            let files = paths.iter().map(|&p| (p.to_owned(), small.clone()));
            self.files.extend(files);
        }
        Ok(())
    }

    /// The data of the entry that SET has just given, if they are no more than MAX bytes.
    fn data(&mut self, set: &mut dyn SetReader, max: u64) -> Small {
        // What is left for all can be less than what it may have itself.
        let mut keep = Keep::new(max.min(self.left));
        let got = set.data(&mut keep).map(|_| ());
        // What a bad one gave before its end counts too.
        self.left -= keep.bytes.len() as u64;
        keep.small(got)
    }
}

/// Holds a small file whole.
struct Keep {
    bytes: Vec<u8>,
    max: u64,
}

impl Keep {
    fn new(max: u64) -> Self {
        let bytes = Vec::new();
        Self { bytes, max }
    }

    /// What it holds, once GOT says how the data ended.
    fn small(self, got: Result<(), DataError>) -> Small {
        match got {
            Ok(()) => Small::Bytes(self.bytes),
            Err(e) => Small::Unreadable(why(e)),
        }
    }
}

impl DataSink for Keep {
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
        if (self.bytes.len() + buf.len()) as u64 > self.max {
            return Err(SinkError::File("it is too long".into()));
        }
        self.bytes.extend_from_slice(buf);
        Ok(())
    }
    fn hole(&mut self, _len: u64) -> Result<(), SinkError> {
        Err(SinkError::File("it is a sparse file".into()))
    }
}

fn why(e: DataError) -> String {
    match e {
        DataError::Bad(e) | DataError::Sink(SinkError::File(e) | SinkError::Stop(e)) => e,
    }
}

/// For a name that has no data.
fn no_file(kind: &Kind) -> Small {
    let why = match kind {
        Kind::Symlink { .. } => IS_LINK,
        Kind::Dir => IS_DIR,
        _ => "it is no regular file",
    };
    Small::Unreadable(why.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;
    use crate::codec::TOOL_DIRS;
    use crate::gzip::tests::pack;
    use crate::layout::{Found, gather};
    use crate::md5::Md5;
    use crate::progress::Progress;
    use crate::report::Report;
    use crate::room::{Room, Volume, at_worst};
    use crate::slices::tests::REAL;
    use crate::{afio::tests as afio, star::tests as tar};
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    // A backup, and what is put into it.

    /// A backup's directories, gone when dropped.
    struct Backup(PathBuf);

    impl Drop for Backup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const CFG: &str = "media-size 0\nfiles-in-filelist 7\nlast-filelist-number 1\n\
                       bootloader.ver \nbackup-media-type iso\ndatestamp Tue Dec 22\n\
                       differential 0\nacl TRUE\nxattr TRUE\n";
    const ALL: &str = "../images/all.tar.gz";
    const SLICE0: &str = "slice-0000000.00000.dat";
    /// The most that the configuration and each of `LAYOUT_RECORDS` may have.
    const RECORD_MAX: usize = 1 << 20;

    /// `CFG` with TO in the place of FROM.
    fn cfg(from: &str, to: &str) -> String {
        let cfg = CFG.replace(from, to);
        assert_ne!(cfg, CFG, "{from}");
        cfg
    }

    fn file(name: &str, data: impl AsRef<[u8]>) -> Vec<u8> {
        tar::member(b'0', name.as_bytes(), data.as_ref())
    }

    /// `all.tar.gz` of these MEMBERS.
    fn all_tar(members: &[Vec<u8>]) -> Vec<u8> {
        pack(&[members.concat(), tar::end()].concat())
    }

    fn records(cfg: &str, bigs: Option<&str>) -> Vec<u8> {
        let mut all = vec![
            tar::member(b'5', b"./tmp/", b""),
            file("./tmp/mondorestore.cfg", cfg),
        ];
        all.extend(bigs.map(|b| file("./tmp/biggielist.txt", b)));
        all_tar(&all)
    }

    /// Slice 0 of the file NAME, whose data are PLAIN.
    fn slice0(name: &str, plain: &[u8]) -> Vec<u8> {
        // autorewritten
        let mut b = REAL.to_vec();
        b[..name.len()].copy_from_slice(name.as_bytes());
        b[name.len()] = 0;
        let mut m = Md5::new();
        m.update(plain);
        let md5 = format!("{:032x}", u128::from_be_bytes(m.finish()));
        b[512..544].copy_from_slice(md5.as_bytes());
        b[632..640].copy_from_slice(&(plain.len() as u64).to_le_bytes());
        b
    }

    impl Backup {
        /// Two media: a set on each, and one big file with its three slices
        /// spread over both.
        fn new() -> Self {
            // autorewritten
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let name = format!("bko-mondo-media-{}-{n}", std::process::id());
            let b = Self(std::env::temp_dir().join(name));
            for m in [1, 2] {
                fs::create_dir_all(b.dir(m).join("archives")).unwrap();
                fs::create_dir_all(b.dir(m).join("images")).unwrap();
                b.put(m, "THIS-CD-NUMBER", m.to_string());
                b.put(m, "SERIAL-STRING", "0a0b...word.\n");
                b.put(m, "biggielist.txt", "/big\n");
            }
            b.put(1, "NOT-THE-LAST", "You're not finished yet!");
            b.put(1, ALL, records(CFG, Some("/big\n")));
            let set0 = [
                afio::old([1, 1, 0o040_755, 0, 0, 1, 0, 5], b".", b""),
                afio::plain(b"a", b"one"),
                afio::old([1, 2, 0o100_644, 0, 0, 1, 0, 5], b"b.z", &pack(b"two")),
                afio::trailer(100),
            ];
            b.put(1, "0.afio.gz", set0.concat());
            b.put(1, "filelist.0", "/\n/a\n/b\n");
            let set1 = [afio::plain(b"c", b""), afio::trailer(0)];
            b.put(2, "1.afio.gz", set1.concat());
            b.put(2, "filelist.1", "/c\n/dev/gone\n/dev/gone2\n");
            for (m, n) in [(1, "0"), (2, "1"), (2, "big")] {
                b.put(m, &format!("xattr_list.{n}.gz"), pack(b""));
                let acl = pack(b"# file: a\nuser::rw-\n\n");
                b.put(m, &format!("acl_list.{n}.gz"), acl);
            }
            b.put(1, SLICE0, slice0("/big", b"12345678"));
            b.put(1, "slice-0000000.00001.dat.gz", pack(b"1234"));
            b.put(2, "slice-0000000.00002.dat", "5678");
            b.put(2, "slice-0000000.00003.dat", "");
            b
        }

        /// As `new`, without set 1 and all of its lists.
        fn without_set_1() -> Self {
            // autorewritten
            let b = Self::new();
            for name in [
                "1.afio.gz",
                "filelist.1",
                "xattr_list.1.gz",
                "acl_list.1.gz",
            ] {
                b.remove(2, name);
            }
            b
        }

        fn dir(&self, medium: u32) -> PathBuf {
            self.0.join(medium.to_string())
        }

        fn at(&self, medium: u32, name: &str) -> PathBuf {
            self.dir(medium).join("archives").join(name)
        }

        fn put(&self, medium: u32, name: &str, data: impl AsRef<[u8]>) {
            fs::write(self.at(medium, name), data).unwrap();
        }

        fn remove(&self, medium: u32, name: &str) {
            fs::remove_file(self.at(medium, name)).unwrap();
        }

        /// Records with TO in the place of FROM, and without a list of the big files: the
        /// last medium's is used.
        fn configure(&self, from: &str, to: &str) {
            self.put(1, ALL, records(&cfg(from, to), None));
        }

        /// A symbolic link in the place of a file.
        fn link(&self, medium: u32, name: &str) {
            let _ = fs::remove_file(self.at(medium, name));
            symlink("/dev/zero", self.at(medium, name)).unwrap();
        }

        fn open_dirs(&self, dirs: &[u32]) -> Result<Media, Refusal> {
            let dirs: Vec<_> = dirs.iter().map(|&d| self.dir(d)).collect();
            Media::open(&dirs, &Tools::default())
        }

        /// The media given in the wrong order.
        fn open(&self) -> Result<Media, Refusal> {
            self.open_dirs(&[2, 1])
        }

        fn refused(&self) -> &'static str {
            self.open().unwrap_err().code
        }

        /// The refusal's code and its text.
        fn refusal(&self) -> (&'static str, String) {
            let e = self.open().unwrap_err();
            (e.code, e.text)
        }

        fn notes(&self) -> Vec<String> {
            let notes = self.open().unwrap().notes;
            assert!(notes.iter().all(|n| n.code == Code::Records));
            notes.into_iter().map(|n| n.text).collect()
        }

        fn check(&self) -> Report {
            let progress = &mut Progress::new("check", 0);
            check::run(&self.open().unwrap(), &tools(), progress, None)
        }

        /// The codes of what `check` finds damaged or missing.
        fn damage(&self) -> Vec<Code> {
            codes(&self.check()).0
        }
    }

    fn tools() -> Tools {
        Tools::find(&TOOL_DIRS.map(Path::new))
    }

    fn codes(r: &Report) -> (Vec<Code>, Vec<Code>) {
        let of = |l: &[Item]| l.iter().map(|i| i.code).collect();
        (of(r.incomplete_list().items()), of(r.note_list().items()))
    }

    // The whole.

    #[test]
    fn a_whole_backup_is_found_and_checks_sound() {
        // autorewritten
        let b = Backup::new();
        let m = b.open().unwrap();
        assert_eq!(m.discs.iter().map(|d| d.number).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(m.serial.as_deref(), Some("0a0b...word."));
        let records = Records {
            files: Some(7),
            last_set: Some(1),
            media_type: Some("iso".into()),
            acl: true,
            xattr: true,
            made: Some("Tue Dec 22".into()),
        };
        assert_eq!(m.records, records);
        assert_eq!(m.sets.len(), 2);
        let place = |rel: &str| Place {
            medium: 1,
            rel: format!("archives/{rel}"),
        };
        let set1 = SetFile {
            number: 1,
            format: Format::Afio,
            codec: Some(Codec::Gzip),
            place: place("1.afio.gz"),
            size: fs::metadata(b.at(2, "1.afio.gz")).unwrap().len(),
            filelist: Some(place("filelist.1")),
            xattrs: Some(place("xattr_list.1.gz")),
            acls: Some(place("acl_list.1.gz")),
        };
        assert_eq!(m.sets[1], set1);
        assert!(m.sets[0].xattrs.is_some() && m.sets[0].acls.is_some());
        assert_eq!(m.big_acls, Some(place("acl_list.big.gz")));
        assert_eq!(m.big_xattrs, Some(place("xattr_list.big.gz")));
        assert_eq!(m.bigs.len(), 1);
        assert_eq!((m.bigs[0].parts.len(), &m.bigs[0].cut), (2, &None));
        let part = &m.bigs[0].parts[1];
        let name = "archives/slice-0000000.00002.dat";
        assert_eq!(
            (part.medium, &part.rel[..], part.codec, part.size),
            (1, name, None, 4)
        );
        assert!(m.missing_bigs.is_empty() && !m.short_lists);
        assert_eq!(m.notes, []);
        let sizes = m.sets[0].size + m.sets[1].size + m.bigs[0].parts[0].size + 4;
        assert_eq!(m.total(), sizes);

        let r = b.check();
        let notes = vec![Code::DeviceGone, Code::DeviceGone, Code::NoChecksum];
        assert_eq!(codes(&r), (vec![], notes));
        let c = r.counts;
        // `a` is stored as it is.
        assert_eq!((c.unsummed, c.unsummed_bytes), (1, 3));
        assert_eq!(
            (c.sets, c.files, c.big_files, c.dirs, c.bytes),
            (2, 3, 1, 1, 14)
        );
    }

    /// Two faults at once: the first in the order of `open` is the one told.
    #[test]
    fn the_first_reason_to_refuse_wins() {
        // autorewritten
        let b = Backup::new();
        b.put(1, "0.afio.xz", "");
        b.remove(1, "0.afio.gz");
        let mut last_first = vec![b.refused()];
        for (medium, name, data) in [
            (1, SLICE0, &b""[..]),
            (2, "3.afio.gz", b""),
            (2, "3.afio.zst", b""),
            (1, ALL, b""),
            (2, "SERIAL-STRING", b"another"),
            (2, "THIS-CD-NUMBER", b"3"),
            (1, "THIS-CD-NUMBER", b""),
        ] {
            b.put(medium, name, data);
            last_first.push(b.refused());
        }
        let want = [
            "no_program",
            "slice0",
            "set_missing",
            "unknown_suffix",
            "no_records",
            "mixed_backups",
            "medium_missing",
            "not_a_medium",
        ];
        assert_eq!(last_first, want);
    }

    // The media.

    #[test]
    fn media_that_do_not_belong_together_are_refused() {
        // autorewritten
        let b = Backup::new();
        let open = |dirs: &[u32]| {
            let e = b.open_dirs(dirs).unwrap_err();
            (e.code, e.text)
        };
        let missing = |text: &str| ("medium_missing", text.to_owned());
        let alone = "medium 1 isn't the last one; the ones after it are missing";
        assert_eq!(open(&[1]), missing(alone));
        assert_eq!(open(&[2]), missing("these media are missing: 1"));
        assert_eq!(open(&[]), missing("no medium was given"));
        let (one, two) = (b.dir(1), b.dir(2));
        let both = format!("{0} and {0} are both medium 1", one.display());
        assert_eq!(open(&[1, 2, 1]), ("medium_twice", both));
        assert_eq!(open(&[1, 2, 3]).0, "not_a_medium");

        // Two with one number are told before the gap, and in the order given.
        b.put(1, "THIS-CD-NUMBER", "2");
        let both = format!("{} and {} are both medium 2", two.display(), one.display());
        assert_eq!(b.refusal(), ("medium_twice", both));
        b.put(1, "THIS-CD-NUMBER", "1");

        b.put(2, "NOT-THE-LAST", "");
        assert_eq!(b.refusal(), missing(&alone.replace('1', "2")));
        // Only that something is there counts, even a link to nothing.
        b.remove(2, "NOT-THE-LAST");
        symlink("nowhere", b.at(2, "NOT-THE-LAST")).unwrap();
        assert_eq!(b.refused(), "medium_missing");
        b.remove(2, "NOT-THE-LAST");
        b.remove(1, "NOT-THE-LAST");
        let last = "medium 1 says it is the last one, and it isn't";
        assert_eq!(b.refusal(), missing(last));
    }

    #[test]
    fn a_medium_is_known_by_a_number_alone() {
        // autorewritten
        let b = Backup::new();
        for n in ["0", "x", "", "-1", "+2", "99999999999", "2 2"] {
            b.put(2, "THIS-CD-NUMBER", n);
            let (code, text) = b.refusal();
            assert_eq!(code, "not_a_medium", "{n}");
            assert!(text.ends_with(": archives/THIS-CD-NUMBER holds no number"));
        }
        b.put(2, "THIS-CD-NUMBER", "4294967295");
        let text = "these media are missing: 2 to 4294967294".into();
        assert_eq!(b.refusal(), ("medium_missing", text));
        // As long as it may be, then longer.
        for (len, good) in [(4096, true), (4097, false)] {
            b.put(2, "THIS-CD-NUMBER", format!("{:len$}", " 02\n"));
            assert_eq!(b.open().is_ok(), good);
        }
        assert!(b.refusal().1.ends_with("NUMBER: it is too long"));
        b.link(2, "THIS-CD-NUMBER");
        assert_eq!(b.refused(), "not_a_medium");
    }

    #[test]
    fn the_serial_string_is_the_same_on_all_media() {
        // autorewritten
        let b = Backup::new();
        b.put(2, "SERIAL-STRING", " 0a0b...word. ");
        assert_eq!(b.notes().len(), 0);
        b.put(2, "SERIAL-STRING", "another");
        let other = "medium 2 is from another backup than medium 1";
        assert_eq!(b.refusal(), ("mixed_backups", other.into()));
        let not_all = ("mixed_backups", "not every medium has a serial string");
        let refused = || {
            let (code, text) = b.refusal();
            assert_eq!((code, &text[..]), not_all);
        };
        b.put(2, "SERIAL-STRING", " \n");
        refused();
        b.remove(2, "SERIAL-STRING");
        refused();
        b.remove(1, "SERIAL-STRING");
        refused();
        b.put(2, "SERIAL-STRING", "another");
        refused();
    }

    #[test]
    fn a_backup_of_one_medium_can_do_without_a_serial_string() {
        // autorewritten
        let b = Backup::without_set_1();
        b.remove(1, "NOT-THE-LAST");
        b.configure(
            "list 7\nlast-filelist-number 1",
            "list 4\nlast-filelist-number 0",
        );
        let open = || b.open_dirs(&[1]).unwrap();
        b.put(1, "SERIAL-STRING", "\u{1b}");
        assert_eq!(
            (open().serial.as_deref(), open().notes),
            (Some("\\033"), vec![])
        );
        b.remove(1, "SERIAL-STRING");
        assert_eq!((open().serial, open().notes.len()), (None, 1));
        assert!(open().notes[0].text.contains("has no serial string"));
    }

    // The records.

    #[test]
    fn records_that_rule_a_restore_out_are_heeded() {
        // autorewritten
        let b = Backup::new();
        for v in ["1", "yes", "", "00", "1\nbackup-media-type tape"] {
            b.configure("differential 0", &format!("differential {v}"));
            assert_eq!(b.refused(), "differential", "{v}");
        }
        b.configure("differential 0\n", "");
        let [note] = &b.notes()[..] else { panic!() };
        assert!(note.contains("whether the backup is differential"));
        for v in ["tape", "udev", "cdstream"] {
            b.configure("type iso", &format!("type {v}"));
            let text = format!("backups of the kind \"{v}\" can't be read");
            assert_eq!(b.refusal(), ("media_type", text));
        }
        b.configure("list 7", "list 9");
        assert!(b.open().unwrap().short_lists);
        let note = "the records count 9 files, the file lists 7";
        assert_eq!(b.notes(), [note]);
        b.configure("list 7", "list 6");
        assert!(!b.open().unwrap().short_lists);
        assert_eq!(b.notes(), [note.replace('9', "6")]);
    }

    #[test]
    fn the_configuration_is_read_line_by_line_and_the_last_line_wins() {
        // autorewritten
        let b = Backup::new();
        let of = |from: &str, to: &str| {
            b.configure(from, to);
            b.open().unwrap().records
        };
        assert_eq!(of("list 7", "list +7").files, Some(7));
        assert_eq!(of("list 7", "list  7 \r").files, Some(7));
        assert_eq!(of("list 7", "list\t7").files, None);
        assert_eq!(of("list 7", "list 7\nfiles-in-filelist x").files, None);
        assert_eq!(of("Tue Dec 22", "").made, None);
        for (value, yes) in [("1", true), ("Yes", true), ("on", false), ("", false)] {
            let r = of("TRUE", value);
            assert_eq!((r.acl, r.xattr), (yes, yes), "{value}");
        }
        let r = of("type iso", "type tape\nbackup-media-type nfs");
        assert_eq!(r.media_type.as_deref(), Some("nfs"));

        // The number of sets can also be in a file of its own.
        b.put(1, "../LAST-FILELIST-NUMBER", "01\n");
        assert_eq!(of("last-filelist-number 1\n", "").last_set, Some(1));
        b.put(1, "../LAST-FILELIST-NUMBER", "+1");
        assert_eq!(of("last-filelist-number 1\n", "").last_set, None);
        assert_eq!(of("number 1", "number 1 ").last_set, Some(1));
    }

    #[test]
    fn the_records_are_used_as_far_as_they_are_whole() {
        // autorewritten
        let b = Backup::new();
        let all = records(CFG, None);
        b.put(1, ALL, &all);
        assert_eq!(b.notes().len(), 0);
        // Damaged after the configuration, then before it.
        b.put(1, ALL, &all[..all.len() - 600]);
        let [note] = &b.notes()[..] else { panic!() };
        assert!(note.starts_with("images/all.tar.gz is damaged after its configuration: "));
        let none = "images/all.tar.gz has no mondorestore.cfg";
        b.put(1, ALL, &all[..700]);
        let (code, text) = b.refusal();
        assert_eq!(code, "no_records");
        assert!(text.starts_with(&format!("{none}: ")), "{text}");
        b.put(1, ALL, all_tar(&[]));
        assert_eq!(b.refusal(), ("no_records", none.into()));
        b.remove(1, ALL);
        let (code, text) = b.refusal();
        assert_eq!(code, "no_records");
        assert!(text.starts_with("medium 1 has no images/all.tar.gz that can be read: "));

        // At its limit and over it, and there twice.
        let mut long = CFG.as_bytes().to_vec();
        long.resize(RECORD_MAX, b' ');
        b.put(1, ALL, all_tar(&[file("tmp/mondorestore.cfg", &long)]));
        assert_eq!(b.notes().len(), 0);
        long.push(b' ');
        let long = file("tmp/mondorestore.cfg", &long);
        b.put(1, ALL, all_tar(&[long.clone()]));
        let text = format!("{none}: one of the records: it is too long");
        assert_eq!(b.refusal(), ("no_records", text));
        let one = file("tmp/mondorestore.cfg", CFG);
        b.put(1, ALL, all_tar(&[one.clone(), long]));
        assert!(b.notes()[0].ends_with(": one of the records: it is too long"));
        let other = file("tmp/mondorestore.cfg", cfg("Tue", "Wed"));
        b.put(1, ALL, all_tar(&[one, other]));
        assert_eq!(b.open().unwrap().records.made.unwrap(), "Wed Dec 22");
    }

    #[test]
    fn the_big_files_are_compared_with_mondos_list_of_them() {
        // autorewritten
        let b = Backup::new();
        // The records' own list goes first, then the last medium's.
        b.put(1, "biggielist.txt", "/wrong\n");
        b.put(2, "biggielist.txt", "/two\n/big\n/one\n/two\n");
        assert!(b.open().unwrap().missing_bigs.is_empty());
        b.configure("list 7", "list 10");
        let m = b.open().unwrap();
        // In its order, and as often as it has them.
        assert_eq!(m.missing_bigs, [&b"/two"[..], b"/one", b"/two"]);
        assert_eq!(m.notes, []);
        // A device is an image, which Mondo's count leaves out.
        b.put(2, "biggielist.txt", "/big\n/dev/sda1");
        b.put(1, ALL, records(CFG, None));
        let m = b.open().unwrap();
        assert_eq!(
            (m.missing_bigs, m.notes),
            (vec![b"/dev/sda1".to_vec()], vec![])
        );

        b.put(1, ALL, records(&cfg("list 7", "list 6"), Some("")));
        let extra = "1 big files aren't in Mondo's list of them";
        assert_eq!(b.notes(), [extra]);
        b.link(2, "biggielist.txt");
        b.configure("list 7", "list 6");
        let none = "there is no list of the big files, so nothing says if one is missing";
        assert_eq!(b.notes(), [none]);
        assert!(b.open().unwrap().missing_bigs.is_empty());
    }

    #[test]
    fn the_records_that_layout_reads_change_nothing_for_unpack() {
        // autorewritten
        let b = Backup::new();
        let with = |members: &[Vec<u8>]| {
            let cfg = file("./tmp/mondorestore.cfg", CFG);
            b.put(1, ALL, all_tar(&[&[cfg], members].concat()));
            b.open().unwrap()
        };
        let m = with(&[
            // One that nobody can use is passed over.
            file("../etc/fstab", ""),
            file("./etc/fstab", "# x\n"),
            file("./etc/mke2fs.conf", vec![b'x'; RECORD_MAX]),
            file("./tmp/mountlist.txt", vec![b'x'; RECORD_MAX + 1]),
            tar::member(b'5', b"./etc/raidtab", b""),
            file("./BOOTLOADER.MBR", [0; 446]),
        ]);
        // No list of the big files, as before: the last medium's is used.
        assert_eq!(m.notes, []);
        let mut names = LAYOUT_RECORDS;
        names.sort_unstable();
        assert_eq!(m.record_files.keys().collect::<Vec<_>>(), names);
        let of = |n: &str| &m.record_files[n];
        assert_eq!(*of("tmp/mondorestore.cfg"), bytes(CFG));
        assert_eq!(*of("etc/fstab"), bytes("# x\n"));
        assert_eq!(*of("etc/mke2fs.conf"), bytes(vec![b'x'; RECORD_MAX]));
        assert_eq!(*of("BOOTLOADER.MBR"), bytes([0; 446]));
        assert_eq!(*of("tmp/mountlist.txt"), unreadable("it is too long"));
        assert_eq!(*of("etc/raidtab"), unreadable(IS_DIR));
        assert_eq!(*of("tmp/i-want-my-lvm"), Small::Absent);

        // What comes after the damage isn't "not there".
        let m = with(&[
            file("etc/fstab", "old"),
            file("etc/fstab", "# x\n"),
            vec![b'?'; 512],
            file("etc/raidtab", ""),
        ]);
        assert_eq!(m.notes.len(), 1);
        assert_eq!(m.record_files["etc/fstab"], bytes("# x\n"));
        for name in ["tmp/mountlist.txt", "etc/raidtab"] {
            let why = why(&m.record_files[name]);
            assert!(why.starts_with("images/all.tar.gz is damaged before it: "));
        }
    }

    // The sets.

    #[test]
    fn a_set_missing_or_there_twice_is_refused() {
        // autorewritten
        let b = Backup::new();
        b.put(2, "0.star.bz2", "");
        let twice = "set 0 is there twice: archives/0.afio.gz on medium 1 and archives/0.star.bz2 \
                     on medium 2";
        assert_eq!(b.refusal(), ("set_twice", twice.into()));
        b.remove(2, "0.star.bz2");
        let odd = "isn't packed in a way Mondo has";
        for (name, why) in [
            ("2.tar.bz2", "is of a kind only very old Mondos made"),
            ("2.afio.zst", odd),
            // The same set again too, but the suffix is told.
            ("0.afio.zst", odd),
            ("slice-0000001.00000.dat.zst", odd),
        ] {
            b.put(2, name, "");
            let text = format!("archives/{name} {why}");
            assert_eq!(b.refusal(), ("unknown_suffix", text));
            b.remove(2, name);
        }
        b.put(2, "3.afio.gz", afio::trailer(0));
        let text = "these file sets are missing: 2".into();
        assert_eq!(b.refusal(), ("set_missing", text));
        // One that is there and can't be opened is told first.
        b.link(1, "0.afio.gz");
        let (code, text) = b.refusal();
        assert_eq!(code, "set_missing");
        assert!(text.starts_with("archives/0.afio.gz can't be read: "));
    }

    #[test]
    fn sets_past_the_records_last_one_are_restored_and_noted() {
        // autorewritten
        let b = Backup::new();
        b.put(2, "2.afio.", afio::trailer(0));
        b.put(2, "3.afio.gz", afio::trailer(0));
        let m = b.open().unwrap();
        assert_eq!((m.sets.len(), m.sets[2].codec), (4, None));
        let past = "2 sets past the last one the records have (1); they're restored too";
        // Each by itself, also where they follow one another.
        let unlisted = "no file list for these sets, so nothing says if a file is missing from \
                        them: 2, 3";
        assert_eq!(b.notes(), [past, unlisted]);
        assert!(m.short_lists);
    }

    #[test]
    fn a_last_set_that_is_gone_is_told_from_an_empty_one() {
        // autorewritten
        let b = Backup::new();
        b.remove(2, "1.afio.gz");
        assert_eq!(b.refused(), "set_missing");
        // Its list went with it: the other lists still show that it was
        // there, and so does the count of files.
        b.remove(2, "filelist.1");
        assert_eq!(b.refused(), "set_missing");
        b.remove(2, "xattr_list.1.gz");
        b.remove(2, "acl_list.1.gz");
        assert_eq!(b.refused(), "set_missing");
        // An empty last list, which Mondo drops.
        let count = |n: u32| b.configure("filelist 7", &format!("filelist {n}"));
        count(5);
        assert_eq!(b.refused(), "set_missing");
        count(4);
        assert_eq!(b.open().unwrap().sets.len(), 1);
        let dropped = "the records count set 1, which had no files in it and isn't there";
        assert_eq!(b.notes(), [dropped]);
        // It can only be the last one.
        b.configure(
            "list 7\nlast-filelist-number 1",
            "list 4\nlast-filelist-number 2",
        );
        assert_eq!(b.refusal().1, "these file sets are missing: 1 to 2");
        count(4);
        b.put(2, "acl_list.1.gz", pack(b""));
        assert_eq!(b.refused(), "set_missing");
        b.remove(2, "acl_list.1.gz");
        // What can't be shown isn't taken for true.
        let list = fs::read(b.at(1, "filelist.0")).unwrap();
        b.remove(1, "filelist.0");
        assert_eq!(b.refused(), "set_missing");
        b.put(1, "filelist.0", list);
        b.remove(1, "0.afio.gz");
        assert_eq!(b.refused(), "set_missing");
        b.link(1, "0.afio.gz");
        assert_eq!(b.refused(), "set_missing");
        // The first set is never an empty last one.
        let b = Backup::without_set_1();
        b.remove(1, "0.afio.gz");
        for list in ["filelist.0", "xattr_list.0.gz", "acl_list.0.gz"] {
            b.remove(1, list);
        }
        b.configure(
            "list 7\nlast-filelist-number 1",
            "list 0\nlast-filelist-number 0",
        );
        assert_eq!(b.refusal().1, "these file sets are missing: 0");
    }

    #[test]
    fn many_missing_sets_are_told_in_short() {
        // autorewritten
        let b = Backup::new();
        b.configure("number 1", "number 4294967295");
        for n in (3..=21).step_by(2) {
            b.put(2, &format!("{n}.afio.gz"), "");
        }
        let text = "these file sets are missing: 2, 4, 6, 8, 10, 12, 14, 16, 18, 20";
        assert_eq!(b.refusal().1, format!("{text}, and more"));
        b.put(2, "24.afio.gz", "");
        assert_eq!(b.refusal().1, format!("{text}, and more"));
        b.put(2, "18.afio.gz", "");
        b.put(2, "20.afio.gz", "");
        let text = "these file sets are missing: 2, 4, 6, 8, 10, 12, 14, 16, 22 to 23, 25 to \
                    4294967295";
        assert_eq!(b.refusal().1, text);
    }

    #[test]
    fn without_the_number_of_sets_the_lists_and_the_count_tell() {
        // autorewritten
        let b = Backup::new();
        b.configure("last-filelist-number 1\n", "");
        assert_eq!(b.open().unwrap().sets.len(), 2);
        let [note] = &b.notes()[..] else { panic!() };
        assert!(note.contains("how many file sets"));
        b.remove(2, "1.afio.gz");
        for list in ["filelist.1", "xattr_list.1.gz", "acl_list.1.gz"] {
            assert_eq!(b.refusal().1, "these file sets are missing: 1", "{list}");
            b.remove(2, list);
        }
        // Nothing of it is left but the files it had.
        let (code, text) = b.refusal();
        assert_eq!(code, "set_missing");
        assert!(text.starts_with("the records count 7 files, the file lists 4, and "));
        assert!(text.ends_with("some are missing after set 0"), "{text}");
        // With no set at all, the first one is missing.
        b.remove(1, "0.afio.gz");
        for list in ["filelist.0", "xattr_list.0.gz", "acl_list.0.gz"] {
            b.remove(1, list);
        }
        assert_eq!(b.refusal().1, "these file sets are missing: 0");
    }

    #[test]
    fn the_names_in_the_lists_are_counted_by_the_line() {
        // autorewritten
        let b = Backup::new();
        // Longer than what is read at once, and without its last newline.
        let long = "x".repeat(70_000);
        for (list, count) in [
            (String::new(), 4),
            ("\n".into(), 5),
            ("/c".into(), 5),
            ("/c\n/d".into(), 6),
            (format!("{long}\n{long}"), 6),
            ("/d\n".repeat(50_000), 50_004),
        ] {
            b.put(2, "filelist.1", list);
            b.configure("list 7", &format!("list {count}"));
            assert_eq!(b.notes().len(), 0, "{count}");
        }
        // Not known, so not compared.
        b.link(2, "filelist.1");
        let m = b.open().unwrap();
        assert!(m.short_lists && m.notes.is_empty());
    }

    #[test]
    fn a_suffix_cannot_forge_a_line_of_a_refusal() {
        // autorewritten
        let b = Backup::new();
        for name in ["5.afio.x\nAll is well.\u{1b}[2J", "5.tar.x\n\u{7}"] {
            b.put(1, name, "");
            let (code, text) = b.refusal();
            assert_eq!(code, "unknown_suffix");
            assert!(!text.contains(char::is_control), "{text:?}");
            assert!(text.contains("x\\012"), "{text}");
            b.remove(1, name);
        }
    }

    #[test]
    fn names_in_archives_are_mondos_or_said_not_to_be() {
        // autorewritten
        let set = |n, s| Name::Set(n, Format::Afio, s);
        let slice = "slice-12345678.123456.dat.lzo";
        for (name, want) in [
            ("0.afio.gz", set(0, "gz")),
            ("12.afio.", set(12, "")),
            ("12.afio", set(12, "")),
            ("4294967295.afio.a.b", set(u32::MAX, "a.b")),
            ("3.star.bz2", Name::Set(3, Format::Star, "bz2")),
            ("3.tar.bz2", Name::OldSet),
            ("filelist.7", Name::List(List::Files, Some(7))),
            ("xattr_list.7.gz", Name::List(List::Xattrs, Some(7))),
            ("xattr_list.big.gz", Name::List(List::Xattrs, None)),
            ("acl_list.10.gz", Name::List(List::Acls, Some(10))),
            ("acl_list.big.gz", Name::List(List::Acls, None)),
            ("slice-0000001.00002.dat", Name::Slice(1, 2, "")),
            ("slice-0000001.00002.dat.", Name::Slice(1, 2, "")),
            (slice, Name::Slice(12_345_678, 123_456, "lzo")),
        ] {
            assert_eq!(Name::of(name), want);
        }
        for other in [
            "THIS-CD-NUMBER",
            "SERIAL-STRING",
            "NOT-THE-LAST",
            "filelist.full",
            "filelist.full.gz",
            "biggielist.txt",
            "mondoarchive.log",
            "4.mondoarchive.log",
        ] {
            assert_eq!(Name::of(other), Name::Other, "{other}");
        }
        for odd in [
            "",
            ".",
            "00.afio.gz",
            "+1.afio.gz",
            "4294967296.afio.gz",
            "x.afio.gz",
            "1.gz",
            "1.mondoarchive.txt",
            "slice-1.00002.dat",
            "slice-0000001.2.dat",
            "slice-00000001.00002.dat",
            "slice-0000001.00002.data",
            "slice-0000001.00002",
            "slice-0000001",
            "xattr_list.1",
            "xattr_list.x.gz",
            "filelist.-1",
            "filelist.01",
            "filelist.big",
        ] {
            assert_eq!(Name::of(odd), Name::Unknown, "{odd}");
        }
    }

    #[test]
    fn files_that_are_not_mondos_are_counted_and_some_named() {
        // autorewritten
        let b = Backup::new();
        b.put(1, "\u{1b}[2J", "");
        let rest = "files in archives/ aren't Mondo's and weren't read:";
        assert_eq!(b.notes(), [format!("1 {rest} \\033[2J")]);
        for n in 1..=5 {
            b.put(2, &format!("odd{n}"), "");
        }
        let [note] = &b.notes()[..] else { panic!() };
        assert!(
            note.starts_with(&format!("6 {rest} \\033[2J, odd")),
            "{note}"
        );
        assert_eq!(note.matches(", odd").count(), 4);
    }

    #[test]
    fn the_log_is_the_last_mediums() {
        // autorewritten
        let b = Backup::new();
        assert_eq!(b.open().unwrap().log, None);
        b.put(1, "0.mondoarchive.log", "");
        assert_eq!(b.open().unwrap().log.unwrap().medium, 0);
        b.put(2, "0.mondoarchive.log", "");
        b.put(2, "4.mondoarchive.log", "");
        let log = b.open().unwrap().log.unwrap();
        assert_eq!(
            (log.medium, &log.rel[..]),
            (1, "archives/0.mondoarchive.log")
        );
        // And so are the big files' lists.
        b.put(1, "acl_list.big.gz", "");
        assert_eq!(b.open().unwrap().big_acls.unwrap().medium, 1);
        b.remove(2, "acl_list.big.gz");
        assert_eq!(b.open().unwrap().big_acls.unwrap().medium, 0);
    }

    // The big files.

    #[test]
    fn a_big_file_with_a_slice_missing_is_cut_there_and_one_without_slice_0_refused() {
        // autorewritten
        let b = Backup::new();
        b.remove(1, "slice-0000000.00001.dat.gz");
        let cut = b.open().unwrap().bigs.remove(0);
        assert_eq!(cut.cut.as_deref(), Some("slice 1 is missing"));
        assert!(cut.parts.is_empty());
        assert_eq!(b.damage(), [Code::DataDamaged]);
        b.put(1, SLICE0, &REAL[1..]);
        let text = "slice 0 of big file 0: it has 735 bytes, which fits no machine known here";
        assert_eq!(b.refusal(), ("slice0", text.into()));
        b.link(1, SLICE0);
        let (code, text) = b.refusal();
        assert_eq!(code, "slice0");
        assert!(text.starts_with("slice 0 of big file 0: can't be read: "));
        b.remove(1, SLICE0);
        let missing = "slice 0 of big file 0: it's missing, and only it says what the file is";
        assert_eq!(b.refusal(), ("slice0", missing.into()));
        // Mondo doesn't pack it.
        b.put(1, "slice-0000000.00000.dat.gz", slice0("/big", b""));
        assert_eq!(b.refusal().1, missing);
        b.remove(1, "slice-0000000.00000.dat.gz");
        b.remove(2, "slice-0000000.00002.dat");
        b.remove(2, "slice-0000000.00003.dat");
        let m = b.open().unwrap();
        assert_eq!(m.missing_bigs, [b"/big"]);
        assert_eq!(b.damage(), [Code::BigFileMissing]);
    }

    #[test]
    fn a_big_file_ends_at_its_first_empty_slice() {
        // autorewritten
        let b = Backup::new();
        // Also those that come after a gap.
        b.put(2, "slice-0000000.00004.dat", "more");
        b.put(2, "slice-0000000.00006.dat.gz", "more");
        let after = "2 slices after the end of /big; not read";
        assert_eq!(b.notes(), [after]);
        let bigs = || {
            let big = b.open().unwrap().bigs.remove(0);
            (big.parts.len(), big.cut)
        };
        assert_eq!(bigs(), (2, None));
        // One with a suffix doesn't end it, and past a gap there is nothing to say.
        b.remove(2, "slice-0000000.00003.dat");
        b.put(2, "slice-0000000.00003.dat.gz", "");
        assert_eq!(bigs(), (4, Some("slice 5 is missing".into())));
        assert_eq!(b.notes().len(), 0);
        b.link(2, "slice-0000000.00004.dat");
        let (code, text) = b.refusal();
        assert_eq!(code, "slice0");
        assert!(text.starts_with("archives/slice-0000000.00004.dat can't be read: "));
        b.put(1, "slice-0000000.00002.dat.lzo", "");
        let twice = "slice 2 of big file 0 is there twice: \
                     archives/slice-0000000.00002.dat.lzo on medium 1 and \
                     archives/slice-0000000.00002.dat on medium 2";
        assert_eq!(b.refusal(), ("set_twice", twice.into()));
    }

    #[test]
    fn a_big_file_that_is_not_what_slice_0_says_is_reported() {
        // autorewritten
        let b = Backup::new();
        b.put(2, "slice-0000000.00002.dat", "5679");
        assert_eq!(b.damage(), [Code::Mismatch]);
        b.put(2, "slice-0000000.00002.dat", "567");
        assert_eq!(b.damage(), [Code::Mismatch]);
        let mut wrong = pack(b"1234");
        wrong[16] ^= 1;
        b.put(1, "slice-0000000.00001.dat.gz", wrong);
        let r = b.check();
        assert_eq!(codes(&r).0, [Code::DataDamaged]);
        assert!(r.incomplete_list().items()[0].text.starts_with("slice 1: "));
        b.put(1, SLICE0, slice0("/dev/sda1", b""));
        assert!(b.damage().contains(&Code::PartitionImage));
        // A directory over Mondo's limit has a slice 0 and nothing else.
        let mut dir = slice0("/big", b"");
        dir[608..612].copy_from_slice(&0o040_755u32.to_le_bytes());
        b.put(1, SLICE0, dir);
        let r = b.check();
        assert_eq!(
            (codes(&r).0, r.counts.dirs, r.counts.big_files),
            (vec![], 2, 0)
        );
    }

    #[test]
    fn a_big_file_without_an_md5_is_noted() {
        let b = Backup::new();
        let mut first = slice0("/big", b"12345678");
        first[512..544].fill(b' ');
        b.put(1, SLICE0, first);
        let r = b.check();
        let notes = r.note_list().items();
        assert!(notes.iter().any(|i| i.text == check::NO_MD5));
    }

    /// The length and the blocks of `mx25`'s `locale-archive`, which had holes on ext2.
    /// On another file system as many say nothing.
    #[test]
    fn the_blocks_of_a_big_file_count_by_its_file_system() {
        // autorewritten
        let had_holes = |name: &str, list: Option<&str>| {
            let b = Backup::new();
            let mut first = slice0(name, b"");
            for (at, n) in [(632, 74_216_944u64), (640, 4096), (648, 145_040)] {
                first[at..at + 8].copy_from_slice(&n.to_le_bytes());
            }
            b.put(1, SLICE0, first);
            if let Some(list) = list {
                let cfg = file("./tmp/mondorestore.cfg", CFG);
                let list = file("./tmp/mountlist.txt", list);
                b.put(1, ALL, all_tar(&[cfg, list]));
            }
            b.open().unwrap().bigs[0].had_holes
        };
        for (root, srv, at_root, at_srv) in [
            ("ext2", "ext4", true, false),
            ("ext3", "xfs", true, false),
            ("ext4", "ext2", false, true),
            ("btrfs", "ext3", false, true),
        ] {
            let list = format!("/dev/vda1 / {root} 1048576 x\n/dev/vda2 /srv {srv} 1048576 y\n");
            for (name, want) in [
                ("/usr/x", at_root),
                ("//srv/x", at_srv),
                ("/srv/x", at_srv),
                ("/srv2", at_root),
            ] {
                assert_eq!(had_holes(name, Some(&list)), want, "{name}: {list}");
            }
        }
        // Not known: as few as the length needs would be holes, more aren't.
        assert!(!had_holes("/usr/x", None));
        assert!(!had_holes("/usr/x", Some("?")));
        assert!(!had_holes("/usr/x", Some("/dev/vda1 usr ext2 1048576 x\n")));
    }

    #[test]
    fn a_backup_that_needs_a_missing_program_is_refused() {
        // autorewritten
        let b = Backup::new();
        let needs = |programs: &str| {
            let text = format!("the backup needs a program that isn't here: {programs}");
            assert_eq!(b.refusal(), ("no_program", text));
        };
        // A star set by its first bytes: the suffix is always the same.
        b.remove(2, "1.afio.gz");
        b.put(2, "1.star.gz", "BZh9");
        needs("bzip2");
        b.put(2, "1.star.gz", b"\x89LZO\0\r\n\x1a\n");
        needs("lzop");
        b.put(2, "1.star.gz", "BZ");
        assert_eq!(b.notes().len(), 0);
        b.put(2, "1.star.gz", "BZh9");
        b.put(1, "slice-0000000.00001.dat.xz", "");
        b.remove(1, "slice-0000000.00001.dat.gz");
        needs("bzip2, xz");
        // An image is never unpacked.
        b.put(1, SLICE0, slice0("/dev/sda1", b""));
        needs("bzip2");
        // Each once, also what two kinds need.
        b.remove(1, "0.afio.gz");
        b.put(1, "0.afio.lzma", "");
        b.put(1, SLICE0, slice0("/big", b""));
        needs("bzip2, xz");
    }

    // What `check` and `unpack` say of a set.

    #[test]
    fn what_a_set_lacks_is_told_by_its_list() {
        // autorewritten
        let b = Backup::new();
        b.put(1, "filelist.0", "/\n/a\n/b\n/gone\n/new\nline\n");
        let r = b.check();
        let lost = [Code::NotInSet, Code::NewlineName, Code::NotInSet];
        assert_eq!(codes(&r).0, lost);
        assert!(r.incomplete_list().items().iter().all(|i| i.set == Some(0)));
        // Damaged after `a`: `b` is lost too.
        let set = [afio::plain(b"a", b"one"), b"garbage".to_vec()].concat();
        b.put(1, "0.afio.gz", set);
        b.put(1, "filelist.0", "/a\n/b\n");
        let r = b.check();
        assert_eq!(codes(&r).0, [Code::SetDamaged, Code::AfterDamage]);
        let damage = &r.incomplete_list().items()[0].text;
        assert!(damage.starts_with("at byte 81: "), "{damage}");
        b.remove(1, "filelist.0");
        assert!(b.notes()[0].contains("no file list"));
        assert_eq!(b.damage(), [Code::SetDamaged]);
    }

    #[test]
    fn a_damaged_file_is_told_under_each_of_its_names() {
        // autorewritten
        let b = Backup::new();
        let mut wrong = pack(b"two");
        let crc = wrong.len() - 8;
        wrong[crc] ^= 1;
        let h = [1, 2, 0o100_644, 0, 0, 2, 0, 5];
        let set = [
            afio::old(h, b"a.z", &wrong),
            afio::old(h, b"b", b""),
            afio::trailer(0),
        ];
        b.put(1, "0.afio.gz", set.concat());
        b.put(1, "filelist.0", "/a\n/b\n");
        let r = b.check();
        assert_eq!(codes(&r).0, [Code::DataDamaged; 2]);
        let items = r.incomplete_list().items();
        assert_eq!(items[1].path.as_deref(), Some(&b"b"[..]));
        assert!(items[1].text.contains("same file as /a"));
    }

    #[test]
    fn attribute_lists_are_checked_and_missed() {
        // autorewritten
        let b = Backup::new();
        let list =
            pack(b"# file: a\nuser.x=0x00\nsystem.posix_acl_access=0x02\n\n# file: b\nx\n\n");
        b.put(1, "xattr_list.0.gz", &list);
        let r = b.check();
        assert_eq!(codes(&r).0, [Code::ListDamaged]);
        assert_eq!((r.counts.xattrs, r.counts.acls), (1, 1));
        let damaged = &r.incomplete_list().items()[0];
        assert_eq!(damaged.path.as_deref(), Some(&b"b"[..]));
        b.put(1, "xattr_list.0.gz", &list[..40]);
        assert_eq!(b.damage(), [Code::ListDamaged]);
        b.remove(1, "xattr_list.0.gz");
        let r = b.check();
        let missing = &r.incomplete_list().items()[0].text;
        assert!(missing.contains("xattr list is missing"), "{missing}");
    }

    #[test]
    fn a_star_set_is_read_with_its_list_and_whatever_its_suffix_says() {
        // autorewritten
        let b = Backup::new();
        b.remove(2, "1.afio.gz");
        let set = include_bytes!("../tests/fixtures/star/c-locale.star.none");
        b.put(2, "1.star.gz", set);
        let list = include_bytes!("../tests/fixtures/star/c-locale.list");
        b.put(2, "filelist.1", list);
        assert_eq!(b.damage(), []);
        // Without the list one of its names is lost, and only that one.
        b.link(2, "filelist.1");
        assert!(b.damage().contains(&Code::BadName));
        b.remove(2, "filelist.1");
        assert_eq!(b.damage(), [Code::BadName]);
    }

    #[test]
    fn what_is_gone_since_it_was_found_is_an_error_where_it_is_read() {
        // autorewritten
        let b = Backup::new();
        let mut m = b.open().unwrap();
        let set = &m.sets[0];
        let names = m.names(set).unwrap().unwrap();
        assert_eq!(names, [&b"/"[..], b"/a", b"/b"]);
        let mut acls = String::new();
        let list = m.list(set.acls.as_ref().unwrap());
        list.unwrap().read_to_string(&mut acls).unwrap();
        assert_eq!(acls, "# file: a\nuser::rw-\n\n");

        b.remove(1, "filelist.0");
        b.remove(1, "0.afio.gz");
        b.remove(1, "acl_list.0.gz");
        assert!(m.names(set).is_err() && m.list(set.acls.as_ref().unwrap()).is_err());
        let e = m.reader(set, &tools()).err().unwrap();
        assert_eq!(e.offset, 0);
        assert!(e.text.starts_with("can't be opened: "), "{}", e.text);
        let nowhere = Place {
            medium: 2,
            rel: "archives/filelist.0".into(),
        };
        let e = m.file(&nowhere).err().unwrap();
        assert_eq!(e.to_string(), "a medium that isn't there");

        m.sets[0].filelist = None;
        assert_eq!(m.names(&m.sets[0]), Ok(None));
        m.sets[0].size = u64::MAX;
        assert_eq!(m.total(), u64::MAX);
    }

    // The room it takes.

    /// What `unpack` goes by before it counts has to be more than the files can take.
    #[test]
    fn the_quick_count_takes_no_list_for_more_than_it_says() {
        // autorewritten
        const MIB: u64 = 1 << 20;
        let b = Backup::new();
        let all = [("ext4", ""), ("xfs", "srv")].map(|(kind, at)| Volume {
            at: vec![at.into()],
            ..Volume::new(kind, 4096)
        });
        let count = || at_worst(&b.open().unwrap(), &all);
        // In MiB, without the 15 % and what the names take.
        let mib = |n: u64| (n / 23 * 20 + MIB / 2) / MIB;
        let all_names = count().unwrap();
        assert_eq!((mib(all_names[0].0), all_names[0].1), (40, 7));
        assert_eq!(all_names[1], (0, 0));

        // Fewer names than the records count: the lists say nothing.
        b.put(2, "filelist.1", "/c\n/dev/gone\n");
        assert!(b.open().unwrap().short_lists);
        assert_eq!(count(), None);
        b.configure("files-in-filelist 7\n", "");
        assert_eq!(mib(count().unwrap()[0].0), 40);
        // An empty one doesn't say where its set belongs.
        b.put(2, "filelist.1", "");
        let empty = count().unwrap();
        assert_eq!([mib(empty[0].0), mib(empty[1].0)], [40, 20]);
        b.remove(2, "filelist.1");
        assert_eq!(count(), None);

        // Mondo counts nothing for a file that is in its inode, so a set can have any
        // number of them.
        let names: Vec<_> = (0..20_000).map(|n| format!("/srv/{n}\n")).collect();
        b.put(2, "filelist.1", names.concat());
        let small = count().unwrap();
        assert_eq!(small[1].1, 20_000);
        assert!(small[1].0 > 16 * MIB + 20_000 * (4096 + 512), "{small:?}");

        // A big file by its length: the source can have had it compressed.
        let mut long = slice0("/big", b"12345678");
        long[632..640].copy_from_slice(&(1000 * MIB).to_le_bytes());
        b.put(1, SLICE0, long);
        assert!(count().unwrap()[0].0 > 1000 * MIB);
    }

    /// The second count goes the way of `check`, and tells the files of each set, and the
    /// big ones, apart.
    #[test]
    fn the_whole_count_is_of_each_set_by_itself() {
        // autorewritten
        let b = Backup::new();
        let count = || {
            let volumes = [("ext4", ""), ("ext4", "home")].map(|(kind, at)| Volume {
                at: vec![at.into()],
                packs: false,
                ..Volume::new(kind, 4096)
            });
            let mut room = Room::new(volumes.into());
            let progress = &mut Progress::new("check", 0);
            check::run(&b.open().unwrap(), &tools(), progress, Some(&mut room));
            let [root, home] = room.needs().collect::<Vec<_>>()[..] else {
                panic!()
            };
            (root, home)
        };
        let file = |ino, name: &[u8], data: &[u8]| {
            afio::old([1, ino, 0o100_644, 0, 0, 2, 0, 5], name, data)
        };
        let data = [1; 5000];
        let end = || afio::trailer(0);
        b.put(1, "0.afio.gz", [file(7, b"a", &data), end()].concat());
        b.put(1, "filelist.0", "/a\n");
        // The first file of this set too, but another one: /b is a copy of it.
        let set1 = [file(8, b"home/x", &data), file(8, b"b", b""), end()];
        b.put(2, "1.afio.gz", set1.concat());
        b.put(2, "filelist.1", "/home/x\n/b\n");
        // Two names of one big file, which is no file of the last set.
        let big = |name: &str| {
            let mut slice = slice0(name, b"12345678");
            slice[600..608].copy_from_slice(&2_u64.to_le_bytes());
            slice
        };
        b.put(1, SLICE0, big("/big"));
        b.put(2, "slice-0000001.00000.dat", big("/big2"));
        b.put(2, "slice-0000001.00001.dat", "12345678");
        b.put(2, "slice-0000001.00002.dat", "");
        b.put(1, ALL, records(CFG, Some("/big\n/big2\n")));
        let (root, home) = count();
        assert_eq!((root.least, home.least), (5 * 4096, 2 * 4096));
        assert_eq!((root.files, home.files), (3, 1));
        // With other data than its MD5 says, the second name gets its own.
        b.put(2, "slice-0000000.00002.dat", "567_");
        assert_eq!((count().0.least, count().0.files), (6 * 4096, 4));

        // What the lists say that a file has besides.
        let long = "7".repeat(400);
        let list = format!("# file: home/x\nuser.x=0x{long}\n\n");
        b.put(2, "xattr_list.1.gz", pack(list.as_bytes()));
        let (_, with) = count();
        assert_eq!((with.likely, with.most), (home.likely, home.most + 4096));
        // And star's own, which come with it.
        b.remove(2, "1.afio.gz");
        b.put(2, "xattr_list.1.gz", pack(b""));
        for (n, value) in [(0, &[7; 10][..]), (4096, &[7; 200])] {
            let set = [
                tar::pax(&[("SCHILY.xattr.user.x", value)]),
                tar::member(b'0', b"home/x", &data),
                tar::end(),
            ];
            b.put(2, "1.star.gz", set.concat());
            assert_eq!(count().1.most, home.most + n);
        }
    }

    // Small files, and `layout`.

    fn bytes(b: impl AsRef<[u8]>) -> Small {
        Small::Bytes(b.as_ref().to_vec())
    }

    fn unreadable(why: &str) -> Small {
        Small::Unreadable(why.into())
    }

    /// Why SMALL can't be read.
    fn why(small: &Small) -> &str {
        match small {
            Small::Unreadable(why) => why,
            other => panic!("{other:?}"),
        }
    }

    /// Names as `gather` keeps them, each with its set.
    fn names(of: &[(&str, Option<u32>)]) -> Names {
        let kept = of.iter().map(|&(n, set)| (n.to_owned(), set)).collect();
        Names {
            kept,
            ..Names::default()
        }
    }

    /// A backup with this set 0.
    fn with_set_0(name: &str, set: &[Vec<u8>]) -> Backup {
        let b = Backup::new();
        b.remove(1, "0.afio.gz");
        b.put(1, name, set.concat());
        b
    }

    /// What `small_files` gives of B for these names and limits, all of them in set 0.
    fn small(b: &Backup, wanted: &[(&str, u64)], total: u64) -> Vec<Small> {
        // autorewritten
        let kept: Vec<_> = wanted.iter().map(|&(n, _)| (n, Some(0))).collect();
        let paths: Vec<_> = wanted.iter().map(|&(n, max)| (n.to_owned(), max)).collect();
        let m = b.open().unwrap();
        let mut got = m.small_files(&tools(), &names(&kept), &paths, total);
        assert_eq!(got.len(), wanted.len());
        wanted
            .iter()
            .map(|(n, _)| got.remove(*n).unwrap())
            .collect()
    }

    /// Two names of one file of six bytes, as afio has them.
    fn two_names() -> [Vec<u8>; 2] {
        let h = [1, 9, 0o100_644, 0, 0, 2, 0, 5];
        [afio::old(h, b"h1", b"linked"), afio::old(h, b"h2", b"")]
    }

    #[test]
    fn small_files_come_out_of_their_sets() {
        // autorewritten
        let b = Backup::new();
        let other = |ino, mode, name: &[u8], data: &[u8]| {
            afio::old([1, ino, mode, 0, 0, 1, 0, 5], name, data)
        };
        let [h1, h2] = two_names();
        let set = [
            afio::plain(b"etc/fstab", b"one"),
            other(2, 0o100_644, b"etc/passwd.z", &pack(b"two")),
            other(7, 0o120_777, b"etc/os-release", b"../usr/lib/os-release"),
            other(3, 0o040_755, b"boot", b""),
            h1,
            h2,
            afio::trailer(0),
        ];
        b.put(1, "0.afio.gz", set.concat());
        let of = names(&[
            ("etc/fstab", Some(0)),
            ("etc/passwd", Some(0)),
            ("etc/os-release", Some(0)),
            ("boot", Some(0)),
            ("h1", Some(0)),
            ("h2", Some(0)),
            ("c", Some(1)),
            ("gone", Some(1)),
            ("no-set", Some(7)),
            ("big", None),
        ]);
        let m = b.open().unwrap();
        let all: Vec<_> = of.kept.keys().map(|n| (n.clone(), 6)).collect();
        let wanted = [all, vec![("never".into(), 6)]].concat();
        let got = m.small_files(&tools(), &of, &wanted, 100);
        let want = [
            ("etc/fstab", bytes("one")),
            ("etc/passwd", bytes("two")),
            ("etc/os-release", unreadable(IS_LINK)),
            ("boot", unreadable(IS_DIR)),
            ("h1", bytes("linked")),
            ("h2", bytes("linked")),
            ("c", bytes("")),
            (
                "gone",
                unreadable("the file list of set 1 has it, the set doesn't"),
            ),
            ("no-set", unreadable("there is no set 7")),
            ("big", unreadable("it was backed up as a big file")),
            ("never", Small::Absent),
        ];
        assert_eq!(got, want.map(|(n, s)| (n.to_owned(), s)).into());

        b.remove(1, "0.afio.gz");
        let got = m.small_files(&tools(), &of, &[("c".into(), 6), ("h1".into(), 6)], 100);
        let gone = "set 0 is damaged before it: can't be opened: ";
        assert!(why(&got["h1"]).starts_with(gone));
        assert_eq!(got["c"], bytes(""));
    }

    #[test]
    fn a_small_file_is_read_up_to_its_limit_and_that_of_all() {
        // autorewritten
        let [h1, h2] = two_names();
        let one = || afio::plain(b"one", b"111");
        let two = || afio::plain(b"two", b"222");
        let b = with_set_0("0.afio.gz", &[one(), two(), h1, h2, afio::trailer(0)]);
        let long = || unreadable("it is too long");
        assert_eq!(small(&b, &[("one", 3)], 3), [bytes("111")]);
        assert_eq!(small(&b, &[("one", 2)], 100), [long()]);
        assert_eq!(small(&b, &[("h2", 6)], 100), [bytes("linked")]);
        assert_eq!(small(&b, &[("h1", 5)], 100), [long()]);
        // What the first one takes the second one can't have; one too long takes nothing.
        let both = [("one", 6), ("two", 6)];
        assert_eq!(small(&b, &both, 6), [bytes("111"), bytes("222")]);
        assert_eq!(small(&b, &both, 5), [bytes("111"), long()]);
        let both = [("one", 2), ("two", 6)];
        assert_eq!(small(&b, &both, 3), [long(), bytes("222")]);
        // The first member of a name is the one.
        let set = [one(), afio::plain(b"one", b"other"), afio::trailer(0)];
        b.put(1, "0.afio.gz", set.concat());
        assert_eq!(small(&b, &both.map(|(n, _)| (n, 9)), 100)[0], bytes("111"));
    }

    #[test]
    fn small_files_before_the_damage_are_read() {
        // autorewritten
        let one = || afio::plain(b"one", b"111");
        let set = [one(), b"garbage".to_vec(), afio::plain(b"two", b"222")];
        let b = with_set_0("0.afio.gz", &set);
        let got = small(&b, &[("one", 6), ("two", 6)], 100);
        assert_eq!(got[0], bytes("111"));
        assert!(why(&got[1]).starts_with("set 0 is damaged before it: "));

        // What a damaged file gave before its end is off the rest too.
        let mut wrong = pack(b"222");
        let crc = wrong.len() - 8;
        wrong[crc] ^= 1;
        let packed = afio::old([1, 2, 0o100_644, 0, 0, 1, 0, 5], b"two.z", &wrong);
        b.put(1, "0.afio.gz", [packed, one(), afio::trailer(0)].concat());
        for (total, first) in [(5, unreadable("it is too long")), (6, bytes("111"))] {
            let got = small(&b, &[("one", 6), ("two", 6)], total);
            assert_eq!(got[0], first);
            assert_ne!(why(&got[1]), "it is too long");
        }
    }

    /// star gives a link no data, so the set is read again for them.
    #[test]
    fn a_small_file_that_is_a_link_in_a_star_set() {
        // autorewritten
        let b = Backup::new();
        b.remove(2, "1.afio.gz");
        let set = include_bytes!("../tests/fixtures/star/tree.star.gz");
        b.put(2, "1.star.gz", set);
        let list = include_bytes!("../tests/fixtures/star/tree.list");
        b.put(2, "filelist.1", list);
        let m = Media::open(&[b.dir(1), b.dir(2)], &tools()).unwrap();
        let of = |all: &[(&str, u64)]| {
            let path = |n: &str| format!("mnt/t/s/{n}");
            let wanted: Vec<_> = all.iter().map(|&(n, max)| (path(n), max)).collect();
            let kept: Vec<_> = wanted.iter().map(|(n, _)| (&n[..], Some(1))).collect();
            let mut got = m.small_files(&tools(), &names(&kept), &wanted, 1000);
            let got = all.iter().map(|(n, _)| got.remove(&path(n)).unwrap());
            got.collect::<Vec<_>>()
        };
        let h1 = of(&[("h1", 100)]).remove(0);
        assert!(matches!(&h1, Small::Bytes(b) if b.len() == 6), "{h1:?}");
        let all = ["h2", "dir", "l1", "fifo", "nowhere", "all-hole"].map(|n| (n, 100));
        let missing = "the file list of set 1 has it, the set doesn't";
        let want = [
            h1.clone(),
            unreadable(IS_DIR),
            unreadable(IS_LINK),
            unreadable("it is no regular file"),
            unreadable(missing),
            unreadable("it is a sparse file"),
        ];
        assert_eq!(of(&all), want);
        assert_eq!(of(&[("h2", 5)]), [unreadable("it is too long")]);
    }

    /// The names of one file have the most that any of them may have, and damage after the
    /// links keeps nobody from their data.
    #[test]
    fn links_in_a_star_set_share_their_file_and_its_limit() {
        // autorewritten
        let link = |name: &[u8]| tar::dated(b'1', name, b"file", 10);
        let file = tar::member(b'0', b"file", b"linked");
        let mut set = [file, link(b"a"), link(b"b"), tar::end()];
        let b = with_set_0("0.star.bz2", &set);
        let both = [bytes("linked"), bytes("linked")];
        assert_eq!(small(&b, &[("a", 6), ("b", 1)], 6), both);
        assert_eq!(small(&b, &[("a", 1), ("b", 6)], 6), both);
        let long = || unreadable("it is too long");
        assert_eq!(small(&b, &[("a", 1), ("b", 5)], 6), [long(), long()]);
        set[3] = vec![b'?'; 512];
        b.put(1, "0.star.bz2", set.concat());
        let got = small(&b, &[("a", 6), ("z", 6)], 6);
        assert_eq!(got[0], bytes("linked"));
        assert!(why(&got[1]).starts_with("set 0 is damaged before it: "));
    }

    #[test]
    fn what_layout_gathers_from_media() {
        // autorewritten
        let b = Backup::new();
        let gather = || gather::backup(&b.open().unwrap(), &tools());
        let list = "/\n/boot\n/boot/vmlinuz\n/etc/fstab\n/etc/gone\n/srv/x\n/srv/lost+found\n";
        b.put(1, "filelist.0", list);
        let fstab = afio::plain(b"etc/fstab", b"/dev/sda1 /srv ext4\n");
        b.put(1, "0.afio.gz", [fstab, afio::trailer(0)].concat());
        // A later set's name wins, and so does the big files' list.
        b.put(2, "filelist.1", "/c\n/boot/vmlinuz\n");
        let g = gather().unwrap();
        assert_eq!(g.serial.as_deref(), Some("0a0b...word."));
        assert_eq!(g.made.as_deref(), Some("Tue Dec 22"));
        assert_eq!(g.notes.len(), 1);
        assert_eq!((g.notes[0].code, &g.log.df), ("no_log", &Found::Absent));
        let kept: Vec<_> = g.names.kept.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        assert_eq!(kept, [("boot/vmlinuz", Some(1)), ("etc/fstab", Some(0))]);
        // /srv is known from fstab alone.  boot, vmlinuz twice, c and /big.
        let below = |d: &str| g.names.below[d];
        assert_eq!((below("srv"), below("etc"), below("")), (1, 2, 5));
        assert_eq!(g.files["etc/fstab"], bytes("/dev/sda1 /srv ext4\n"));

        let log = b"df result:\n----------\nx\n----------\n";
        for (text, good) in [
            (log.to_vec(), true),
            (pack(log), true),
            (pack(log)[..30].to_vec(), false),
        ] {
            b.put(2, "0.mondoarchive.log", text);
            let g = gather().unwrap();
            assert_eq!(g.notes.is_empty(), good);
            assert_eq!(g.log.df.here().is_some(), good);
        }
        // Without a list nobody knows what is in the set.
        b.remove(2, "filelist.1");
        let e = gather().unwrap_err();
        assert_eq!(e.code, "unreadable");
        assert!(e.text.contains("set 1"), "{}", e.text);
        b.put(2, "filelist.1", "/boot/a\n/boot/b\n/boot/c\n");
        assert_eq!(gather().unwrap().names.kept.len(), 5);
        for (dir, many) in [("/boot", 65_537), ("/etc/lvm/backup", 65)] {
            let list: Vec<_> = (0..many).map(|n| format!("{dir}/{n}\n")).collect();
            b.put(2, "filelist.1", list.concat());
            assert_eq!(gather().unwrap_err().code, "not_understood", "{dir}");
        }
    }
}
